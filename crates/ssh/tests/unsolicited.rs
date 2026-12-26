//! Channels the server opens towards the client: with no remote forward registered every typed
//! kind is refused with `AdministrativelyProhibited`; a jump hop refuses a forwarded channel even
//! for a port the target has registered.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{Script, hop, id, local, route};
use rokan_ssh::auth::AuthKind;
use rokan_ssh::channel::ChannelOwner;
use rokan_ssh::transport::connect;
use rokan_ssh_testkit::{ServerConfig, Solicited, TestServer, Unsolicited, ed25519_key};
use russh::MethodKind::Password;
use tokio::net::TcpStream;
use tokio::sync::mpsc;

async fn server(seed: u8) -> TestServer {
    TestServer::start(ServerConfig {
        host_key: ed25519_key(seed),
        methods: vec![vec![Password]],
        ..ServerConfig::default()
    })
    .await
}

fn prohibited() -> Solicited {
    Solicited::Rejected("AdministrativelyProhibited".to_owned())
}

#[tokio::test]
async fn unsolicited_channels_are_rejected() {
    let server = server(0xA0).await;
    let transport = connect(local(server.port(), vec![AuthKind::Password]), Arc::new(Script::default()))
        .await
        .unwrap();
    for kind in [
        Unsolicited::Session,
        Unsolicited::DirectTcpip,
        Unsolicited::DirectStreamlocal,
        Unsolicited::ForwardedTcpip(4000),
        Unsolicited::ForwardedStreamlocal,
        Unsolicited::Agent,
        Unsolicited::X11,
    ] {
        assert_eq!(server.open_unsolicited(kind).await, prohibited(), "{kind:?}");
        assert_eq!(transport.channel_count(), 0, "{kind:?}");
    }
    transport
        .open_session(ChannelOwner::Command(id(1)), None, Some("exit 0".to_owned()), Box::new(|_| {}))
        .await
        .unwrap();
}

#[tokio::test]
async fn jump_hop_rejects_forwarded_channels() {
    let jump = server(0xA1).await;
    let target = server(0xA2).await;
    let spec = route(vec![
        hop("127.0.0.1", jump.port(), "jumper", vec![AuthKind::Password]),
        hop("target.test", target.port(), "alice", vec![AuthKind::Password]),
    ]);
    let transport = connect(spec, Arc::new(Script::default())).await.unwrap();
    let (tx, mut accepted) = mpsc::unbounded_channel();
    let accept = Box::new(move |forwarded| {
        let _ = tx.send(forwarded);
    });
    let forward = transport.forward_remote(ChannelOwner::Forward(id(1)), "127.0.0.1", 0, accept).await.unwrap();
    let port = forward.port();
    assert_eq!(jump.open_unsolicited(Unsolicited::ForwardedTcpip(port.into())).await, prohibited());
    let _tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let delivered = tokio::time::timeout(Duration::from_secs(5), accepted.recv()).await.unwrap();
    assert!(delivered.is_some());
}
