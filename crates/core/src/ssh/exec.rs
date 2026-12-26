//! Run remote commands and capture or stream their output.
//!
//! Batch commands go verbatim to the login shell. COMMAND evaluates stdin, including
//! the tail, as script once all of it arrived (see sh_input): quote data for the remote shell. FOLLOW takes one line and
//! reserves EOF for cancellation. Other commands receive separate input through
//! printf with octal escapes.
//! Mark started before the first possible script write: loss of confirmation leaves
//! execution uncertain. Closing SSH cannot guarantee a detached process terminates.
//!
//! After exec confirmation, finish checks the lock before scheduling optional stdin.
//! Callers needing to suppress exec itself must check before opening. Scripts for /bin/sh never reach a Windows server;
//! exec_native carries a second script for it and is the same as exec elsewhere. Limit stdout
//! at the sink before queuing. Drain truncated captures through close for exit status.
//! Batch streams share one byte budget. Filter captured bytes before truncating,
//! flushing at twice the limit to bound buffering even if the filter shrinks output.
//! Apply backpressure on the delivery thread and poll active stream routes, except for background
//! commands: those outlive an edit of their host, and whoever started them ends them (see control.rs).
//! shortcut: SSH writes copy sudo and login passwords into transport buffers that cannot be wiped,
//! use end-to-end zeroizing buffers if protection against residual process memory is required.

use std::fmt::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use rokan_collect::quote;
use rokan_collect::{COMMAND, FOLLOW, sh_input};
use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner, CloseReason, SessionChannel};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::time::timeout;

use super::control::Control;
use super::manager::{AbortOnDrop, Attached, changed};
use super::windows::{login_shell, powershell, ps_input, refuse_sh};
use super::{CommandLimit, ConnectionManager, ManagerError, Mode, Route};

pub(super) const OUTPUT_LIMIT: usize = 1024 * 1024;

