//! Filter forwarded agent requests after admission in handler.rs. Bound both directions by the
//! big-endian length prefix. Only identity and signing requests may reach the local agent, one
//! at a time. Reject other types locally and end on invalid lengths or unsolicited agent input
//! while waiting for a request.
//!
//! Limit look-ahead to one maximum frame by byte count. Allocation can round up. Do not parse a
//! buffered request until the previous reply is written. A full buffer or blocked reply delays
//! peer EOF detection, so the bridge must still race channel end, transport loss and
//! revocation. Close both sides on exit.

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const LIMIT: usize = 256 * 1024;
const AHEAD: usize = 4 + LIMIT;
const REQUEST_IDENTITIES: u8 = 11;
const SIGN_REQUEST: u8 = 13;
const FAILURE: [u8; 5] = [0, 0, 0, 1, 5];

pub(crate) async fn relay(mut peer: impl AsyncRead + AsyncWrite + Unpin, mut agent: impl AsyncRead + AsyncWrite + Unpin) {
    let mut ahead = Vec::new();
    loop {
        let request = loop {
            if let Some(length) = ahead.first_chunk::<4>().map(|length| u32::from_be_bytes(*length) as usize) {
                if length == 0 || length > LIMIT {
                    return;
                }
                if ahead.len() >= 4 + length {
                    break ahead.drain(..4 + length).collect::<Vec<u8>>();
                }
            }
            let mut unasked = [0; 1];
            tokio::select! {
                more = fill(&mut peer, &mut ahead) => if !more { return },
                _ = agent.read(&mut unasked) => return,
            }
        };
        let answer = match request[4] {
            REQUEST_IDENTITIES | SIGN_REQUEST => {
                let asked = async {
                    agent.write_all(&request).await.ok()?;
                    frame(&mut agent).await
                };
                tokio::pin!(asked);
                loop {
                    tokio::select! {
                        answer = &mut asked => match answer {
                            Some(answer) => break answer,
                            None => return,
                        },
                        more = fill(&mut peer, &mut ahead), if ahead.len() < AHEAD => if !more { return },
                    }
                }
            }
            _ => FAILURE.to_vec(),
        };
        if peer.write_all(&answer).await.is_err() || peer.flush().await.is_err() {
            return;
        }
    }
}

async fn fill(peer: &mut (impl AsyncRead + Unpin), ahead: &mut Vec<u8>) -> bool {
    let mut chunk = [0; 16 * 1024];
    let room = chunk.len().min(AHEAD - ahead.len());
    match peer.read(&mut chunk[..room]).await {
        Ok(0) | Err(_) => false,
        Ok(read) => {
            ahead.extend_from_slice(&chunk[..read]);
            true
        }
    }
}

