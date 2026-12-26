//! russh handshake and server-initiated channel admission. Reject host certificates and verify
//! plain keys before authentication. Pause the shared deadline only while unexpired and recheck
//! it after timer wakes. Dropping connect_stream leaves russh's task running, so abort both
//! stream I/O and the host-key callback when a hop is abandoned.
//!
//! Never wait on a channel consumer inside russh's session loop. Only active remote forwards
//! (forward.rs) and authorized agent bridges may enter. Jump hosts get neither.
//!
//! russh wakes the requester before invoking ordered reply callbacks. Wait for the PTY callback
//! and mark the agent request outstanding under the admission lock before sending it. Only
//! success for a live outstanding request grants access. Remove records on ambiguous replies.
//! Claim cancellation clears liveness under the same lock even if the opening task still owns
//! its Lease.
//!
//! Reserve a slot and register the transport user under that lock while a live grant exists.
//! Losing the last grant advances the revocation generation. A replacement grant must never
//! revive an older bridge. Poll revocation and channel or transport closure before connecting
//! or relaying (see relay.rs). Release the agent stream and channel before returning the slot and
//! registration.

use std::collections::HashMap;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use russh::client::{self, ChannelOpenHandle, DisconnectReason, Msg};
use russh::keys::PublicKeyOrCertificate;
use russh::{Channel, ChannelId, ChannelOpenFailure};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{Notify, watch};
use tokio::time::{Instant, sleep_until};

use crate::auth::AgentSource;
use crate::channel::{ChannelOwner, Owners, Registration};
use crate::forward::{Forwarded, Forwards};
use crate::stream::StreamChannel;
use crate::transport::Disconnect;
use crate::{Endpoint, Interaction};

#[derive(Clone, Copy)]
enum Clock {
    Running(Instant),
    Paused(Duration),
}

#[derive(Clone)]
pub(crate) struct Deadline(watch::Sender<Clock>);

impl Deadline {
    pub(crate) fn new(budget: Duration) -> Deadline {
        Deadline(watch::Sender::new(Clock::Running(Instant::now() + budget)))
    }

    fn pause(&self) -> bool {
        self.0.send_if_modified(|clock| match *clock {
            Clock::Running(end) if Instant::now() < end => {
                *clock = Clock::Paused(end - Instant::now());
                true
            }
            _ => false,
        })
    }

    pub(crate) fn is_expired(&self) -> bool {
        matches!(*self.0.borrow(), Clock::Running(end) if Instant::now() >= end)
    }

    fn resume(&self) {
        self.0.send_modify(|clock| {
            if let Clock::Paused(left) = *clock {
                *clock = Clock::Running(Instant::now() + left);
            }
        });
    }

    pub(crate) async fn expired(&self) {
        let mut clock = self.0.subscribe();
        loop {
            let now = *clock.borrow_and_update();
            match now {
                Clock::Running(end) if Instant::now() >= end => return,
                Clock::Running(end) => tokio::select! {
                    () = sleep_until(end) => {}
                    _ = clock.changed() => {}
                },
                Clock::Paused(_) => {
                    let _ = clock.changed().await;
                }
            }
        }
    }
}

pub(crate) fn record(closed: &watch::Sender<Option<Disconnect>>, reason: Disconnect) {
    closed.send_if_modified(|current| {
        if current.is_some() {
            return false;
        }
        let cause = match &reason {
            Disconnect::Local => "local",
            Disconnect::KeepaliveTimeout => "keepalive timeout",
            Disconnect::ByServer(_) => "server",
            Disconnect::Io(_) => "I/O",
        };
        log::info!(target: "ssh.connect", "disconnected reason={cause}");
        *current = Some(reason);
        true
    });
}

pub(crate) struct ClientHandler {
    pub(crate) hop: usize,
    pub(crate) endpoint: Endpoint,
    pub(crate) interaction: Arc<dyn Interaction>,
    pub(crate) deadline: Deadline,
    pub(crate) abort: Arc<Abort>,
    pub(crate) closed: watch::Sender<Option<Disconnect>>,
    pub(crate) forwards: Forwards,
    pub(crate) agent: Option<Agent>,
    pub(crate) windows: Arc<AtomicBool>,
}

const BRIDGES: usize = 8;
const WINDOWS: &[u8] = b"OpenSSH_for_Windows";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shell {
    Pty,
    PtyConfirmed,
    Outstanding,
    Granted,
    Refused,
}

struct Record {
    shell: Shell,
    alive: Arc<AtomicBool>,
}

