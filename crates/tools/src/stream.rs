//! The connection of one upload or download, framed as rokan_tools_proto describes.
//! Reading it yields the content of an upload: the first read answers that the service is ready, and
//! an end of input before length 0 is an error, so an interrupted upload never replaces a file.
//! No deadline applies while content moves, since the other end may be a pager. Cancelling the call
//! is what ends it. Unsent bytes stay queued across a cancellation, so the reply that follows never
//! lands inside a chunk.
//! Linux reports 0 bytes for a file under /proc and 4096 for one under /sys, whatever they hold. A
//! file of at most CHUNK by its own account is read to its end instead, up to FILE_BYTES.
//! A paused reader holds no SFTP permits: the file panel shares that session. Each window is read
//! into memory while the previous one is sent.
//! shortcut: a client that leaves a download is noticed at the next write, not while the host is
//! slow to answer; split the connection if that ever holds a call for too long.

use std::future::poll_fn;
use std::io::{self, ErrorKind};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::task::{Context, Poll, ready};

use rokan_core::ssh::{ConnectionManager, Mode::Unattended, Route, Sftp};
use rokan_tools_proto::{
    CHUNK,
    ErrorCode::{self, *},
    Reply,
    ToolName::{self, *},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};
use uuid::Uuid;

use crate::limits::FILE_BYTES;
use crate::run::{Output, absolute, copy_error, manager_error, put, sftp_error};

const WINDOW: u64 = 2 * 1024 * 1024;

pub trait Connection: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Connection for T {}

pub struct Stream {
    connection: Box<dyn Connection>,
    queued: Vec<u8>,
    written: usize,
    ready: bool,
    sending: bool,
    header: [u8; 4],
    filled: usize,
    left: usize,
    pub ended: bool,
    digest: Sha256,
    pub bytes: u64,
}

impl Stream {
    pub fn new(connection: impl Connection + 'static) -> Self {
        Self {
            connection: Box::new(connection),
            queued: Vec::new(),
            written: 0,
            ready: false,
            sending: false,
            header: [0; 4],
            filled: 0,
            left: 0,
            ended: false,
            digest: Sha256::new(),
            bytes: 0,
        }
    }

    pub fn sha256(&self) -> String {
        hex::encode(self.digest.clone().finalize())
    }

    pub async fn finish(&mut self, line: &[u8]) -> io::Result<()> {
        if self.sending {
            self.queued.extend([0; 4]);
        }
        self.queued.extend(line);
        self.flush().await
    }

    async fn closed(&mut self) {
        let _ = self.connection.read_u8().await;
    }

    fn queue_line(&mut self, value: Value) -> io::Result<()> {
        serde_json::to_writer(&mut self.queued, &Reply::Ok(value))?;
        self.queued.push(b'\n');
        Ok(())
    }

    fn poll_queued(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.written < self.queued.len() {
            match ready!(Pin::new(&mut self.connection).poll_write(cx, &self.queued[self.written..]))? {
                0 => return Poll::Ready(Err(ErrorKind::WriteZero.into())),
                n => self.written += n,
            }
        }
        self.queued.clear();
        self.written = 0;
        Poll::Ready(Ok(()))
    }

    async fn flush(&mut self) -> io::Result<()> {
        poll_fn(|cx| self.poll_queued(cx)).await
    }

    async fn announce(&mut self, size: u64) -> Result<(), ErrorCode> {
        self.queue_line(json!({"size":size})).map_err(|_| Internal)?;
        self.sending = true;
        self.flush().await.map_err(|_| Cancelled)
    }

    async fn send(&mut self, data: &[u8]) -> Result<(), ErrorCode> {
        for chunk in data.chunks(CHUNK) {
            self.queued.extend((chunk.len() as u32).to_be_bytes());
            self.queued.extend(chunk);
            self.bytes += chunk.len() as u64;
            self.flush().await.map_err(|_| Cancelled)?;
        }
        Ok(())
    }
}

impl AsyncRead for Stream {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if !this.ready {
            this.queue_line(json!({"ready":true}))?;
            this.ready = true;
        }
        ready!(this.poll_queued(cx))?;
        while this.left == 0 && !this.ended {
            let mut header = ReadBuf::new(&mut this.header);
            header.set_filled(this.filled);
            ready!(Pin::new(&mut this.connection).poll_read(cx, &mut header))?;
            let filled = header.filled().len();
            if filled == this.filled {
                return Poll::Ready(Err(ErrorKind::UnexpectedEof.into()));
            }
            this.filled = filled;
            if filled == this.header.len() {
                this.filled = 0;
                this.left = u32::from_be_bytes(this.header) as usize;
                this.ended = this.left == 0;
                if this.left > CHUNK {
                    return Poll::Ready(Err(ErrorKind::InvalidData.into()));
                }
            }
        }
        if this.ended {
            return Poll::Ready(Ok(()));
        }
        let room = this.left.min(buf.remaining());
        let mut content = ReadBuf::new(buf.initialize_unfilled_to(room));
        ready!(Pin::new(&mut this.connection).poll_read(cx, &mut content))?;
        let read = content.filled().len();
        if read == 0 {
            return Poll::Ready(Err(ErrorKind::UnexpectedEof.into()));
        }
        this.digest.update(content.filled());
        this.left -= read;
        this.bytes += read as u64;
        buf.advance(read);
        Poll::Ready(Ok(()))
    }
}

pub async fn transfer(
    manager: &Arc<ConnectionManager>,
    (id, route): (Uuid, Route),
    tool: ToolName,
    path: &str,
    stream: &mut Stream,
    started: &mut bool,
) -> Result<Output, ErrorCode> {
    let (sftp, _, windows) = tokio::select! {
        attached = manager.sftp_routed(id, Some(&route), Unattended) => attached.map_err(manager_error)?,
        _ = stream.closed() => return Err(Cancelled),
    };
    let path = absolute(&sftp, path, windows).await?;
    if tool == Upload {
        return put(sftp, &path, windows, stream, started).await.map(Output::Json);
    }
    download(&sftp, &path, stream).await.map(Output::Json)
}

async fn download(sftp: &Sftp, path: &str, stream: &mut Stream) -> Result<Value, ErrorCode> {
    let (file, meta) = sftp.open_file(path).await.map_err(sftp_error)?.ok_or(RemoteError)?;
    let sent = async {
        let size = meta.size.unwrap_or(0);
        if size <= CHUNK as u64 {
            let (content, truncated) = file.read_prefix(FILE_BYTES).await.map_err(sftp_error)?;
            stream.announce(content.len() as u64).await?;
            stream.send(&content).await?;
            return Ok(truncated);
        }
        stream.announce(size).await?;
        let moved = AtomicU64::new(0);
        let (mut next, mut window) = (0, Vec::new());
        while next < size || !window.is_empty() {
            let end = size.min(next + WINDOW);
            let mut read = Vec::with_capacity((end - next) as usize);
            tokio::try_join!(stream.send(&window), async {
                sftp.download(&file, next..end, &mut read, &moved).await.map_err(copy_error)
            })?;
            (next, window) = (end, read);
        }
        Ok(false)
    }
    .await;
    let close = sftp.close(file).await;
    let truncated = sent?;
    close.map_err(sftp_error)?;
    Ok(json!({"bytes":stream.bytes,"truncated":truncated}))
}
