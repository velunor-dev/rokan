//! Measure a one-off SSH connection. System identification is best effort. Windows is known from the greeting.
//! Bound untrusted output at the sink before queuing. Strip controls, Unicode line
//! separators and bidirectional formatting before single-line display. Share hidden
//! with other callers displaying server text.

use std::time::Duration;

use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner, CloseReason};
use rokan_ssh::transport::Transport;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::timeout;
use uuid::Uuid;

const SYSTEM_COMMAND: &str = "sh -c 'cat /etc/os-release 2>/dev/null || uname -sr'";
pub(super) const SYSTEM_LIMIT: Duration = Duration::from_secs(5);
const STDOUT_LIMIT: usize = 4096;
const SYSTEM_CHARS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialReport {
    pub latency: Duration,
    pub system: String,
    pub fingerprint: String,
}

pub(super) async fn measure(transport: &Transport, prompt: Uuid, fingerprint: String) -> Result<TrialReport, ChannelError> {
    let latency = transport.ping().await?;
    if transport.windows() {
        let system = "Windows".to_owned();
        return Ok(TrialReport { latency, system, fingerprint });
    }
    let output = timeout(SYSTEM_LIMIT, system(transport, prompt)).await.ok().flatten();
    let system = output.map(|output| system_line(&String::from_utf8_lossy(&output))).unwrap_or_default();
    Ok(TrialReport { latency, system, fingerprint })
}

async fn system(transport: &Transport, prompt: Uuid) -> Option<Vec<u8>> {
    let (events, received) = unbounded_channel();
    let channel = transport
        .open_session(ChannelOwner::Command(prompt), None, Some(SYSTEM_COMMAND.to_owned()), limited(events))
        .await
        .ok()?;
    channel.eof().await;
    let output = collect(received).await;
    channel.close().await;
    output
}

fn limited(events: UnboundedSender<Option<ChannelEvent>>) -> Box<dyn FnMut(ChannelEvent) + Send> {
    let (mut left, mut exited, mut over) = (STDOUT_LIMIT, false, false);
    Box::new(move |event| {
        let event = match event {
            _ if over => return,
            ChannelEvent::Data(bytes) if bytes.len() > left => {
                over = true;
                let _ = events.send(Some(ChannelEvent::Data(bytes.slice(..left))));
                None
            }
            ChannelEvent::Data(bytes) => {
                left -= bytes.len();
                Some(ChannelEvent::Data(bytes))
            }
            ChannelEvent::ExitStatus(_) if !exited => {
                exited = true;
                Some(event)
            }
            ChannelEvent::Closed(_) => Some(event),
            _ => return,
        };
        let _ = events.send(event);
    })
}

async fn collect(mut received: UnboundedReceiver<Option<ChannelEvent>>) -> Option<Vec<u8>> {
    let (mut stdout, mut exit) = (Vec::new(), None);
    loop {
        match received.recv().await? {
            None => return Some(stdout),
            Some(ChannelEvent::Data(bytes)) => stdout.extend_from_slice(&bytes),
            Some(ChannelEvent::ExitStatus(code)) => exit = Some(code),
            Some(ChannelEvent::Closed(reason)) => return (reason == CloseReason::Remote && exit == Some(0)).then_some(stdout),
            Some(_) => {}
        }
    }
}

pub(super) fn system_line(output: &str) -> String {
    let pretty = output.lines().find_map(|line| line.strip_prefix("PRETTY_NAME="));
    let line = match pretty {
        Some(value) => value.trim_matches(['"', '\'']),
        None => output.lines().next().unwrap_or_default(),
    };
    line.chars().filter(|&c| !c.is_control() && !hidden(c)).take(SYSTEM_CHARS).collect()
}

pub fn hidden(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

#[cfg(test)]
mod tests {
    use super::*;

    const HANG: Duration = Duration::from_millis(200);
    const WAIT: Duration = Duration::from_secs(5);

    async fn collected(received: UnboundedReceiver<Option<ChannelEvent>>) -> Option<Vec<u8>> {
        timeout(WAIT, collect(received)).await.expect("the collection never finished")
    }

    type Sink = Box<dyn FnMut(ChannelEvent) + Send>;

    fn fed(events: Vec<ChannelEvent>) -> (Sink, UnboundedReceiver<Option<ChannelEvent>>) {
        let (sender, received) = unbounded_channel();
        let mut sink = limited(sender);
        for event in events {
            sink(event);
        }
        (sink, received)
    }

    fn data(len: usize) -> ChannelEvent {
        ChannelEvent::Data(vec![b'x'; len].into())
    }

    #[tokio::test]
    async fn only_the_first_exit_status_decides_success_at_or_below_the_limit() {
        let closed = ChannelEvent::Closed(CloseReason::Remote);
        let (_sink, received) = fed(vec![data(4000), data(96), ChannelEvent::ExitStatus(1), closed.clone()]);
        assert_eq!(collected(received).await, None);
        let (_sink, received) = fed(vec![data(4000), data(96), ChannelEvent::ExitStatus(0), closed]);
        assert_eq!(collected(received).await.map(|stdout| stdout.len()), Some(STDOUT_LIMIT));

        let mut statuses = vec![ChannelEvent::ExitStatus(1)];
        statuses.extend((0..1000).map(|_| ChannelEvent::ExitStatus(0)));
        statuses.push(ChannelEvent::Closed(CloseReason::Remote));
        let (_sink, mut received) = fed(statuses);
        let mut queued = Vec::new();
        while let Ok(event) = received.try_recv() {
            queued.push(event);
        }
        assert_eq!(queued, [Some(ChannelEvent::ExitStatus(1)), Some(ChannelEvent::Closed(CloseReason::Remote))]);
        let (_sink, received) = fed(vec![
            ChannelEvent::ExitStatus(1),
            ChannelEvent::ExitStatus(0),
            ChannelEvent::Closed(CloseReason::Remote),
        ]);
        assert_eq!(collected(received).await, None);
    }

    #[tokio::test]
    async fn output_at_the_limit_then_a_hang_is_not_counted() {
        let (_sink, received) = fed(vec![data(4000), data(97)]);
        assert_eq!(timeout(HANG, collect(received)).await.unwrap().map(|stdout| stdout.len()), Some(STDOUT_LIMIT));
        let (_sink, received) = fed(vec![data(4000), data(96)]);
        assert!(timeout(2 * HANG, collect(received)).await.is_err());
    }

    #[test]
    fn system_line_is_parsed_and_cleaned() {
        let release = "NAME=\"Debian GNU/Linux\"\nPRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nID=debian\n";
        assert_eq!(system_line(release), "Debian GNU/Linux 12 (bookworm)");
        assert_eq!(system_line("Linux 6.1.0-18-amd64\nsecond\n"), "Linux 6.1.0-18-amd64");
        assert_eq!(system_line("PRETTY_NAME=\"Evil\u{202E}txt.exe\x1b[2J\"\n"), "Eviltxt.exe[2J");
        assert_eq!(system_line("PRETTY_NAME=\"A\u{2028}B\u{2029}C\u{0085}D\"\n"), "ABCD");
        assert_eq!(system_line(&"x".repeat(100)), "x".repeat(64));
        assert_eq!(system_line(""), "");
    }
}