#[derive(Default)]
struct Admission {
    shells: HashMap<u32, Record>,
    bridges: usize,
    revocation: u64,
}

impl Admission {
    fn granted(&self) -> bool {
        self.shells
            .values()
            .any(|record| record.shell == Shell::Granted && record.alive.load(Ordering::SeqCst))
    }

    fn settle(&mut self) {
        if !self.granted() {
            self.revocation += 1;
        }
    }

    fn remove(&mut self, channel: u32) -> bool {
        let removed = self.shells.remove(&channel).is_some();
        if removed {
            self.settle();
        }
        removed
    }
}

type State = Arc<watch::Sender<Admission>>;

#[derive(Clone)]
pub(crate) struct Agent {
    source: AgentSource,
    admission: State,
}

pub(crate) struct Claim {
    admission: State,
    alive: Arc<AtomicBool>,
    kept: bool,
}

pub(crate) struct Lease {
    admission: State,
    channel: u32,
}

struct Slot {
    admission: State,
    revocation: u64,
}

impl Agent {
    pub(crate) fn new(source: AgentSource) -> Agent {
        Agent {
            source,
            admission: Arc::new(watch::Sender::new(Admission::default())),
        }
    }

    pub(crate) fn claim(&self) -> Claim {
        Claim {
            admission: self.admission.clone(),
            alive: Arc::new(AtomicBool::new(true)),
            kept: false,
        }
    }

    pub(crate) fn lease(&self, channel: u32, alive: Arc<AtomicBool>) -> Lease {
        self.admission.send_modify(|admission| {
            admission.shells.insert(channel, Record { shell: Shell::Pty, alive });
        });
        Lease {
            admission: self.admission.clone(),
            channel,
        }
    }

    fn answered(&self, channel: u32, success: bool) {
        self.admission.send_if_modified(|admission| {
            let Some(record) = admission.shells.get_mut(&channel) else {
                return false;
            };
            record.shell = match (record.shell, success) {
                (Shell::Pty, true) => Shell::PtyConfirmed,
                (Shell::Outstanding, true) if record.alive.load(Ordering::SeqCst) => Shell::Granted,
                (Shell::Outstanding, _) => Shell::Refused,
                (Shell::Granted, true) | (Shell::Refused, _) => return false,
                (Shell::Pty | Shell::PtyConfirmed | Shell::Granted, _) => return admission.remove(channel),
            };
            true
        });
    }

    fn forget(&self, channel: u32) {
        self.admission.send_if_modified(|admission| admission.remove(channel));
    }

    fn admit(&self, owners: &Arc<Owners>) -> Result<(Slot, Registration), ChannelOpenFailure> {
        let mut admitted = Err(ChannelOpenFailure::AdministrativelyProhibited);
        self.admission.send_if_modified(|admission| {
            if !admission.granted() {
                return false;
            }
            if admission.bridges >= BRIDGES {
                admitted = Err(ChannelOpenFailure::ResourceShortage);
                return false;
            }
            if let Some(registration) = Registration::new(owners, ChannelOwner::Agent) {
                admission.bridges += 1;
                admitted = Ok((registration, admission.revocation));
            }
            false
        });
        admitted.map(|(registration, revocation)| {
            let slot = Slot {
                admission: self.admission.clone(),
                revocation,
            };
            (slot, registration)
        })
    }
}

impl Claim {
    pub(crate) fn alive(&self) -> Arc<AtomicBool> {
        self.alive.clone()
    }

    pub(crate) fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if !self.kept {
            self.admission.send_modify(|admission| {
                self.alive.store(false, Ordering::SeqCst);
                admission.settle();
            });
        }
    }
}

impl Lease {
    pub(crate) async fn ask(&self) -> bool {
        let mut changes = self.admission.subscribe();
        let _ = changes
            .wait_for(|admission| admission.shells.get(&self.channel).is_none_or(|record| record.shell != Shell::Pty))
            .await;
        let mut asked = false;
        self.admission.send_if_modified(|admission| {
            if let Some(record) = admission.shells.get_mut(&self.channel)
                && record.shell == Shell::PtyConfirmed
            {
                record.shell = Shell::Outstanding;
                asked = true;
            }
            false
        });
        asked
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.admission.send_if_modified(|admission| admission.remove(self.channel));
    }
}

