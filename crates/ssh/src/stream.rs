//! Async byte streams over SSH subsystem, exec and direct channels. Stderr of an exec is dropped. See channel.rs for cancellation,
//! window grants and queue accounting. Keep close behind preceding data. Peer EOF ends reads
//! only, and local shutdown sends EOF without closing the channel.
//!
//! Release every closed() watch borrow before dropping the stream. Drop takes the write lock
//! even when a reason exists and would deadlock against that borrow.
//!
//! Report submitted bytes immediately so Pending never conceals a write that survives
//! cancellation. The next write, flush or shutdown observes completion, including any delayed
//! error.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use bytes::Bytes;
use russh::client::Msg;
use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{mpsc, watch};

use crate::channel::{CHUNK, ChannelError, ChannelEvent, ChannelOwner, CloseReason, Command, Events, Inner, Op, Queue, Registration, confirm, spawn, submit};
use crate::transport::{Disconnect, Transport};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamTarget {
    Subsystem(String),
    Exec(String),
    DirectTcpip { host: String, port: u16, originator: SocketAddr },
    DirectStreamlocal(String),
}

type Completion = Pin<Box<dyn Future<Output = Result<(), ChannelError>> + Send>>;

pub struct StreamChannel {
    pub(crate) inner: Arc<Inner>,
    commands: mpsc::UnboundedSender<Command>,
    events: Events,
    unread: Bytes,
    peer_eof: bool,
    closed: Option<CloseReason>,
    inflight: Option<Completion>,
    eof: bool,
}

impl StreamChannel {
    pub fn ended(&self) -> Option<CloseReason> {
        *self.inner.ended.borrow()
    }

    pub fn closed(&self) -> watch::Receiver<Option<CloseReason>> {
        self.inner.ended.subscribe()
    }

    pub(crate) fn start(channel: Channel<Msg>, transport: watch::Receiver<Option<Disconnect>>, registration: Registration) -> StreamChannel {
        let (read, write) = channel.split();
        let (queue, events) = Queue::new(read.window_grant());
        StreamChannel::run(read, write, queue, events, transport, registration)
    }

    fn run(
        read: ChannelReadHalf,
        write: ChannelWriteHalf<Msg>,
        queue: Queue,
        events: Events,
        transport: watch::Receiver<Option<Disconnect>>,
        registration: Registration,
    ) -> StreamChannel {
        let (inner, commands) = spawn(read, write, queue, transport, registration, None, data);
        StreamChannel {
            inner,
            commands,
            events,
            unread: Bytes::new(),
            peer_eof: false,
            closed: None,
            inflight: None,
            eof: false,
        }
    }

    fn send(&mut self, op: Op) {
        self.inflight = Some(Box::pin(submit(&self.inner, &self.commands, op)));
    }
}

fn data(msg: ChannelMsg) -> Option<ChannelEvent> {
    match msg {
        ChannelMsg::Data { data } => Some(ChannelEvent::Data(data)),
        ChannelMsg::Eof => Some(ChannelEvent::Eof),
        _ => None,
    }
}

impl AsyncRead for StreamChannel {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        while this.unread.is_empty() {
            if this.peer_eof {
                return Poll::Ready(Ok(()));
            }
            match this.closed {
                Some(CloseReason::Remote) => return Poll::Ready(Ok(())),
                Some(_) => return Poll::Ready(Err(io::ErrorKind::ConnectionAborted.into())),
                None => {}
            }
            let event = ready!(this.events.poll_recv(cx));
            if let Some(event) = &event {
                this.events.done(event);
            }
            match event {
                Some(ChannelEvent::Data(bytes)) => this.unread = bytes,
                Some(ChannelEvent::Eof) => this.peer_eof = true,
                Some(ChannelEvent::Closed(reason)) => this.closed = Some(reason),
                Some(_) => {}
                None => this.closed = Some(CloseReason::TransportLost),
            }
        }
        let n = this.unread.len().min(buf.remaining());
        buf.put_slice(&this.unread.split_to(n));
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for StreamChannel {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        ready!(self.as_mut().poll_flush(cx))?;
        if self.eof || self.inner.error().is_some() {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        let n = buf.len().min(CHUNK);
        self.send(Op::Data(Bytes::copy_from_slice(&buf[..n])));
        Poll::Ready(Ok(n))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let Some(inflight) = &mut self.inflight else {
            return Poll::Ready(Ok(()));
        };
        let result = ready!(inflight.as_mut().poll(cx));
        self.inflight = None;
        Poll::Ready(result.map_err(|_| io::ErrorKind::BrokenPipe.into()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        ready!(self.as_mut().poll_flush(cx))?;
        if !self.eof {
            self.eof = true;
            self.send(Op::Eof);
        }
        self.poll_flush(cx)
    }
}

impl Drop for StreamChannel {
    fn drop(&mut self) {
        self.inner.end(CloseReason::Local);
    }
}

impl Transport {
    pub async fn open_stream(&self, owner: ChannelOwner, target: StreamTarget) -> Result<StreamChannel, ChannelError> {
        let (handle, session) = (self.handle.clone(), self.session());
        let requested = target.clone();
        let opening = async move {
            match target {
                StreamTarget::Subsystem(_) | StreamTarget::Exec(_) => session.await,
                StreamTarget::DirectTcpip { host, port, originator } => {
                    let address = originator.ip().to_string();
                    handle.channel_open_direct_tcpip(host, port.into(), address, originator.port().into()).await
                }
                StreamTarget::DirectStreamlocal(path) => handle.channel_open_direct_streamlocal(path).await,
            }
        };
        self.open(owner, opening, move |channel, wait, transport, registration| async move {
            let (mut read, write) = channel.split();
            let (queue, events) = Queue::new(read.window_grant());
            let confirmed = match requested {
                StreamTarget::Exec(command) => confirm(&mut read, &queue, wait, "exec", data, write.exec(true, command)).await,
                StreamTarget::Subsystem(name) => confirm(&mut read, &queue, wait, "subsystem", data, write.request_subsystem(true, name)).await,
                StreamTarget::DirectTcpip { .. } | StreamTarget::DirectStreamlocal(_) => Ok(()),
            };
            if let Err(error) = confirmed {
                drop(read);
                let _ = write.close().await;
                return Err(error);
            }
            Ok(StreamChannel::run(read, write, queue, events, transport, registration))
        })
        .await
    }
}
