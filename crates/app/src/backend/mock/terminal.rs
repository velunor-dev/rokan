//! Scripted terminal links. Capture the transport line under the link registration lock
//! and emit `Bound` before the open hook so a racing profile edit cannot change that event.
//! `emit_session` indexes SSH opens from zero. A missing kept session reports exit before
//! the failed attachment when keeping is enabled.

use super::connections::{ed25519, endpoint_of, host_key_error, profile_error};
use super::*;
use rokan_core::ssh::{AuthError, ConnectError, HostKeyPrompt, Shell};
#[cfg(feature = "mock")]
use rokan_term::corpus::{MIXED_ANSI_SEED, mixed_ansi};
use rokan_term::session::{Outbound, TryRecv};
use tokio::sync::Notify;
use tokio::task::AbortHandle;

pub(super) type Redial = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub struct MockTerminalLink {
    closes: AtomicU32,
    reconnects: AtomicU32,
    close_delay: Duration,
    echo: Mutex<Option<AbortHandle>>,
    session: Option<Uuid>,
    terminal: Weak<Terminal>,
    relay: Mutex<Relay>,
    redial: Option<Redial>,
    shell: Option<Shell>,
}

#[derive(Default)]
struct Relay {
    sent: Vec<u8>,
    echo: VecDeque<Vec<u8>>,
    closed: bool,
}

impl MockTerminalLink {
    pub fn closes(&self) -> u32 {
        self.closes.load(Ordering::SeqCst)
    }

    pub fn reconnects(&self) -> u32 {
        self.reconnects.load(Ordering::SeqCst)
    }

    fn stop(&self) {
        if let Some(echo) = self.echo.lock().unwrap_or_else(PoisonError::into_inner).take() {
            echo.abort();
        }
    }

    fn relay(&self) -> MutexGuard<'_, Relay> {
        self.relay.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(&self, outbound: &OutboundRx) {
        let mut relay = self.relay();
        loop {
            match outbound.try_recv() {
                TryRecv::Msg(Outbound::Bytes(bytes) | Outbound::Text(bytes)) => {
                    relay.sent.extend_from_slice(&bytes);
                    relay.echo.push_back(bytes);
                }
                TryRecv::Msg(Outbound::Resize(_)) => {}
                TryRecv::Empty => return,
                TryRecv::Closed => {
                    relay.closed = true;
                    return;
                }
            }
        }
    }
}

struct LinkHandle(Arc<MockTerminalLink>);

impl TerminalLink for LinkHandle {
    fn reconnect_now(&self) {
        self.0.reconnects.fetch_add(1, Ordering::SeqCst);
        if let Some(redial) = &self.0.redial {
            redial();
        }
    }

    fn close(&self) {
        std::thread::sleep(self.0.close_delay);
        self.0.closes.fetch_add(1, Ordering::SeqCst);
        self.0.stop();
    }

    fn shell(&self) -> Option<Shell> {
        self.0.shell.clone()
    }
}

impl Drop for LinkHandle {
    fn drop(&mut self) {
        self.0.stop();
    }
}

impl MockBackend {
    pub fn set_terminal_script(&self, script: Vec<u8>) {
        self.lock().script = script;
    }

    pub fn emit_session(&self, open: u32, event: SessionEvent) {
        let events = usize::try_from(open)
            .ok()
            .and_then(|open| self.lock().sessions.get(open).map(|(_, events)| events.clone()));
        if let Some(events) = events {
            events(event);
        }
    }

    pub(super) fn emit_latest(&self, session: Uuid, event: SessionEvent) -> bool {
        let events = self
            .lock()
            .sessions
            .iter()
            .rev()
            .find(|(id, _)| *id == session)
            .map(|(_, events)| events.clone());
        events.map(|events| events(event)).is_some()
    }