async fn frame(from: &mut (impl AsyncRead + Unpin)) -> Option<Vec<u8>> {
    let mut length = [0; 4];
    from.read_exact(&mut length).await.ok()?;
    let len = u32::from_be_bytes(length) as usize;
    if len == 0 || len > LIMIT {
        return None;
    }
    let mut frame = vec![0; 4 + len];
    frame[..4].copy_from_slice(&length);
    from.read_exact(&mut frame[4..]).await.ok()?;
    Some(frame)
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll};
    use std::time::{Duration, Instant};

    use tokio::io::{DuplexStream, ReadBuf, duplex};
    use tokio::task::JoinHandle;
    use tokio::time::timeout;

    use super::*;

    const WAIT: Duration = Duration::from_secs(5);

    struct Counted {
        inner: DuplexStream,
        read: Arc<AtomicUsize>,
    }

    impl AsyncRead for Counted {
        fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
            let before = buf.filled().len();
            let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
            self.read.fetch_add(buf.filled().len() - before, Ordering::SeqCst);
            polled
        }
    }

    impl AsyncWrite for Counted {
        fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
            Pin::new(&mut self.inner).poll_write(cx, buf)
        }

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.inner).poll_flush(cx)
        }

        fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.inner).poll_shutdown(cx)
        }
    }

    struct Ends {
        peer: DuplexStream,
        agent: DuplexStream,
        read: Arc<AtomicUsize>,
        relay: JoinHandle<()>,
    }

    fn start() -> Ends {
        let (peer, near_peer) = duplex(1 << 20);
        let (agent, near_agent) = duplex(1 << 20);
        let read = Arc::<AtomicUsize>::default();
        let counted = Counted {
            inner: near_peer,
            read: read.clone(),
        };
        let relay = tokio::spawn(relay(counted, near_agent));
        Ends { peer, agent, read, relay }
    }

    fn message(type_: u8, body: &[u8]) -> Vec<u8> {
        let length = u32::try_from(body.len() + 1).unwrap().to_be_bytes();
        [&length[..], &[type_], body].concat()
    }

    async fn received(from: &mut DuplexStream, len: usize) -> Vec<u8> {
        let mut got = vec![0; len];
        timeout(WAIT, from.read_exact(&mut got)).await.expect("nothing arrived").unwrap();
        got
    }

    async fn read_by_relay(ends: &Ends, len: usize) {
        let deadline = Instant::now() + WAIT;
        while ends.read.load(Ordering::SeqCst) < len {
            assert!(Instant::now() < deadline, "the relay did not read {len} bytes from the peer");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn relay_ended(ends: Ends) -> DuplexStream {
        timeout(WAIT, ends.relay).await.expect("the relay did not end").unwrap();
        ends.agent
    }

    #[tokio::test]
    async fn an_agent_closing_while_idle_ends_the_relay() {
        let mut ends = start();
        let first = message(REQUEST_IDENTITIES, b"first");
        ends.peer.write_all(&first).await.unwrap();
        assert_eq!(received(&mut ends.agent, first.len()).await, first);
        ends.agent.write_all(&message(12, b"first")).await.unwrap();
        assert_eq!(received(&mut ends.peer, first.len()).await, message(12, b"first"));
        drop(ends.agent);
        timeout(WAIT, ends.relay).await.expect("the relay did not end").unwrap();
        assert_eq!(ends.read.load(Ordering::SeqCst), first.len());
    }

    #[tokio::test]
    async fn a_peer_eof_while_the_agent_is_silent_ends_the_relay() {
        let mut ends = start();
        let request = message(SIGN_REQUEST, b"sign");
        ends.peer.write_all(&request).await.unwrap();
        assert_eq!(received(&mut ends.agent, request.len()).await, request);
        ends.peer.shutdown().await.unwrap();
        relay_ended(ends).await;
    }

    #[tokio::test]
    async fn a_request_sent_during_the_wait_is_answered_after_the_first() {
        let mut ends = start();
        let (first, second) = (message(REQUEST_IDENTITIES, b"first"), message(SIGN_REQUEST, &[7; 300]));
        ends.peer.write_all(&first).await.unwrap();
        assert_eq!(received(&mut ends.agent, first.len()).await, first);
        ends.peer.write_all(&second).await.unwrap();
        read_by_relay(&ends, first.len() + second.len()).await;
        let answers = [message(12, b"first"), message(14, &[7; 300])];
        ends.agent.write_all(&answers[0]).await.unwrap();
        assert_eq!(received(&mut ends.agent, second.len()).await, second);
        ends.agent.write_all(&answers[1]).await.unwrap();
        let expected = answers.concat();
        assert_eq!(received(&mut ends.peer, expected.len()).await, expected);
    }

    #[tokio::test]
    async fn a_disallowed_request_during_the_wait_fails_after_the_first_answer() {
        let mut ends = start();
        let (first, added, after) = (
            message(REQUEST_IDENTITIES, b"first"),
            message(17, b"key"),
            message(REQUEST_IDENTITIES, b"after"),
        );
        ends.peer.write_all(&first).await.unwrap();
        assert_eq!(received(&mut ends.agent, first.len()).await, first);
        ends.peer.write_all(&added).await.unwrap();
        read_by_relay(&ends, first.len() + added.len()).await;
        ends.agent.write_all(&message(12, b"first")).await.unwrap();
        let expected = [&message(12, b"first")[..], &FAILURE].concat();
        assert_eq!(received(&mut ends.peer, expected.len()).await, expected);
        ends.peer.write_all(&after).await.unwrap();
        assert_eq!(received(&mut ends.agent, after.len()).await, after);
    }

    #[tokio::test]
    async fn look_ahead_stops_at_one_frame_and_every_request_is_answered() {
        let mut ends = start();
        let first = message(REQUEST_IDENTITIES, b"first");
        let full = message(SIGN_REQUEST, &vec![9; LIMIT - 1]);
        let last = message(REQUEST_IDENTITIES, b"last");
        assert_eq!(full.len(), 4 + LIMIT);
        ends.peer.write_all(&[&first[..], &full, &last].concat()).await.unwrap();
        assert_eq!(received(&mut ends.agent, first.len()).await, first);
        read_by_relay(&ends, first.len() + full.len()).await;
        assert_eq!(ends.read.load(Ordering::SeqCst), first.len() + full.len());
        let answers = [message(12, b"first"), message(14, b"full"), message(12, b"last")];
        ends.agent.write_all(&answers[0]).await.unwrap();
        assert_eq!(received(&mut ends.agent, full.len()).await, full);
        ends.agent.write_all(&answers[1]).await.unwrap();
        assert_eq!(received(&mut ends.agent, last.len()).await, last);
        ends.agent.write_all(&answers[2]).await.unwrap();
        let expected = answers.concat();
        assert_eq!(received(&mut ends.peer, expected.len()).await, expected);
    }

    #[tokio::test]
    async fn an_oversized_length_during_the_wait_ends_the_relay_after_the_answer() {
        let mut ends = start();
        let first = message(REQUEST_IDENTITIES, b"first");
        let oversized = [0, 4, 0, 1, REQUEST_IDENTITIES];
        ends.peer.write_all(&first).await.unwrap();
        assert_eq!(received(&mut ends.agent, first.len()).await, first);
        ends.peer.write_all(&oversized).await.unwrap();
        read_by_relay(&ends, first.len() + oversized.len()).await;
        ends.agent.write_all(&message(12, b"first")).await.unwrap();
        assert_eq!(received(&mut ends.peer, first.len()).await, message(12, b"first"));
        let mut agent = relay_ended(ends).await;
        let mut rest = Vec::new();
        timeout(WAIT, agent.read_to_end(&mut rest)).await.unwrap().unwrap();
        assert!(rest.is_empty(), "{rest:?}");
    }
}
