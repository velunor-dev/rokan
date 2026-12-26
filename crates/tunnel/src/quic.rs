//! A link over QUIC: one connection per peer, opened by the side that dials. A visitor is one bidirectional stream,
//! opened by the entry whichever side dialed, that begins with `OPEN` and the frame of rules.rs. A stream with `ASK` and
//! a rule number asks whether the other side has that UDP rule and carries nothing. UDP packets are datagrams
//! (datagram.rs).
//! QUIC's own keepalive and idle time-out are the state of the link. A newer connection takes the place of an older one.
//!
//! The dialing side finishes the handshake before the other has checked its key, so it counts the link as up only once
//! the server's HANDSHAKE_DONE has arrived; quinn shows that in the statistics only, which is why `confirmed` looks
//! there every few milliseconds.
//!
//! Unauthenticated connections share the gate of the TCP port. A source address can be forged until it has answered a
//! retry, so forged ones get no more than a part of the gate (`Gate::crowded`) and cannot lock an honest peer out.
//! `UNSEEN` has room for the two or three packets of a handshake that arrive before we have looked at a connection. A
//! key that one side does not accept shows as a TLS alert (RFC 9001, 4.8).
//! The other side may open as many streams as its rules here have places, and as many again, so that what is above a
//! limit gets an answer.
//! The keys for stateless resets and connection numbers come from the private key: after a crash the process can still
//! tell its peers that their connections are gone, instead of leaving them to the idle time-out.
//!
//! All visitors of a peer share the connection window, so 64 streams whose data is not taken would stop all the others.
//! Therefore no more than `Limits::slow_most` slow ones are kept (`rules::copy`), which is half of that window.
//!
//! quinn gives up its socket after an error while receiving, so the port is then opened again.

use std::io;
use std::net::SocketAddr;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::{ClientConfig, Connection, ConnectionError, Endpoint, EndpointConfig, Incoming, ServerConfig, TokioRuntime, TransportConfig, VarInt};
use quinn_proto::HashedConnectionIdGenerator;
use ring::hmac;
use rokan_collect::tunnel::{PublicKey, Transport};
use rustls::pki_types::CertificateDer;
use tokio::io::AsyncReadExt;
use tokio::task::{JoinHandle, consume_budget};
use tokio::time::sleep;

use crate::datagram::{self, Parts};
use crate::rules::{self, Carrier, Link};
use crate::{Limits, Pass, Retry, Shared, bound, tcp, within};

const STREAM_WINDOW: u32 = 2 << 20;
const CONNECTION_WINDOW: u32 = 128 << 20;
const SEND_WINDOW: u64 = 16 << 20;
const UNSEEN: u64 = 16 << 10;
pub(crate) const ASK: u8 = 3;
const CLOSED: VarInt = VarInt::from_u32(0);

fn transport(limits: &Limits) -> io::Result<Arc<TransportConfig>> {
    let mut config = TransportConfig::default();
    config
        .max_concurrent_bidi_streams(CLOSED)
        .max_concurrent_uni_streams(CLOSED)
        .stream_receive_window(STREAM_WINDOW.into())
        .receive_window(CONNECTION_WINDOW.into())
        .send_window(SEND_WINDOW)
        .keep_alive_interval(Some(limits.keepalive))
        .max_idle_timeout(Some(limits.silence.try_into().map_err(io::Error::other)?));
    Ok(Arc::new(config))
}

pub(crate) fn listen(shared: &Arc<Shared>, port: u16) -> JoinHandle<()> {
    let open = {
        let shared = shared.clone();
        move || endpoint(&shared, port)
    };
    let first = open();
    shared.listening(Transport::Quic, port, first.as_ref().err());
    tokio::spawn(keep(shared.clone(), port, first, open))
}

pub(crate) async fn keep(shared: Arc<Shared>, port: u16, mut first: io::Result<Endpoint>, open: impl Fn() -> io::Result<Endpoint>) {
    loop {
        let endpoint = bound(&shared.limits, first, &open).await;
        shared.listening(Transport::Quic, port, None);
        while let Some(incoming) = endpoint.accept().await {
            let source = incoming.remote_address().ip();
            if incoming.may_retry() && shared.gate.crowded(source, &shared.limits) {
                let _ = incoming.retry();
                continue;
            }
            match shared.gate.enter(source, &shared.limits) {
                Some(pass) => drop(tokio::spawn(admitted(shared.clone(), incoming, pass))),
                None => {
                    shared.turned_away();
                    incoming.refuse();
                }
            }
        }
        let error = io::Error::other("the socket failed");
        shared.listening(Transport::Quic, port, Some(&error));
        first = Err(error);
    }
}

pub(crate) fn server(shared: &Shared) -> io::Result<ServerConfig> {
    let crypto = QuicServerConfig::try_from(shared.identity.server(shared.keys(Transport::Quic).clone())).map_err(io::Error::other)?;
    let mut server = ServerConfig::with_crypto(Arc::new(crypto));
    let pending = shared.limits.pending;
    server
        .transport_config(transport(&shared.limits)?)
        .max_incoming(pending)
        .incoming_buffer_size(UNSEEN)
        .incoming_buffer_size_total(UNSEEN * pending as u64);
    Ok(server)
}

