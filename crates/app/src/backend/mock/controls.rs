//! Mock app controls. Release every `mock_hold` on all test paths because the gate has no
//! deadline. The next session snapshot replaces the entire monitor seed. Call `mock_tick` before the
//! app starts (a fixture's prepare): the monitor reads it when its tick loop starts.
//!
//! shortcut: `mock_hold` leaks its call name (a few bytes per hold) to key the gate table, fine for
//! tests; key gates by `String` if holds ever run in a loop.

use super::*;
use crate::desktops::DesktopAccess;

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl App {
    pub fn mock_feed(&self, session: String, bytes: Vec<u8>) -> bool {
        let Some(terminal) = self.sessions().terminal(&session) else { return false };
        terminal.feed(&bytes);
        terminal.flush_pending();
        true
    }

    pub fn mock_flood(&self, session: String, seconds: u32) -> bool {
        let (Some(mock), Some(terminal)) = (self.mock.get(), self.sessions().terminal(&session)) else {
            return false;
        };
        mock.flood(terminal, seconds);
        true
    }

    pub fn mock_floods(&self) -> u32 {
        self.mock.get().map_or(0, |mock| mock.floods.load(Ordering::SeqCst))
    }

    pub fn mock_flooded(&self) -> u64 {
        self.mock.get().map_or(0, |mock| mock.flooded.load(Ordering::Relaxed))
    }

    pub fn mock_outbound(&self, session: String) -> Vec<u8> {
        let (Some(mock), Some(terminal), Ok(id)) = (self.mock.get(), self.sessions().terminal(&session), Uuid::parse_str(&session)) else {
            return Vec::new();
        };
        mock.take_outbound(id, &terminal)
    }

    pub fn mock_disconnect(&self, session: String) -> bool {
        self.mock_session_event(&session, SessionEvent::Disconnected(rokan_core::ssh::Disconnect::Io("reset".into())))
    }

    pub fn mock_reconnected(&self, session: String) -> bool {
        if let Some(terminal) = self.sessions().terminal(&session) {
            terminal.reset_parser();
        }
        self.mock_session_event(&session, SessionEvent::Reconnected)
    }

    pub fn mock_exit(&self, session: String) -> bool {
        self.mock_session_event(&session, SessionEvent::Exited(Some(0)))
    }

    pub fn mock_prompt_next(&self, prompt: MockPrompt) {
        let Some(mock) = self.mock.get() else { return };
        let field = |text: &str, echo| rokan_core::ssh::KbdPrompt { text: text.into(), echo };
        mock.prompt_next(match prompt {
            MockPrompt::Password => PromptStep::Password,
            MockPrompt::Keyboard => PromptStep::Keyboard(KbdRequest {
                name: String::new(),
                instructions: String::new(),
                prompts: vec![field("Verification code", true), field("Token", false)],
            }),
            MockPrompt::HostKey => PromptStep::HostKey,
            MockPrompt::Banner { text } => PromptStep::Banner(text),
        });
    }

    pub fn mock_host_key_issue(&self, kind: HostKeyKind, source: MockKnownSource, session: Option<String>) -> bool {
        let Some(mock) = self.mock.get() else { return false };
        let Some(session) = session else {
            let armed = kind != HostKeyKind::Unknown;
            if armed {
                mock.lock().armed = Some((kind, source));
            }
            return armed;
        };
        let view = self.sessions().state().sessions.into_iter().find(|view| view.id == session);
        let connection = view.and_then(|view| match view.target {
            crate::sessions::SessionTarget::Ssh { connection, .. } => Uuid::parse_str(&connection).ok(),
            crate::sessions::SessionTarget::Local => None,
        });
        let Some(connection) = connection else { return false };
        let failure = mock.lock().host_key_failure(connection, kind, source);
        self.mock_disconnect(session.clone()) && self.mock_session_event(&session, SessionEvent::ReconnectFailed(failure))
    }

    pub fn mock_touch_hosts(&self, count: u32) -> u64 {
        if let Some(mock) = self.mock.get() {
            let at = jiff::Timestamp::now().as_second();
            for profile in mock.lock().connections.iter_mut().take(count as usize) {
                profile.last_used_at = Some(at);
            }
        }
        let (hosts, runtime) = (self.hosts(), self.core.runtime.clone());
        std::thread::scope(|scope| {
            scope.spawn(|| runtime.block_on(hosts.refresh()));
        });
        self.hosts().state().revision
    }

    pub fn mock_move_host(&self, id: String, host: String) -> bool {
        let (Some(mock), Ok(id)) = (self.mock.get(), Uuid::parse_str(&id)) else {
            return false;
        };
        let mut state = mock.lock();
        let Ok(index) = state.connection_index(id) else { return false };
        connections::edited(&mut state.connections[index], |profile| {
            profile.host = host;
            profile.revision += 1;
        });
        true
    }

    pub fn mock_tick(&self, millis: u32) {
        if self.mock.get().is_some() {
            self.monitor().set_tick(Duration::from_millis(millis.into()));
        }
    }

    pub fn mock_monitor_hosts(&self, count: u32) -> u32 {
        if self.mock.get().is_none() {
            return 0;
        }
        let connections = self
            .hosts()
            .rows(0, count)
            .rows
            .iter()
            .filter_map(|row| Uuid::parse_str(&row.id).ok())
            .collect();
        self.monitor().seed(connections)
    }

    pub async fn mock_overview(&self) -> bool {
        let Some(mock) = self.mock.get().cloned() else { return false };
        let models = (self.sessions(), self.forwards(), self.files(), self.transfers(), self.monitor());
        self.core.runtime.spawn(overview(mock, models)).await.unwrap_or(false)
    }

    pub fn mock_forward_step(&self, forward: String, step: MockForwardStep) -> bool {
        match step {
            MockForwardStep::Lost => self.mock_forward_event(forward, SessionEvent::Disconnected(rokan_core::ssh::Disconnect::Io("reset".into()))),
            MockForwardStep::Reconnected => self.mock_forward_event(forward, SessionEvent::Reconnected),
            MockForwardStep::GaveUp => self.mock_forward_event(
                forward,
                SessionEvent::ReconnectFailed(ManagerError::Connect(rokan_core::ssh::ConnectError::Timeout { hop: 0 })),
            ),
            MockForwardStep::Traffic { open, total, sent, received } => self.mock_forward_stats(forward, ForwardStats { open, total, sent, received }),
        }
    }

    pub fn mock_put(&self, connection: String, path: String, entry: MockEntry) -> bool {
        let (Some(mock), Ok(connection)) = (self.mock.get(), Uuid::parse_str(&connection)) else {
            return false;
        };
        let remote = mock.remote(connection);
        match entry {
            MockEntry::Folder => remote.put_dir(&path),
            MockEntry::File { size, modified, mode } => remote.put_file(&path, size, modified, mode),
            MockEntry::Link { to } => remote.put_link(&path, &to),
            MockEntry::Other => remote.put_other(&path),
            MockEntry::Unusable => {
                let path = clean("/", &path);
                let (dir, name) = split(&path);
                if remote.lock().node(dir).is_none() {
                    remote.put_dir(dir);
                }
                let entry = Entry {
                    name: name.to_owned(),
                    addressable: false,
                    meta: bare(Kind::File),
                    owner: None,
                };
                remote.put_raw(dir, entry);
            }
        }
        true
    }

    pub fn mock_alternative(&self, alternative: MockAlternative) {
        if let Some(mock) = self.mock.get() {
            mock.set_alternative(alternative);
        }
    }

    pub fn mock_routes(&self, scene: MockRouteScene) {
        if let Some(mock) = self.mock.get() {
            mock.set_route_scene(scene);
        }
    }

    pub async fn mock_latency(&self, scene: MockLatencyScene) -> bool {
        let Some(mock) = self.mock.get() else { return false };
        mock.set_latency_scene(scene);
        self.hosts().reload().await.is_ok() && self.forwards().reload().await.is_ok()
    }

    pub async fn mock_costs(&self, scene: MockCostScene) -> bool {
        let Some(mock) = self.mock.get() else { return false };
        costs::show(self, mock, scene).await
    }

    pub async fn mock_tunnels(&self, scene: MockTunnelScene) -> bool {
        let Some(mock) = self.mock.get() else { return false };
        mock.set_tunnel_scene(scene);
        self.hosts().reload().await.is_ok() && self.forwards().reload().await.is_ok()
    }

    /// The Windows hosts of the scene that are to be connected.
    pub async fn mock_desktops(&self, scene: MockDesktopScene) -> Option<Vec<String>> {
        let hosts = self.mock.get()?.set_desktop_scene(scene).await?;
        self.core.load_host_info().await;
        self.hosts().reload().await.ok()?;
        self.forwards().reload().await.ok()?;
        Some(hosts.iter().map(Uuid::to_string).collect())
    }

    pub fn mock_desktop_access(&self, host: String, access: DesktopAccess) -> bool {
        let found = self.mock_connection(&host);
        found.is_some_and(|(mock, host)| {
            mock.set_desktop_access(host, access);
            true
        })
    }

    /// Adds a key that may view desktops and puts the calls of the board in place of the others. It needs the hosts of
    /// `MockDesktopScene::Mixed`. Returns the key.
    pub fn mock_desktop_calls(&self) -> Option<String> {
        Some(self.mock.get()?.set_desktop_calls()?.to_string())
    }

    pub fn mock_latency_edit(&self, connection: String, id: u32) -> bool {
        self.mock_connection(&connection).is_some_and(|(mock, host)| {
            mock.edit_latency(host, |agent| {
                agent.revision += 1;
                let row = agent.targets.iter_mut().find(|target| target.row.target.id == id);
                row.map(|target| target.row.target.alert_loss = Some(50)).is_some()
            })
        })
    }

    pub fn mock_revoke_unanswered(&self, on: bool) {
        if let Some(mock) = self.mock.get() {
            match on {
                true => mock.set_revoke_result(RevokeStatus::Sent),
                false => mock.clear_revoke_result(),
            }
        }
    }

    pub fn mock_paused_keys(&self) {
        if let Some(mock) = self.mock.get() {
            for key in mock.lock().ai.keys.iter_mut().take(2) {
                key.paused = true;
            }
        }
    }

    pub fn mock_fail_next(&self, call: String) {
        if let Some(mock) = self.mock.get() {
            mock.fail_next(&call, BackendError::Unavailable);
        }
    }

    pub fn mock_components_missing(&self, missing: bool) {
        if let Some(mock) = self.mock.get() {
            mock.set_components_missing(missing);
        }
    }

    pub fn mock_reject_test(&self) {
        if let Some(mock) = self.mock.get() {
            let cycle = rokan_core::connections::ConnectionError::JumpCycle;
            mock.fail_next(method::TEST_CONNECTION, BackendError::Connection(cycle));
        }
    }

    pub fn mock_trial_next(&self, trial: MockTrial) {
        if let Some(mock) = self.mock.get() {
            mock.lock().next_trial = Some(trial);
        }
    }

    pub fn mock_calls(&self, call: String) -> u32 {
        self.mock.get().map_or(0, |mock| mock.count(&call))
    }

    pub fn mock_password_only(&self) {
        if let Some(mock) = self.mock.get() {
            mock.set_password_only();
        }
    }

    pub fn mock_local(&self, path: String, size: u64) -> bool {
        let Some(mock) = self.mock.get() else { return false };
        let entry = LocalEntry {
            kind: Kind::File,
            link: false,
            size,
            modified: None,
            nanos: 0,
        };
        mock.set_local(path.into(), entry);
        true
    }

    pub fn mock_transfers(&self) -> u32 {
        self.mock.get().map_or(0, |mock| mock.transfer_links().len() as u32)
    }

    pub fn mock_transfer_step(&self, index: u32, step: MockTransferStep) -> bool {
        let Some(transfer) = self.mock.get().and_then(|mock| mock.transfer_links().into_iter().nth(index as usize)) else {
            return false;
        };
        let event = match step {
            MockTransferStep::Started { total, offset } => {
                transfer.set_progress(offset, total);
                TransferEvent::Started {
                    total,
                    offset,
                    discarded: None,
                }
            }
            MockTransferStep::Progress { moved, total } => {
                transfer.set_progress(moved, total);
                return true;
            }
            MockTransferStep::Verifying => TransferEvent::Verifying,
            MockTransferStep::Lost => TransferEvent::Session(SessionEvent::Disconnected(rokan_core::ssh::Disconnect::Io("reset".into()))),
            MockTransferStep::Reconnected => TransferEvent::Session(SessionEvent::Reconnected),
            MockTransferStep::Done => TransferEvent::Finished(Ok(())),
            MockTransferStep::Failed => TransferEvent::Finished(Err(FileError::Remote(SftpError::PermissionDenied))),
            MockTransferStep::Exists => TransferEvent::Finished(Err(FileError::Exists)),
        };
        transfer.emit(event);
        true
    }

    pub fn mock_containers(&self, connection: String, status: crate::containers::ContainerStatus) -> bool {
        use crate::containers::ContainerStatus;
        use fixture::ProbeResult;
        let Some((mock, id)) = self.mock_connection(&connection) else { return false };
        let mut data = MockDocker::new();
        match status {
            ContainerStatus::Ready => {}
            ContainerStatus::Connecting | ContainerStatus::Loading => data.hold = Some(status),
            ContainerStatus::ConnectionFailed => data.probe = None,
            ContainerStatus::Empty => {
                data.snapshot.containers.clear();
                data.snapshot.projects.clear();
            }
            ContainerStatus::NotInstalled => data.probe = Some(ProbeResult::NotInstalled),
            ContainerStatus::DaemonDown => data.probe = Some(ProbeResult::DaemonDown),
            ContainerStatus::PermissionDenied => data.probe = Some(ProbeResult::PermissionDenied),
            ContainerStatus::Idle => return false,
        }
        *mock.docker_fixture(id).lock().unwrap() = data;
        true
    }

    pub fn mock_plugins(&self, connection: String, scene: PluginScene) -> bool {
        self.mock_connection(&connection).is_some_and(|(mock, id)| {
            let set = mock.set_plugin_scene(id, scene);
            if let Some((run, plugin)) = mock.plugin_run(id).filter(|_| scene == PluginScene::Done) {
                self.manage().sample_own_run(id, run, &plugin);
            }
            set
        })
    }

    /// The hosts and the catalog of the boards of the plugins page. `mock_overview` connects the hosts.
    pub async fn mock_plugins_page(&self, scene: MockPluginsScene) -> bool {
        let Some(mock) = self.mock.get() else { return false };
        mock.set_plugins_page(scene);
        let failed = scene == MockPluginsScene::Failures;
        self.library.sample(vec![super::next_redis()], crate::update::now(), failed);
        self.core.load_host_info().await;
        let offered = self.library.offered();
        let Some(theme) = offered.into_iter().find(|b| b.package.manifest.id == "catppuccin") else {
            return false;
        };
        self.library.install(theme).await.is_ok() && self.hosts().reload().await.is_ok() && self.forwards().reload().await.is_ok()
    }

    /// Starts an installation on the hosts without the dialog and its countdown.
    pub fn mock_plugins_install(&self, id: String, hosts: Vec<String>) {
        let hosts: Vec<_> = hosts.iter().filter_map(|host| Uuid::parse_str(host).ok()).collect();
        self.plugins().sample_install(&id, &hosts);
    }

    pub fn mock_plugin_release(&self, connection: String) -> bool {
        self.mock_connection(&connection).is_some_and(|(mock, id)| mock.release_plugin_run(id))
    }

    pub fn mock_monitor(&self, connection: String, mode: MockMonitorMode) -> bool {
        let (Some(mock), Ok(connection)) = (self.mock.get(), Uuid::parse_str(&connection)) else {
            return false;
        };
        let script = match mode {
            MockMonitorMode::Demo => MockMonitor::Demo,
            MockMonitorMode::Slow => MockMonitor::SlowDemo,
            MockMonitorMode::Paused => MockMonitor::Paused,
            MockMonitorMode::Unsupported => MockMonitor::Unsupported,
        };
        mock.set_monitor(connection, script);
        true
    }

    pub fn mock_agent(&self, connection: String, mode: MockAgentMode) -> bool {
        let (Some(mock), Ok(connection)) = (self.mock.get(), Uuid::parse_str(&connection)) else {
            return false;
        };
        use MockAgentMode as M;
        let installed = match mode {
            M::Running => Installed::Running,
            M::Stale => Installed::Outdated,
            M::Stopped => Installed::Stopped,
            M::Denied => Installed::Denied,
            M::AppOutdated => Installed::AppOutdated,
            M::Installing => Installed::Installing,
            M::Upgrading => Installed::Upgrading,
            M::Removing => Installed::Removing,
            M::Unavailable | M::Absent | M::Unsupported | M::AbsentFails | M::Password => Installed::Absent,
        };
        let mut info = AgentInfo::linux(installed);
        info.init = mode != M::Unsupported;
        if mode == M::Password {
            info.root = rokan_core::ssh::RootAccess::Password;
        }
        mock.set_agent(
            connection,
            MockAgent {
                probe: Ok((mode != M::Unavailable).then_some(info)),
                install: if mode == M::AbsentFails {
                    Err(AgentFault::Failed(AgentFailure::Start))
                } else {
                    Ok(())
                },
                upgrade: Ok(()),
                root_check: Ok(()),
                uninstall: Ok(()),
                past: (mode == M::Running).then(demo_past),
            },
        );
        true
    }

    pub fn mock_processes(&self, connection: String, mode: MockProcessesMode) -> bool {
        let Some((mock, connection)) = self.mock_connection(&connection) else {
            return false;
        };
        let script = match mode {
            MockProcessesMode::Demo => Vec::new(),
            MockProcessesMode::Paused => vec![MockListing::Paused],
            MockProcessesMode::Unsupported => vec![MockListing::Unsupported],
            MockProcessesMode::TooMany => vec![MockListing::TooMany],
            MockProcessesMode::Failed => vec![MockListing::Failed],
        };
        mock.set_processes(connection, script);
        true
    }

    pub fn mock_signal_answer(&self, connection: String, answer: MockSignalAnswer) -> bool {
        let Some((mock, connection)) = self.mock_connection(&connection) else {
            return false;
        };
        let answer = match answer {
            MockSignalAnswer::Sent => MockSignalled::Answer(Signalled::Sent),
            MockSignalAnswer::Gone => MockSignalled::Answer(Signalled::Gone),
            MockSignalAnswer::Denied => MockSignalled::Answer(Signalled::Denied),
            MockSignalAnswer::Changed => MockSignalled::Answer(Signalled::Changed),
            MockSignalAnswer::Foreign => MockSignalled::Answer(Signalled::Foreign),
            MockSignalAnswer::Unknown => MockSignalled::Answer(Signalled::Unknown),
            MockSignalAnswer::Paused => MockSignalled::Paused,
            MockSignalAnswer::Failed => MockSignalled::Failed,
        };
        mock.set_signalled(connection, answer);
        true
    }

    pub fn mock_keeping(&self, connection: String, mode: MockKeeping) -> bool {
        let Some((mock, connection)) = self.mock_connection(&connection) else {
            return false;
        };
        let keeping = match mode {
            MockKeeping::On => Keeping::On,
            MockKeeping::NoAgent => Keeping::NoAgent,
            MockKeeping::Version => Keeping::Version,
            MockKeeping::Failed => Keeping::Failed,
            MockKeeping::Encoding => Keeping::Encoding,
        };
        mock.set_keeping(connection, keeping);
        true
    }

    pub fn mock_kept(&self, connection: String, count: u32) -> bool {
        let Some((mock, connection)) = self.mock_connection(&connection) else {
            return false;
        };
        let kept = (0..count).map(|i| Kept {
            session: Uuid::from_u128(KEPT.as_u128() ^ connection.as_u128() ^ u128::from(i) << 32),
            created: NOW as u64 + u64::from(i),
            attached: 0,
        });
        mock.set_kept(connection, kept.collect());
        true
    }

    pub fn mock_keep(&self, connection: String, on: bool) -> bool {
        let Some((mock, connection)) = self.mock_connection(&connection) else {
            return false;
        };
        mock.set_keep(connection, on);
        true
    }

    pub fn mock_settings(&self, json: String) -> bool {
        let Some(mock) = self.mock.get() else { return false };
        mock.set_settings(Some(json.into_bytes()));
        true
    }

    pub fn mock_hold(&self, call: String) -> bool {
        let Some(mock) = self.mock.get() else { return false };
        let op: &'static str = Box::leak(call.into_boxed_str());
        let next = mock.lock().counts.get(op).copied().unwrap_or(0) + 1;
        let gate = mock.gate(op, next);
        mock.lock().held.insert(op.to_owned(), gate);
        true
    }

    pub fn mock_release(&self, call: String) -> bool {
        let Some(gate) = self.mock.get().and_then(|mock| mock.lock().held.remove(&call)) else {
            return false;
        };
        gate.release();
        true
    }

    pub fn mock_kept_opens(&self) -> Vec<MockKeptOpen> {
        let opens = self.mock.get().map(|mock| mock.kept_opens()).unwrap_or_default();
        opens
            .into_iter()
            .map(|(name, open)| MockKeptOpen {
                name: name.to_string(),
                attach: open == Open::Attach,
            })
            .collect()
    }
}

