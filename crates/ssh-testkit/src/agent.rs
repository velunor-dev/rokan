//! An ssh-agent for tests: russh's own agent server on a Unix socket the test names, holding the
//! given keys without constraints. Dropping the `TestAgent` stops it.

use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};

use futures_core::Stream;
use russh::keys::PrivateKey;
use russh::keys::agent::client::AgentClient;
use russh::keys::agent::server::serve;
use tokio::net::{UnixListener, UnixStream};
use tokio::task::JoinHandle;

pub struct TestAgent(JoinHandle<()>, Arc<AtomicUsize>);

impl TestAgent {
    pub async fn start(socket: &Path, keys: &[PrivateKey]) -> TestAgent {
        let listener = UnixListener::bind(socket).unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let incoming = Incoming(listener, count.clone());
        let task = tokio::spawn(async move {
            let _ = serve(incoming, ()).await;
        });
        let mut client = AgentClient::connect_uds(socket).await.unwrap();
        for key in keys {
            client.add_identity(key, &[]).await.unwrap();
        }
        TestAgent(task, count)
    }

    pub fn connections(&self) -> usize {
        self.1.load(Ordering::SeqCst)
    }
}

impl Drop for TestAgent {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Incoming(UnixListener, Arc<AtomicUsize>);

impl Stream for Incoming {
    type Item = std::io::Result<UnixStream>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let (stream, _) = std::task::ready!(self.0.poll_accept(cx))?;
        self.1.fetch_add(1, Ordering::SeqCst);
        Poll::Ready(Some(Ok(stream)))
    }
}