    pub fn take_outbound(&self, session: Uuid, terminal: &Arc<Terminal>) -> Vec<u8> {
        let links: Vec<_> = self
            .lock()
            .links
            .iter()
            .filter(|link| link.session == Some(session) || std::ptr::eq(link.terminal.as_ptr(), Arc::as_ptr(terminal)))
            .cloned()
            .collect();
        links.iter().flat_map(|link| std::mem::take(&mut link.relay().sent)).collect()
    }

    #[cfg(feature = "mock")]
    pub(super) fn flood(&self, terminal: Arc<Terminal>, seconds: u32) {
        static CORPUS: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        let floods = self.floods.clone();
        let flooded = self.flooded.clone();
        floods.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            let deadline = (seconds > 0).then(|| std::time::Instant::now() + Duration::from_secs(seconds.into()));
            let corpus = CORPUS.get_or_init(|| mixed_ansi(MIXED_ANSI_SEED, 10 << 20));
            for chunk in corpus.chunks(64 << 10).cycle() {
                if terminal.is_closed() || deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline) {
                    break;
                }
                terminal.feed(chunk);
                flooded.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            }
            floods.fetch_sub(1, Ordering::SeqCst);
        });
    }

    pub fn set_open_hook(&self, hook: Box<dyn Fn(Uuid) + Send + Sync>) {
        self.lock().open_hook = Some(Arc::from(hook));
    }

    pub fn prompt_on_open(&self, step: PromptStep) {
        self.lock().prompt = Some(step);
    }

    pub fn prompt_next(&self, step: PromptStep) {
        self.lock().once = Some(step);
    }

    pub fn set_close_delay(&self, delay: Duration) {
        self.lock().close_delay = delay;
    }

    pub fn links(&self) -> Vec<Arc<MockTerminalLink>> {
        self.lock().links.clone()
    }

    pub fn set_kept(&self, connection: Uuid, kept: Vec<Kept>) {
        self.lock().kept.insert(connection, kept);
    }

    pub fn kept_sessions(&self, connection: Uuid) -> Vec<Kept> {
        self.lock().kept.get(&connection).cloned().unwrap_or_default()
    }

    pub fn set_keeping(&self, connection: Uuid, keeping: Keeping) {
        self.lock().keeping.insert(connection, keeping);
    }

    pub fn set_keep(&self, connection: Uuid, on: bool) {
        if let Some(profile) = self.lock().connections.iter_mut().find(|profile| profile.id == connection) {
            profile.options.keep = on;
        }
    }

    pub fn kept_opens(&self) -> Vec<(Uuid, Open)> {
        self.lock().kept_opens.clone()
    }

    pub(super) fn attach(
        &self,
        ssh: Option<(Uuid, Uuid)>,
        terminal: Arc<Terminal>,
        outbound: OutboundRx,
        redial: Option<Redial>,
        startup_once: Option<String>,
    ) -> (Box<dyn TerminalLink>, Option<Line>) {
        let (script, close_delay, shell, sent) = {
            let state = self.lock();
            let revision = |connection| state.remotes.get(&connection).map_or(0, |remote| remote.lock().revision);
            let route = ssh.map(|(_, connection)| Route(vec![(connection, revision(connection))]));
            let profile = ssh.and_then(|(_, connection)| state.connections.iter().find(|profile| profile.id == connection));
            let shell = profile.zip(route).map(|(profile, route)| Shell {
                user: profile.user.clone(),
                endpoint: Endpoint {
                    host: profile.host.clone(),
                    port: profile.port,
                },
                encoding: profile.options.encoding.clone(),
                route,
            });
            let mut sent = Vec::new();
            if let (Some(profile), Some(command)) = (profile, startup_once) {
                for line in [&profile.options.startup, &command] {
                    if !line.is_empty() {
                        sent.extend_from_slice(line.as_bytes());
                        sent.push(b'\r');
                    }
                }
            }
            (state.script.clone(), state.close_delay, shell, sent)
        };
        if !script.is_empty() {
            terminal.feed(&script);
        }
        let link = Arc::new(MockTerminalLink {
            close_delay,
            session: ssh.map(|(session, _)| session),
            terminal: Arc::downgrade(&terminal),
            redial,
            shell,
            relay: Mutex::new(Relay { sent, ..Default::default() }),
            ..MockTerminalLink::default()
        });
        let outbound = Arc::new(outbound);
        let wake = Arc::new(Notify::new());
        let (receiver, relay, waker) = (Arc::downgrade(&outbound), Arc::downgrade(&link), wake.clone());
        outbound.set_waker(Box::new(move || {
            if let (Some(outbound), Some(relay)) = (receiver.upgrade(), relay.upgrade()) {
                relay.take(&outbound);
            }
            waker.notify_one();
        }));
        link.take(&outbound);
        let relay = link.clone();
        let echo = tokio::spawn(async move {
            let _outbound = outbound;
            loop {
                let next = {
                    let mut relay = relay.relay();
                    match relay.echo.pop_front() {
                        None if relay.closed => break,
                        next => next,
                    }
                };
                match next {
                    Some(bytes) => terminal.feed(&bytes),
                    None => wake.notified().await,
                }
            }
        });
        *link.echo.lock().unwrap_or_else(PoisonError::into_inner) = Some(echo.abort_handle());
        let mut state = self.lock();
        state.links.push(link.clone());
        let line = ssh.map(|(_, connection)| state.line(connection));
        (Box::new(LinkHandle(link)), line)
    }

    pub(super) async fn ask(&self, connection: Uuid) -> BResult<()> {
        let (step, hop) = {
            let mut state = self.lock();
            let step = state.once.take().or_else(|| state.prompt.clone());
            let profile = state.connections.iter().find(|profile| profile.id == connection);
            (step, profile.map(|profile| (endpoint_of(profile), profile.revision)))
        };
        self.prompt(connection, step, hop).await
    }

    pub(super) async fn prompt(&self, connection: Uuid, step: Option<PromptStep>, hop: Option<(Endpoint, u64)>) -> BResult<()> {
        let Some(step) = step else { return Ok(()) };
        let prompts = self.lock().prompts.clone().ok_or(BackendError::Unavailable)?;
        let answered = match &step {
            PromptStep::Password => prompts.password(connection, "root").await.is_some(),
            PromptStep::Keyboard(request) => prompts.keyboard_interactive(connection, request).await.is_some(),
            PromptStep::HostKey => {
                let (endpoint, revision) = hop.ok_or(profile_error(ConnectionError::NotFound))?;
                let key = ed25519(PRESENTED);
                let prompt = HostKeyPrompt {
                    connection,
                    endpoint: endpoint.clone(),
                    algorithm: key.algorithm().as_str().to_owned(),
                    fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
                };
                if !prompts.confirm_new_host_key(&prompt).await {
                    return Err(BackendError::Manager(host_key_error(connection, endpoint, revision, TrustState::Unknown)));
                }
                true
            }
            PromptStep::Banner(text) => {
                let hop = {
                    let state = self.lock();
                    let profile = state.connections.iter().find(|profile| profile.id == connection);
                    profile.map_or(connection, |profile| state.hops(profile)[0].id)
                };
                prompts.banner(connection, hop, text);
                true
            }
        };
        if answered {
            Ok(())
        } else {
            Err(BackendError::Manager(ManagerError::Connect(ConnectError::Auth {
                hop: 0,
                error: AuthError::Cancelled,
            })))
        }
    }

    pub(super) fn redial(&self, connection: Uuid, session: Uuid) {
        let failure = {
            let mut state = self.lock();
            state.armed.take().map(|(kind, source)| state.host_key_failure(connection, kind, source))
        };
        if let Some(failure) = failure {
            self.emit_latest(session, SessionEvent::ReconnectFailed(failure));
        }
    }
}