impl Slot {
    fn revoked(&self) -> impl Future<Output = ()> + Send + 'static {
        let (mut admission, revocation) = (self.admission.subscribe(), self.revocation);
        async move {
            let _ = admission.wait_for(|admission| admission.revocation != revocation).await;
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.admission.send_if_modified(|admission| {
            admission.bridges -= 1;
            false
        });
    }
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn auth_banner(&mut self, banner: &str, _session: &mut client::Session) -> Result<(), Self::Error> {
        self.interaction.banner(self.hop, banner);
        Ok(())
    }

    async fn kex_done(&mut self, _: Option<&[u8]>, names: &russh::Names, session: &mut client::Session) -> Result<(), Self::Error> {
        let windows = session.remote_sshid().windows(WINDOWS.len()).any(|part| part == WINDOWS);
        self.windows.store(windows, Ordering::SeqCst);
        log::info!(target: "ssh.connect", "handshake hop={} kex={} key={} cipher={} mac={}", self.hop, names.kex.as_ref(), names.key.as_str(), names.cipher.as_ref(), names.server_mac.as_ref());
        Ok(())
    }

    async fn check_server_key(&mut self, server_public_key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = server_public_key else {
            return Ok(false);
        };
        if !self.deadline.pause() {
            return Ok(false);
        }
        let accepted = tokio::select! {
            accepted = self.interaction.verify_host_key(self.hop, &self.endpoint, key) => accepted,
            () = self.abort.aborted() => false,
        };
        self.deadline.resume();
        Ok(accepted)
    }

    async fn disconnected(&mut self, reason: DisconnectReason<Self::Error>) -> Result<(), Self::Error> {
        let reason = match reason {
            DisconnectReason::ReceivedDisconnect(info) if info.message.is_empty() => Disconnect::ByServer(format!("{:?}", info.reason_code)),
            DisconnectReason::ReceivedDisconnect(info) => Disconnect::ByServer(info.message),
            DisconnectReason::Error(russh::Error::KeepaliveTimeout) => Disconnect::KeepaliveTimeout,
            DisconnectReason::Error(error) => Disconnect::Io(error.to_string()),
        };
        record(&self.closed, reason);
        Ok(())
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<Msg>,
        _connected_address: &str,
        connected_port: u32,
        originator_address: &str,
        originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        match self.forwards.admit(connected_port) {
            Ok((permit, registration)) => {
                reply.accept().await;
                permit.send(Forwarded {
                    stream: StreamChannel::start(channel, self.closed.subscribe(), registration),
                    originator: (originator_address.to_owned(), originator_port),
                });
            }
            Err(reason) => reply.reject(reason).await,
        }
        Ok(())
    }

    async fn server_channel_open_forwarded_streamlocal(
        &mut self,
        _channel: Channel<Msg>,
        _socket_path: &str,
        reply: ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        prohibit(reply).await
    }

    async fn channel_success(&mut self, channel: ChannelId, _session: &mut client::Session) -> Result<(), Self::Error> {
        if let Some(agent) = &self.agent {
            agent.answered(channel.into(), true);
        }
        Ok(())
    }

    async fn channel_failure(&mut self, channel: ChannelId, _session: &mut client::Session) -> Result<(), Self::Error> {
        if let Some(agent) = &self.agent {
            agent.answered(channel.into(), false);
        }
        Ok(())
    }

    async fn channel_close(&mut self, channel: ChannelId, _session: &mut client::Session) -> Result<(), Self::Error> {
        if let Some(agent) = &self.agent {
            agent.forget(channel.into());
        }
        Ok(())
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        let Some(agent) = &self.agent else {
            return prohibit(reply).await;
        };
        match agent.admit(&self.forwards.owners) {
            Ok((slot, registration)) => {
                reply.accept().await;
                let stream = StreamChannel::start(channel, self.closed.subscribe(), registration);
                let (source, interaction) = (agent.source.clone(), self.interaction.clone());
                tokio::spawn(bridge(stream, slot, source, interaction, self.closed.subscribe()));
            }
            Err(reason) => reply.reject(reason).await,
        }
        Ok(())
    }

    async fn server_channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        prohibit(reply).await
    }

    async fn server_channel_open_direct_tcpip(
        &mut self,
        _channel: Channel<Msg>,
        _host_to_connect: &str,
        _port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        prohibit(reply).await
    }

    async fn server_channel_open_direct_streamlocal(
        &mut self,
        _channel: Channel<Msg>,
        _socket_path: &str,
        reply: ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        prohibit(reply).await
    }

    async fn server_channel_open_x11(
        &mut self,
        _channel: Channel<Msg>,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        prohibit(reply).await
    }
}

async fn prohibit(reply: ChannelOpenHandle) -> Result<(), russh::Error> {
    reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
    Ok(())
}

