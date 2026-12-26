//! A shell that a connection keeps open while it has background commands, to end them with. One for all of them, on the
//! same connection, so that it reaches the computer they run on. It is opened before the first and closes with the last.
//!
//! Nothing is opened or looked up when something has to end. That still works when the server allows no more channels,
//! while Rokan is locked, and after the host was edited or deleted: a changed host only leaves the pool, and a
//! connection stays open while it has a channel. OpenSSH counts a session until its process ended, so closing the
//! channel of a command makes no room for another.
//!
//! What it is given runs in the background, so nobody waits for another, and ends with a line of a random mark and the
//! exit code. That starts a new line, because cmd prints its prompt even with /q, and a login shell may leave a text
//! without an end. Both start under any login shell. What a login shell or cmd prints first has no mark. `LINE` is more
//! than a line with a mark has.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner, SessionChannel};
use tokio::sync::{oneshot, watch};

use super::manager::Entry;
use crate::vault::open::random_uuid;

const LINE: usize = 64 * 1024;

type Waiting = Arc<Mutex<HashMap<String, oneshot::Sender<u32>>>>;
pub(super) type Shared = tokio::sync::Mutex<Weak<Control>>;

pub struct Control {
    channel: SessionChannel,
    windows: bool,
    waiting: Waiting,
    ended: watch::Receiver<bool>,
}

impl Control {
    pub(super) async fn of(entry: &Entry) -> Result<Arc<Self>, ChannelError> {
        let mut shared = entry.control.lock().await;
        if let Some(control) = shared.upgrade().filter(|control| !*control.ended.borrow()) {
            return Ok(control);
        }
        let control = Arc::new(Self::open(entry).await?);
        *shared = Arc::downgrade(&control);
        Ok(control)
    }

    async fn open(entry: &Entry) -> Result<Self, ChannelError> {
        let windows = entry.transport.windows();
        let waiting = Waiting::default();
        let (over, ended) = watch::channel(false);
        let mut line = Vec::new();
        let answers = waiting.clone();
        let sink = Box::new(move |event| match event {
            ChannelEvent::Data(bytes) => {
                for byte in bytes {
                    if byte == b'\n' {
                        answer(&answers, &String::from_utf8_lossy(&line));
                    }
                    if byte == b'\n' || line.len() >= LINE {
                        line.clear();
                    } else {
                        line.push(byte);
                    }
                }
            }
            ChannelEvent::Closed(_) => drop(over.send_replace(true)),
            _ => {}
        });
        let command = if windows { "cmd /q /d" } else { "/bin/sh" };
        let owner = ChannelOwner::Command(entry.connection);
        let channel = entry.transport.open_session(owner, None, Some(command.to_owned()), sink).await?;
        Ok(Self {
            channel,
            windows,
            waiting,
            ended,
        })
    }

    /// The exit code, or `None` when it did not get one. `windows` is one command for cmd, without quotes.
    pub async fn run(&self, sh: &str, windows: &str) -> Option<u32> {
        let mark = random_uuid().ok()?.simple().to_string();
        let script = if self.windows {
            format!("start \"\" /b cmd /d /v:on /c \"{windows} >nul 2>&1 & echo.& echo {mark} !errorlevel!\" <nul\r\n")
        } else {
            format!("{{ (\n{sh}\n) >/dev/null 2>&1; printf '\\n%s %s\\n' {mark} $?; }} </dev/null &\n")
        };
        let (told, code) = oneshot::channel();
        self.waiting.lock().unwrap().insert(mark, told);
        self.channel.write(script.as_bytes()).await.ok()?;
        tokio::select! {
            biased;
            code = code => code.ok(),
            () = self.closed() => None,
        }
    }

    pub async fn closed(&self) {
        let _ = self.ended.clone().wait_for(|ended| *ended).await;
    }
}

fn answer(waiting: &Mutex<HashMap<String, oneshot::Sender<u32>>>, line: &str) {
    let mut words = line.split_whitespace().rev();
    if let (Some(Ok(code)), Some(mark)) = (words.next().map(str::parse), words.next())
        && let Some(told) = waiting.lock().unwrap().remove(mark)
    {
        let _ = told.send(code);
    }
}