fn endpoint(shared: &Shared, port: u16) -> io::Result<Endpoint> {
    let derived = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, b"rokan-tunnel stateless reset"), &shared.identity.document);
    let (reset, ids) = derived.as_ref().split_at(24);
    let ids = u64::from_be_bytes(ids.try_into().map_err(io::Error::other)?);
    let mut config = EndpointConfig::new(Arc::new(hmac::Key::new(hmac::HMAC_SHA256, reset)));
    config.cid_generator(move || Box::new(HashedConnectionIdGenerator::from_key(ids)));
    Endpoint::new(config, Some(server(shared)?), tcp::datagrams(port)?, Arc::new(TokioRuntime))
}

async fn admitted(shared: Arc<Shared>, incoming: Incoming, pass: Pass) -> io::Result<()> {
    let connection = within(shared.limits.handshake, async { Ok(incoming.accept()?.await?) }).await?;
    let identity = connection
        .peer_identity()
        .and_then(|identity| identity.downcast::<Vec<CertificateDer<'static>>>().ok());
    let key = identity.and_then(|keys| PublicKey::from_spki(keys.first()?));
    let Some(link) = key.and_then(|key| shared.accepted(&key, Transport::Quic)) else {
        connection.close(CLOSED, b"");
        return Ok(());
    };
    shared.gate.knows(&link.key, pass);
    established(&shared, &link, connection).await;
    Ok(())
}

pub(crate) async fn session(shared: &Arc<Shared>, link: &Arc<Link>, retry: &mut Retry) -> io::Error {
    let addresses = match link.addresses().await {
        Ok(addresses) => addresses,
        Err(error) => return error,
    };
    let mut result = Err(io::ErrorKind::NotFound.into());
    for address in addresses {
        result = within(shared.limits.handshake, connect(shared, link, address)).await;
        if result.is_ok() {
            break;
        }
    }
    match result {
        Ok(connection) => {
            retry.reset();
            established(shared, link, connection).await
        }
        Err(error) => error,
    }
}

async fn connect(shared: &Shared, link: &Link, address: SocketAddr) -> io::Result<Connection> {
    let crypto = QuicClientConfig::try_from(shared.identity.client(&link.key)).map_err(io::Error::other)?;
    let mut config = ClientConfig::new(Arc::new(crypto));
    config.transport_config(transport(&shared.limits)?);
    let endpoint = Endpoint::new(EndpointConfig::default(), None, tcp::datagrams(0)?, Arc::new(TokioRuntime))?;
    let connection = endpoint.connect_with(config, address, "peer").map_err(io::Error::other)?.await?;
    confirmed(&connection).await?;
    Ok(connection)
}

async fn confirmed(connection: &Connection) -> Result<(), ConnectionError> {
    while connection.stats().frame_rx.handshake_done == 0 {
        tokio::select! {
            error = connection.closed() => return Err(error),
            () = sleep(Duration::from_millis(5)) => {}
        }
    }
    Ok(())
}

pub(crate) fn refused(error: &ConnectionError) -> bool {
    let code = match error {
        ConnectionError::TransportError(error) => error.code,
        ConnectionError::ConnectionClosed(close) => close.error_code,
        _ => return false,
    };
    (0x100..0x200).contains(&u64::from(code))
}

async fn established(shared: &Arc<Shared>, link: &Arc<Link>, connection: Connection) -> io::Error {
    let mut exits = link.exits.subscribe();
    let allow = |exits: u32| connection.set_max_concurrent_bi_streams((exits + 1).saturating_mul(shared.limits.connections).into());
    allow(*exits.borrow_and_update());
    let mut stop = pin!(link.stop.wait());
    let mut parts = Parts::new(&shared.limits);
    link.connected(&connection);
    let error = loop {
        consume_budget().await;
        tokio::select! {
            () = &mut stop => {
                connection.close(CLOSED, b"");
                break ConnectionError::LocallyClosed;
            }
            _ = exits.changed() => allow(*exits.borrow_and_update()),
            stream = connection.accept_bi() => match stream {
                Ok((send, recv)) => drop(tokio::spawn(serve(shared.clone(), link.clone(), Carrier::quic(&connection, send, recv)))),
                Err(error) => break error,
            },
            datagram = connection.read_datagram() => match datagram {
                Ok(datagram) => {
                    if let Some(packet) = parts.take(datagram) {
                        datagram::deliver(shared, link, &packet);
                    }
                }
                Err(error) => break error,
            },
        }
    };
    let error = io::Error::from(error);
    link.disconnected(&connection, &error);
    error
}

async fn serve(shared: Arc<Shared>, link: Arc<Link>, mut carrier: Carrier) -> io::Result<()> {
    let (kind, id) = within(shared.limits.first, async { Ok((carrier.read_u8().await?, carrier.read_u32().await?)) }).await?;
    match kind {
        tcp::OPEN => rules::exit(&shared.limits, &link, id, carrier).await,
        ASK => rules::answer(&shared.limits, &link, id, carrier).await,
        _ => {}
    }
    Ok(())
}