async fn bridge(
    mut stream: StreamChannel,
    slot: Slot,
    source: AgentSource,
    interaction: Arc<dyn Interaction>,
    mut transport: watch::Receiver<Option<Disconnect>>,
) {
    let mut ended = stream.closed();
    let revoked = slot.revoked();
    let gone = async move {
        tokio::select! {
            ended = ended.wait_for(Option::is_some) => drop(ended),
            lost = transport.wait_for(Option::is_some) => drop(lost),
            () = revoked => {}
        }
    };
    connect_and_relay(&mut stream, &source, source.env_sock(interaction.as_ref()), gone).await;
    drop(stream);
    drop(slot);
}

async fn connect_and_relay(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    source: &AgentSource,
    env_sock: Option<std::path::PathBuf>,
    gone: impl Future<Output = ()>,
) {
    tokio::pin!(gone);
    let connected = tokio::select! {
        biased;
        () = &mut gone => None,
        result = crate::auth::connect_agent(source, env_sock) => result,
    };
    if let Some((agent, _)) = connected {
        tokio::select! {
            biased;
            () = &mut gone => {}
            () = crate::relay::relay(stream, agent) => {}
        }
    }
}

#[derive(Default)]
pub(crate) struct Abort {
    aborted: AtomicBool,
    wakers: Mutex<[Option<Waker>; 2]>,
    notify: Notify,
}

const READ: usize = 0;
const WRITE: usize = 1;

impl Abort {
    pub(crate) fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
        for waker in self.wakers.lock().unwrap().iter_mut() {
            if let Some(waker) = waker.take() {
                waker.wake();
            }
        }
    }

    async fn aborted(&self) {
        let notified = self.notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if !self.aborted.load(Ordering::SeqCst) {
            notified.await;
        }
    }

    fn check(&self) -> io::Result<()> {
        if self.aborted.load(Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "connection aborted"));
        }
        Ok(())
    }

    fn poll<T>(&self, slot: usize, cx: &mut Context<'_>, poll: impl FnOnce(&mut Context<'_>) -> Poll<io::Result<T>>) -> Poll<io::Result<T>> {
        self.check()?;
        match poll(cx) {
            Poll::Pending => {
                self.wakers.lock().unwrap()[slot] = Some(cx.waker().clone());
                self.check()?;
                Poll::Pending
            }
            ready => ready,
        }
    }
}

#[derive(Default, Clone)]
pub(crate) struct Aborts(Vec<Arc<Abort>>);

impl Aborts {
    pub(crate) fn wrap<S>(&mut self, inner: S) -> AbortableStream<S> {
        let abort = Arc::new(Abort::default());
        self.0.push(abort.clone());
        AbortableStream { inner, abort }
    }

    pub(crate) fn abort(&self) {
        for abort in &self.0 {
            abort.abort();
        }
    }
}

impl Drop for Aborts {
    fn drop(&mut self) {
        self.abort();
    }
}

pub(crate) struct AbortableStream<S> {
    inner: S,
    abort: Arc<Abort>,
}

impl<S> AbortableStream<S> {
    pub(crate) fn abort(&self) -> Arc<Abort> {
        self.abort.clone()
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for AbortableStream<S> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        this.abort.poll(READ, cx, |cx| Pin::new(&mut this.inner).poll_read(cx, buf))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for AbortableStream<S> {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        this.abort.poll(WRITE, cx, |cx| Pin::new(&mut this.inner).poll_write(cx, buf))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        this.abort.poll(WRITE, cx, |cx| Pin::new(&mut this.inner).poll_flush(cx))
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        this.abort.poll(WRITE, cx, |cx| Pin::new(&mut this.inner).poll_shutdown(cx))
    }
}

#[cfg(test)]
mod tests {
    use std::future::{Future, poll_fn};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::time::timeout;

    use super::*;

    const WAIT: Duration = Duration::from_secs(5);
    const ROUNDS: u8 = 32;

    async fn poll_once<F: Future + Unpin>(future: &mut F) -> Poll<F::Output> {
        poll_fn(|cx| Poll::Ready(Pin::new(&mut *future).poll(cx))).await
    }

    #[tokio::test]
    async fn timer_firing_after_pause_is_ignored() {
        for _ in 0..10 {
            let deadline = Deadline::new(Duration::from_millis(20));
            let mut expired = Box::pin(deadline.expired());
            assert!(poll_once(&mut expired).await.is_pending());
            assert!(deadline.pause());
            tokio::time::sleep(Duration::from_millis(40)).await;
            assert!(timeout(Duration::from_millis(30), &mut expired).await.is_err());
            assert!(!deadline.is_expired());
        }
    }

