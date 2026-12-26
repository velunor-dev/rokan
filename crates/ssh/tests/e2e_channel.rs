//! Session channels against the OpenSSH container; run through `scripts/e2e.sh`. OpenSSH stops
//! adjusting the window while the remote process does not read (`sleep N; cat >/dev/null`),
//! which the in-process russh server never does, so the window-blocking cases live here.

mod common;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc as std_mpsc};
use std::time::Duration;

use common::{Script, echo, id, spec};
use rokan_ssh::auth::AuthKind;
use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner, SessionChannel};
use rokan_ssh::transport::{Transport, connect};
use rokan_ssh_testkit::E2eEnv;
use tokio::sync::mpsc;

const PASSWORD: &str = "rokan-test-pw";
const MIB: usize = 1024 * 1024;

async fn transport() -> Transport {
    let env = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let mut spec = spec(&env.host, env.port, "pw", vec![AuthKind::Password]);
    spec.timeouts.keepalive = Some(Duration::from_secs(1));
    let script = Arc::new(Script {
        trusted: vec![env.host_key.clone()],
        password: Ok(Some(PASSWORD.to_owned())),
        ..Script::default()
    });
    connect(spec, script).await.unwrap()
}

async fn exec(transport: &Transport, command: &str) -> (SessionChannel, mpsc::UnboundedReceiver<ChannelEvent>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let sink = Box::new(move |event| {
        let _ = tx.send(event);
    });
    let channel = transport
        .open_session(ChannelOwner::Command(id(1)), None, Some(command.to_owned()), sink)
        .await
        .unwrap();
    (channel, rx)
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_write_waits_for_window() {
    let transport = transport().await;
    let (channel, _events) = exec(&transport, "sleep 2; cat >/dev/null").await;
    let data = vec![b'a'; 64 * MIB];
    let write = channel.write(&data);
    tokio::pin!(write);
    assert!(tokio::time::timeout(Duration::from_millis(1500), &mut write).await.is_err());
    assert_eq!(tokio::time::timeout(Duration::from_secs(60), write).await.unwrap(), Ok(()));
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_peer_close_with_pending_write() {
    let transport = transport().await;
    let (channel, _events) = exec(&transport, "sleep 1; exit 0").await;
    let data = vec![b'a'; 64 * MIB];
    let result = tokio::time::timeout(Duration::from_secs(3), channel.write(&data)).await;
    assert_eq!(result.expect("write still pending 3 s after the peer closed"), Err(ChannelError::Closed));
    let (other, mut echoes) = exec(&transport, "cat").await;
    assert!(echo(&other, &mut echoes).await < Duration::from_secs(1));
    assert!(!transport.is_closed());
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_write_cancelled_by_drop() {
    let transport = transport().await;
    let (channel, _events) = exec(&transport, "sleep 2; cat >/dev/null").await;
    let data = vec![b'a'; 64 * MIB];
    assert!(tokio::time::timeout(Duration::from_millis(100), channel.write(&data)).await.is_err());
    let after = tokio::time::timeout(Duration::from_secs(10), channel.write(b"x")).await;
    assert_eq!(after.expect("write after a dropped write did not finish"), Ok(()));
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_flood_does_not_stall_keepalive() {
    let transport = transport().await;
    let (echo_channel, mut echoes) = exec(&transport, "cat").await;
    echo(&echo_channel, &mut echoes).await;
    let received = Arc::new(AtomicU64::new(0));
    let (done_tx, done_rx) = std_mpsc::channel();
    let total = received.clone();
    let sink = Box::new(move |event| match event {
        ChannelEvent::Data(data) => {
            total.fetch_add(data.len() as u64, Ordering::SeqCst);
        }
        ChannelEvent::Closed(reason) => done_tx.send(reason).unwrap(),
        _ => {}
    });
    let _flood = transport
        .open_session(ChannelOwner::Command(id(2)), None, Some("head -c 500000000 /dev/zero".to_owned()), sink)
        .await
        .unwrap();
    let mut samples = Vec::new();
    while done_rx.try_recv().is_err() {
        samples.push(echo(&echo_channel, &mut echoes).await);
        assert!(!transport.is_closed());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(received.load(Ordering::SeqCst), 500_000_000);
    assert!(!samples.is_empty(), "no echo sample during the flood");
    let worst = samples.iter().max().unwrap();
    assert!(*worst < Duration::from_secs(1), "worst echo {worst:?} of {} samples", samples.len());
    assert!(!transport.is_closed());
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_peer_exits_while_we_write() {
    let transport = transport().await;
    let (channel, _events) = exec(&transport, "head -c 1 >/dev/null; exit 0").await;
    let data = vec![b'a'; 10 * MIB];
    let result = tokio::time::timeout(Duration::from_secs(5), channel.write(&data)).await;
    assert_eq!(result.expect("write still pending 5 s after the peer exited"), Err(ChannelError::Closed));
    let (other, mut echoes) = exec(&transport, "cat").await;
    assert!(echo(&other, &mut echoes).await < Duration::from_secs(1));
}