pub fn log_text(bytes: &[u8], truncated: bool) -> String {
    if truncated
        && let Err(error) = std::str::from_utf8(bytes)
        && error.error_len().is_none()
    {
        return String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned();
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[derive(Clone, Default)]
pub struct CommandCapture(Arc<Mutex<Capture>>);

#[derive(Default)]
struct Capture {
    bytes: Zeroizing<Vec<u8>>,
    truncated: bool,
}

type Filter<'a> = dyn Fn(&mut Vec<u8>) + Sync + 'a;

impl Capture {
    fn append(&mut self, bytes: &[u8], limit: usize, filter: Option<&Filter<'_>>) {
        if self.truncated {
            return;
        }
        if let Some(filter) = filter {
            self.bytes.extend_from_slice(bytes);
            if self.bytes.len() >= limit.saturating_mul(2) {
                self.filter(limit, filter);
            }
        } else {
            let count = bytes.len().min(limit - self.bytes.len());
            self.bytes.extend_from_slice(&bytes[..count]);
            self.truncated = count != bytes.len();
        }
    }

    fn filter(&mut self, limit: usize, filter: &Filter<'_>) {
        if self.truncated {
            return;
        }
        filter(&mut self.bytes);
        if self.bytes.len() > limit {
            self.truncated = true;
            self.bytes.truncate(limit);
        }
    }
}

impl CommandCapture {
    pub fn append(&self, bytes: &[u8]) {
        self.0.lock().unwrap().append(bytes, OUTPUT_LIMIT, None);
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap().bytes).into_owned()
    }

    pub fn preview(&self) -> String {
        let capture = self.0.lock().unwrap();
        let prefix = &capture.bytes[..capture.bytes.len().min(512)];
        String::from_utf8_lossy(prefix).lines().next().unwrap_or_default().to_owned()
    }

    pub fn truncated(&self) -> bool {
        self.0.lock().unwrap().truncated
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CommandEnd {
    Exited(Option<u32>),
    TimedOut,
    Stopped,
}

pub struct ExecSpec {
    pub connection: Uuid,
    pub route: Route,
    pub mode: Mode,
    pub script: String,
    pub stdin_tail: Option<Vec<u8>>,
    pub timeout: Option<Duration>,
    pub stdout_limit: usize,
    pub stderr_limit: usize,
    pub follow: bool,
    pub stopped: watch::Receiver<bool>,
}

impl Zeroize for ExecSpec {
    fn zeroize(&mut self) {
        self.script.zeroize();
        self.stdin_tail.zeroize();
    }
}

#[derive(Debug)]
pub struct ExecOutcome {
    pub end: CommandEnd,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

enum Request<'a> {
    Batch,
    Script {
        expected: Option<u64>,
        started: &'a mut bool,
        windows: Option<&'a str>,
        background: bool,
    },
}

impl ExecSpec {
    pub(super) fn stream(connection: Uuid, route: Route, mode: Mode, command: &str, script: String) -> Self {
        Self {
            connection,
            route,
            mode,
            script,
            stdin_tail: None,
            timeout: None,
            stdout_limit: OUTPUT_LIMIT,
            stderr_limit: OUTPUT_LIMIT,
            follow: command == FOLLOW,
            stopped: watch::channel(false).1,
        }
    }

    async fn exec(
        &self,
        manager: &ConnectionManager,
        request: Request<'_>,
        sink: Box<dyn FnMut(ChannelEvent) + Send>,
    ) -> Result<Attached<(SessionChannel, Option<Arc<Control>>)>, ManagerError> {
        let owner = ChannelOwner::Command(self.connection);
        let (command, expected, script, native, background) = match &request {
            Request::Batch => (self.script.clone(), None, false, false, false),
            Request::Script {
                expected, windows, background, ..
            } => (
                if self.follow { FOLLOW } else { COMMAND }.to_owned(),
                *expected,
                true,
                windows.is_some(),
                *background,
            ),
        };
        let attached = manager
            .attach(self.connection, Some(&self.route.0), self.mode, move |entry| async move {
                if expected.is_some_and(|id| id != entry.id) {
                    return Err(ChannelError::TransportLost);
                }
                if script && !native {
                    refuse_sh(&entry)?;
                }
                let control = if background { Some(Control::of(&entry).await?) } else { None };
                let command = match native && entry.transport.windows() {
                    true => powershell(login_shell(&entry).await?),
                    false => command,
                };
                Ok((entry.transport.open_session(owner, None, Some(command), sink).await?, control))
            })
            .await?;
        if !manager.current(self.connection, &attached.key, &attached.entry).await {
            return Err(changed());
        }
        manager.ensure_unlocked()?;
        let (channel, _) = &attached.held;
        let Request::Script { started, windows, .. } = request else {
            channel.eof().await;
            return Ok(attached);
        };
        *started = true;
        let input = match windows {
            Some(script) if attached.entry.transport.windows() => ps_input(script),
            _ if self.follow => Zeroizing::new(format!("{}\n", self.script.trim_end_matches('\n')).into_bytes()),
            _ => sh_input(&[self.script.as_bytes(), self.stdin_tail.as_deref().unwrap_or_default()]),
        };
        match channel.write(&input).await {
            Ok(()) | Err(ChannelError::Closed) => {}
            Err(error) => return Err(ManagerError::Channel(error)),
        }
        if !self.follow {
            channel.eof().await;
        }
        Ok(attached)
    }

    async fn run(&self, work: impl Future<Output = Result<CommandEnd, ManagerError>>) -> Result<CommandEnd, ManagerError> {
        let mut stopped = self.stopped.clone();
        tokio::select! {
            biased;
            _ = stopped.wait_for(|stop| *stop) => Ok(CommandEnd::Stopped),
            _ = async {
                match self.timeout {
                    Some(limit) => tokio::time::sleep(limit).await,
                    None => std::future::pending().await,
                }
            } => Ok(CommandEnd::TimedOut),
            end = work => end,
        }
    }
}

impl ConnectionManager {
    pub async fn exec(self: &Arc<Self>, spec: ExecSpec) -> Result<ExecOutcome, ManagerError> {
        self.exec_filtered(spec, None, &mut false, None).await
    }

    pub async fn exec_native(
        self: &Arc<Self>,
        spec: ExecSpec,
        windows: Zeroizing<String>,
        started: &mut bool,
        filter: Option<&Filter<'_>>,
    ) -> Result<ExecOutcome, ManagerError> {
        self.exec_filtered(spec, Some(&windows), started, filter).await
    }

    /// Like `exec_native`, for a command that is read while it runs, with what can end it.
    pub async fn background(
        self: &Arc<Self>,
        spec: ExecSpec,
        windows: Zeroizing<String>,
        started: &mut bool,
    ) -> Result<(StreamHandle, Arc<Control>), ManagerError> {
        let request = Request::Script {
            expected: None,
            started,
            windows: Some(&windows),
            background: true,
        };
        let (stream, control) = self.open_exec_stream(&Zeroizing::new(spec), request).await?;
        Ok((stream, control.expect("a background command has a control")))
    }

    async fn exec_filtered(
        self: &Arc<Self>,
        spec: ExecSpec,
        windows: Option<&str>,
        started: &mut bool,
        filter: Option<&Filter<'_>>,
    ) -> Result<ExecOutcome, ManagerError> {
        let spec = Zeroizing::new(spec);
        let (mut stdout, mut stderr) = (Capture::default(), Capture::default());
        let end = spec
            .run(async {
                let request = Request::Script {
                    expected: None,
                    started,
                    windows,
                    background: false,
                };
                let (mut stream, _) = self.open_exec_stream(&spec, request).await?;
                let mut status = None;
                while let Some(event) = stream.events().recv().await {
                    match event {
                        StreamEvent::Stdout(bytes) => stdout.append(&bytes, spec.stdout_limit, filter),
                        StreamEvent::Stderr(bytes) => stderr.append(&bytes, spec.stderr_limit, filter),
                        StreamEvent::Exit(code) => status = code,
                        StreamEvent::Closed(CloseReason::Remote) => return Ok(CommandEnd::Exited(status)),
                        StreamEvent::Closed(CloseReason::TransportLost) => return Err(ManagerError::Channel(ChannelError::TransportLost)),
                        StreamEvent::Closed(_) => break,
                    }
                }
                Err(ManagerError::Channel(ChannelError::Closed))
            })
            .await?;
        if let Some(filter) = filter {
            stdout.filter(spec.stdout_limit, filter);
            stderr.filter(spec.stderr_limit, filter);
        }
        Ok(ExecOutcome {
            end,
            stdout: std::mem::take(&mut *stdout.bytes),
            stderr: std::mem::take(&mut *stderr.bytes),
            stdout_truncated: stdout.truncated,
            stderr_truncated: stderr.truncated,
        })
    }

    pub async fn run_command(
        &self,
        connection: Uuid,
        route: Route,
        command: String,
        output: CommandCapture,
        stopped: watch::Receiver<bool>,
    ) -> Result<CommandEnd, ManagerError> {
        self.run_command_for(connection, route, command, output, stopped, Duration::from_secs(60)).await
    }

    pub(super) async fn run_command_for(
        &self,
        connection: Uuid,
        route: Route,
        command: String,
        output: CommandCapture,
        stopped: watch::Receiver<bool>,
        deadline: Duration,
    ) -> Result<CommandEnd, ManagerError> {
        let spec = ExecSpec {
            connection,
            route,
            mode: Mode::NonInteractive,
            script: command,
            stdin_tail: None,
            timeout: Some(deadline),
            stdout_limit: OUTPUT_LIMIT,
            stderr_limit: OUTPUT_LIMIT,
            follow: false,
            stopped,
        };
        let (done, closed) = oneshot::channel();
        let mut done = Some(done);
        let mut status = None;
        let sink = Box::new(move |event| match event {
            ChannelEvent::Data(bytes) | ChannelEvent::Stderr(bytes) => output.append(&bytes),
            ChannelEvent::ExitStatus(code) if status.is_none() => status = Some(code),
            ChannelEvent::Closed(reason) => {
                if let Some(done) = done.take() {
                    let _ = done.send((reason, status));
                }
            }
            _ => {}
        });
        spec.run(async {
            let _attached = spec.exec(self, Request::Batch, sink).await?;
            match closed.await {
                Ok((CloseReason::Remote, code)) => Ok(CommandEnd::Exited(code)),
                Ok((CloseReason::TransportLost, _)) => Err(ManagerError::Channel(ChannelError::TransportLost)),
                _ => Err(ManagerError::Channel(ChannelError::Closed)),
            }
        })
        .await
    }
}

impl ConnectionManager {
    pub(super) async fn finish(
        &self,
        channel: SessionChannel,
        received: UnboundedReceiver<Option<ChannelEvent>>,
        stdin: Option<Zeroizing<Vec<u8>>>,
        deadline: Duration,
    ) -> Result<(String, Option<u32>), ManagerError> {
        let running = self.commit(|| {
            self.runtime.spawn(async move {
                let work = async {
                    if let Some(input) = stdin {
                        match channel.write(&input).await {
                            Ok(()) => channel.eof().await,
                            Err(ChannelError::Closed) => {}
                            Err(error) => return Err(ManagerError::Channel(error)),
                        }
                    }
                    collect(received).await
                };
                let ran = timeout(deadline, work).await.unwrap_or(Err(ManagerError::CommandLimit(CommandLimit::Deadline)));
                if matches!(ran, Err(ManagerError::CommandLimit(_))) {
                    channel.close().await;
                }
                ran
            })
        })?;
        let _abort = AbortOnDrop(running.abort_handle());
        match running.await {
            Ok(ran) => ran,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(_) => Err(ManagerError::Channel(ChannelError::Closed)),
        }
    }
}

pub(super) fn limited(events: UnboundedSender<Option<ChannelEvent>>) -> Box<dyn FnMut(ChannelEvent) + Send> {
    let (mut seen, mut over, mut exited) = (0, false, false);
    Box::new(move |event| {
        if over {
            return;
        }
        match &event {
            ChannelEvent::Data(bytes) if seen + bytes.len() > OUTPUT_LIMIT => {
                over = true;
                let _ = events.send(None);
                return;
            }
            ChannelEvent::Data(bytes) => seen += bytes.len(),
            ChannelEvent::ExitStatus(_) if exited => return,
            ChannelEvent::ExitStatus(_) => exited = true,
            ChannelEvent::Closed(_) => {}
            _ => return,
        }
        let _ = events.send(Some(event));
    })
}

async fn collect(mut received: UnboundedReceiver<Option<ChannelEvent>>) -> Result<(String, Option<u32>), ManagerError> {
    let (mut stdout, mut exit) = (Vec::new(), None);
    while let Some(event) = received.recv().await {
        match event {
            None => return Err(ManagerError::CommandLimit(CommandLimit::Output)),
            Some(ChannelEvent::Data(bytes)) => stdout.extend_from_slice(&bytes),
            Some(ChannelEvent::ExitStatus(code)) => exit = Some(code),
            Some(ChannelEvent::Closed(CloseReason::Remote)) => return Ok((String::from_utf8_lossy(&stdout).into_owned(), exit)),
            Some(ChannelEvent::Closed(CloseReason::TransportLost)) => return Err(ManagerError::Channel(ChannelError::TransportLost)),
            Some(ChannelEvent::Closed(_)) => break,
            Some(_) => {}
        }
    }
    Err(ManagerError::Channel(ChannelError::Closed))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    Stdout(bytes::Bytes),
    Stderr(bytes::Bytes),
    Exit(Option<u32>),
    Closed(CloseReason),
}

pub struct StreamHandle {
    events: mpsc::Receiver<StreamEvent>,
    cancel: Option<oneshot::Sender<()>>,
}

impl StreamHandle {
    pub fn events(&mut self) -> &mut mpsc::Receiver<StreamEvent> {
        &mut self.events
    }

    pub fn close(&mut self) {
        self.cancel.take();
        self.events.close();
        while self.events.try_recv().is_ok() {}
    }
}

impl ConnectionManager {
    pub async fn stream_command(
        self: &Arc<Self>,
        connection: Uuid,
        route: Route,
        command: String,
        stdin: Option<Vec<u8>>,
    ) -> Result<StreamHandle, ManagerError> {
        let spec = match command.as_str() {
            COMMAND => ExecSpec {
                stdin_tail: stdin,
                ..ExecSpec::stream(connection, route, Mode::NonInteractive, COMMAND, String::new())
            },
            FOLLOW => {
                let script =
                    String::from_utf8(stdin.unwrap_or_default()).map_err(|_| ManagerError::Channel(ChannelError::Rejected("invalid script".into())))?;
                ExecSpec::stream(connection, route, Mode::NonInteractive, FOLLOW, script)
            }
            _ => {
                let script = match stdin {
                    None => command,
                    Some(bytes) => {
                        let mut input = String::new();
                        for byte in bytes {
                            write!(input, "\\0{byte:03o}").unwrap();
                        }
                        format!("printf '%b' {} | (\n{command}\n)", quote(&input))
                    }
                };
                ExecSpec::stream(connection, route, Mode::NonInteractive, COMMAND, script)
            }
        };
        self.exec_stream(&spec, None).await
    }

    pub(super) async fn exec_stream(self: &Arc<Self>, spec: &ExecSpec, expected: Option<u64>) -> Result<StreamHandle, ManagerError> {
        let request = Request::Script {
            expected,
            started: &mut false,
            windows: None,
            background: false,
        };
        Ok(self.open_exec_stream(spec, request).await?.0)
    }

    async fn open_exec_stream(self: &Arc<Self>, spec: &ExecSpec, request: Request<'_>) -> Result<(StreamHandle, Option<Arc<Control>>), ManagerError> {
        let (send, events) = mpsc::channel(32);
        let (done, closed) = oneshot::channel();
        let mut done = Some(done);
        let mut exited = false;
        let sink = Box::new(move |event| {
            let event = match event {
                ChannelEvent::Data(bytes) => StreamEvent::Stdout(bytes),
                ChannelEvent::Stderr(bytes) => StreamEvent::Stderr(bytes),
                ChannelEvent::ExitStatus(code) if !exited => {
                    exited = true;
                    StreamEvent::Exit(Some(code))
                }
                ChannelEvent::ExitSignal(_) if !exited => {
                    exited = true;
                    StreamEvent::Exit(None)
                }
                ChannelEvent::Closed(reason) => {
                    if let Some(done) = done.take() {
                        let _ = done.send(());
                    }
                    if !exited && reason == CloseReason::Remote {
                        let _ = send.blocking_send(StreamEvent::Exit(None));
                    }
                    StreamEvent::Closed(reason)
                }
                _ => return,
            };
            let _ = send.blocking_send(event);
        });
        let attached = spec.exec(self, request, sink).await?;
        let (channel, control) = attached.held;
        let background = control.is_some();
        let (connection, keep_stdin_open) = (spec.connection, spec.follow);
        let (cancel, cancelled) = oneshot::channel();
        let manager = self.clone();
        self.runtime.spawn(async move {
            let stale = async {
                loop {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    if !manager.current(connection, &attached.key, &attached.entry).await {
                        break;
                    }
                }
            };
            tokio::select! {
                _ = closed => return,
                _ = stale, if !background => (),
                _ = cancelled => (),
            }
            if keep_stdin_open {
                channel.eof().await;
            }
            channel.close().await;
        });
        Ok((StreamHandle { events, cancel: Some(cancel) }, control))
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc::unbounded_channel;

    use super::*;
    use crate::ssh::forward::tests::until;
    use crate::testing::{Fixture, WAIT, fast, fixture};
    use rokan_ssh_testkit::{Output, ServerConfig};

    async fn spec(env: &Fixture, script: &str, stopped: watch::Receiver<bool>) -> ExecSpec {
        ExecSpec {
            connection: env.id,
            route: Route(env.manager.route(env.id).await.unwrap().key),
            mode: Mode::Unattended,
            script: script.into(),
            stdin_tail: None,
            timeout: Some(WAIT),
            stdout_limit: OUTPUT_LIMIT,
            stderr_limit: OUTPUT_LIMIT,
            follow: false,
            stopped,
        }
    }

    async fn held_exec() -> Fixture {
        fixture(
            ServerConfig {
                hold_exec: true,
                ..Default::default()
            },
            false,
            fast(),
        )
        .await
    }

    #[tokio::test]
    async fn exec_splits_and_truncates_streams() {
        let env = held_exec().await;
        let (_stop, stopped) = watch::channel(false);
        let mut request = spec(&env, "printf ", stopped).await;
        request.stdin_tail = Some(b"hello".to_vec());
        request.stdout_limit = 3;
        request.stderr_limit = 2;
        let manager = env.manager.clone();
        let run = tokio::spawn(async move { manager.exec(request).await });
        until(|| env.server.inputs() == [b"printf hello".to_vec()], "missing script or tail").await;
        assert_eq!(env.server.commands(), [COMMAND.as_bytes()]);
        env.server.output(0, Output::Stdout(vec![0xff, 0])).await;
        env.server.output(0, Output::Stderr(b"warn".to_vec())).await;
        env.server.output(0, Output::Stdout(b"ok".to_vec())).await;
        env.server.output(0, Output::Exit(23)).await;
        env.server.output(0, Output::End).await;
        let outcome = timeout(WAIT, run).await.unwrap().unwrap().unwrap();
        assert_eq!(outcome.end, CommandEnd::Exited(Some(23)));
        assert_eq!(outcome.stdout, [0xff, 0, b'o']);
        assert_eq!(outcome.stderr, b"wa");
        assert!(outcome.stdout_truncated && outcome.stderr_truncated);
    }

    #[tokio::test]
    async fn exec_times_out_and_reports_stopped() {
        let env = held_exec().await;
        for (index, end) in [CommandEnd::TimedOut, CommandEnd::Stopped].into_iter().enumerate() {
            let (stop, stopped) = watch::channel(false);
            let mut request = spec(&env, "hold", stopped).await;
            request.follow = index == 1;
            request.timeout = (index == 0).then_some(Duration::from_secs(1));
            let manager = env.manager.clone();
            let run = tokio::spawn(async move { manager.exec(request).await });
            until(|| env.server.inputs().get(index).is_some_and(|input| !input.is_empty()), "exec never started").await;
            if index == 1 {
                assert_eq!(env.server.inputs()[index], b"hold\n");
                stop.send_replace(true);
            }
            assert_eq!(timeout(WAIT, run).await.unwrap().unwrap().unwrap().end, end);
            until(|| env.server.client_closes().len() > index, "exec channel still open").await;
        }
        assert_eq!(env.server.commands(), [COMMAND.as_bytes(), FOLLOW.as_bytes()]);
        assert_eq!(env.server.accepted_connections(), 1);
    }

    async fn shell() -> (tempfile::TempDir, Fixture) {
        let home = tempfile::tempdir().unwrap();
        let config = ServerConfig {
            exec_home: Some(home.path().to_owned()),
            ..Default::default()
        };
        let env = fixture(config, false, fast()).await;
        env.vault.lock().unwrap().set_connection_password(env.id, env.server.exec_password()).unwrap();
        (home, env)
    }

    #[tokio::test]
    async fn stream_command_keeps_stdin_out_of_the_script() {
        let (_home, env) = shell().await;
        let route = Route(env.manager.route(env.id).await.unwrap().key);
        let input = b"hello\n'$(printf data)'\0\xff";
        let mut stream = env.manager.stream_command(env.id, route, "cat".into(), Some(input.to_vec())).await.unwrap();
        let mut output = Vec::new();
        while let Some(event) = timeout(WAIT, stream.events().recv()).await.unwrap() {
            match event {
                StreamEvent::Stdout(bytes) => output.extend_from_slice(&bytes),
                StreamEvent::Exit(Some(0)) | StreamEvent::Closed(CloseReason::Remote) => {}
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(output, input);
        assert_eq!(env.server.commands(), [COMMAND.as_bytes()]);
    }

    #[tokio::test]
    async fn exec_sends_no_local_env() {
        if std::env::var_os("ROKAN_EXEC_ENV_TEST").is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "ssh::exec::tests::exec_sends_no_local_env"])
                .env("ROKAN_EXEC_ENV_TEST", "1")
                .env("ROKAN_KEY", "exec-local-only")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        assert_eq!(std::env::var("ROKAN_KEY").as_deref(), Ok("exec-local-only"));
        let (_home, env) = shell().await;
        let (_stop, stopped) = watch::channel(false);
        let result = env.manager.exec(spec(&env, "env", stopped).await).await.unwrap();
        assert_eq!(result.end, CommandEnd::Exited(Some(0)));
        assert!(!result.stdout_truncated && !result.stderr_truncated);
        let output = String::from_utf8(result.stdout).unwrap();
        assert!(output.lines().any(|line| line.starts_with("HOME=")));
        assert!(!output.contains("ROKAN_KEY") && !output.contains("exec-local-only"));
    }

    #[test]
    fn output_limit_applies_before_the_queue() {
        let (events, mut received) = unbounded_channel();
        let mut sink = limited(events);
        let chunk = 32 * 1024;
        for _ in 0..64 {
            sink(ChannelEvent::Data(vec![0u8; chunk].into()));
            sink(ChannelEvent::Stderr(vec![0u8; chunk].into()));
        }
        sink(ChannelEvent::ExitStatus(0));
        sink(ChannelEvent::Closed(CloseReason::Remote));
        let mut queued = Vec::new();
        while let Ok(event) = received.try_recv() {
            queued.push(event);
        }
        let data: usize = queued
            .iter()
            .map(|event| match event {
                Some(ChannelEvent::Data(bytes)) => bytes.len(),
                Some(other) => panic!("queued {other:?}"),
                None => 0,
            })
            .sum();
        assert_eq!(data, OUTPUT_LIMIT);
        assert_eq!(queued.len(), OUTPUT_LIMIT / chunk + 1);
        assert_eq!(queued.last(), Some(&None));
    }

    #[test]
    fn only_the_first_exit_status_is_queued() {
        let (events, mut received) = unbounded_channel();
        let mut sink = limited(events);
        for code in 0..1000 {
            sink(ChannelEvent::ExitStatus(code));
        }
        assert_eq!(received.try_recv(), Ok(Some(ChannelEvent::ExitStatus(0))));
        assert!(received.try_recv().is_err());
    }
    #[tokio::test]
    async fn batch_uses_login_shell_without_rewriting_input() {
        let answers = rokan_ssh_testkit::ExecAnswers::new();
        let env = fixture(
            ServerConfig {
                exec_answers: Some(answers.clone()),
                ..Default::default()
            },
            false,
            fast(),
        )
        .await;
        let (_stop, stopped) = watch::channel(false);
        let route = Route(env.manager.route(env.id).await.unwrap().key);
        let command = "set -l value 'a b'\necho $value";
        answers.push("a b");
        env.manager
            .run_command(env.id, route, command.into(), CommandCapture::default(), stopped)
            .await
            .unwrap();
        assert_eq!(answers.requests(), [(command.as_bytes().to_vec(), vec![])]);
    }
}