    fn refused(agent: &Agent, owners: &Arc<Owners>) -> bool {
        agent.admit(owners).err() == Some(ChannelOpenFailure::AdministrativelyProhibited)
    }

    #[tokio::test]
    async fn unsolicited_success_does_not_grant() {
        let agent = Agent::new(AgentSource::Env);
        let owners = Arc::<Owners>::default();
        let claim = agent.claim();
        let lease = agent.lease(1, claim.alive());
        agent.answered(1, true);
        agent.answered(1, true);
        assert!(!lease.ask().await);
        agent.answered(1, false);
        assert!(refused(&agent, &owners));
    }

    #[tokio::test]
    async fn only_the_agent_requests_own_reply_grants() {
        let agent = Agent::new(AgentSource::Env);
        let owners = Arc::<Owners>::default();
        let claim = agent.claim();
        let refused_lease = agent.lease(1, claim.alive());
        agent.answered(1, true);
        assert!(refused_lease.ask().await);
        agent.answered(1, false);
        agent.answered(1, true);
        assert!(refused(&agent, &owners));
        let lease = agent.lease(2, claim.alive());
        agent.answered(2, true);
        assert!(refused(&agent, &owners));
        assert!(lease.ask().await);
        assert!(refused(&agent, &owners));
        agent.answered(2, true);
        assert!(agent.admit(&owners).is_ok());
        drop(claim);
        assert!(refused(&agent, &owners));
    }

    #[tokio::test]
    async fn a_dropped_claim_blocks_the_late_reply() {
        let agent = Agent::new(AgentSource::Env);
        let owners = Arc::<Owners>::default();
        let claim = agent.claim();
        let lease = agent.lease(1, claim.alive());
        agent.answered(1, true);
        assert!(lease.ask().await);
        drop(claim);
        agent.answered(1, true);
        assert!(refused(&agent, &owners));
        let kept = agent.claim();
        let lease = agent.lease(2, kept.alive());
        kept.keep();
        agent.answered(2, true);
        assert!(lease.ask().await);
        agent.answered(2, true);
        assert!(agent.admit(&owners).is_ok());
    }

    async fn grant(agent: &Agent, channel: u32, claim: &Claim) -> Lease {
        let lease = agent.lease(channel, claim.alive());
        agent.answered(channel, true);
        assert!(matches!(poll_once(&mut Box::pin(lease.ask())).await, Poll::Ready(true)));
        agent.answered(channel, true);
        lease
    }

    #[tokio::test]
    async fn a_replacement_grant_does_not_keep_an_older_bridge() {
        let agent = Agent::new(AgentSource::Env);
        let owners = Arc::<Owners>::default();
        let claim = agent.claim();
        let first = grant(&agent, 1, &claim).await;
        let (older, _registration) = agent.admit(&owners).ok().unwrap();
        let mut revoked = Box::pin(older.revoked());
        drop(first);
        let _second = grant(&agent, 2, &claim).await;
        assert!(poll_once(&mut revoked).await.is_ready());
        let (newer, _registration) = agent.admit(&owners).ok().unwrap();
        assert!(poll_once(&mut Box::pin(newer.revoked())).await.is_pending());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_ended_bridge_does_not_connect_to_the_agent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        for round in 0..ROUNDS {
            let (stream, _peer) = tokio::io::duplex(64);
            timeout(WAIT, connect_and_relay(stream, &AgentSource::Env, Some(path.clone()), std::future::ready(())))
                .await
                .expect("the ended bridge did not return");
            let mut control = tokio::net::UnixStream::connect(&path).await.unwrap();
            control.write_all(&[round]).await.unwrap();
            let (mut first, _) = timeout(WAIT, listener.accept()).await.expect("the control was not accepted").unwrap();
            let mut byte = [0; 1];
            let read = timeout(WAIT, first.read(&mut byte))
                .await
                .expect("nothing on the first accepted connection")
                .unwrap();
            assert_eq!((read, byte[0]), (1, round), "round {round}: the bridge connected to the agent");
        }
    }

    #[tokio::test]
    async fn spent_budget_cannot_be_paused() {
        let deadline = Deadline::new(Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(20));
        assert!(!deadline.pause());
        assert!(deadline.is_expired());
        assert!(timeout(Duration::from_millis(50), deadline.expired()).await.is_ok());
    }
}