impl App {
    pub fn mock_call_log(&self) -> Vec<String> {
        self.mock.get().map(|mock| mock.calls()).unwrap_or_default()
    }

    fn mock_connection(&self, connection: &str) -> Option<(&Arc<MockBackend>, Uuid)> {
        let (mock, connection) = (self.mock.get()?, Uuid::parse_str(connection).ok()?);
        let known = mock.lock().connections.iter().any(|profile| profile.id == connection);
        known.then_some((mock, connection))
    }

    fn mock_session_event(&self, session: &str, event: SessionEvent) -> bool {
        let (Some(mock), Ok(session)) = (self.mock.get(), Uuid::parse_str(session)) else {
            return false;
        };
        mock.emit_latest(session, event)
    }

    pub fn mock_forward_event(&self, forward: String, event: SessionEvent) -> bool {
        self.mock_forward_link(&forward).map(|link| link.emit(event)).is_some()
    }

    pub fn mock_forward_stats(&self, forward: String, stats: ForwardStats) -> bool {
        self.mock_forward_link(&forward).map(|link| link.set_traffic(stats)).is_some()
    }

    fn mock_forward_link(&self, forward: &str) -> Option<Arc<MockForwardLink>> {
        let (mock, id) = (self.mock.get()?, Uuid::parse_str(forward).ok()?);
        mock.forward_links().into_iter().rev().find(|link| link.forward.id == id)
    }
}
