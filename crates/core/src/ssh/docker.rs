//! A Docker handle pins the first route it resolves, but holds no SSH channel between calls.
//! The probe belongs to the pooled transport. Every command in one operation must still use
//! that transport, including the action following an identity check. Logs and pulls use the
//! deadline only for connection and probe. Never return CLI diagnostics for run or a full inspect:
//! either may contain environment values. The handle's mode applies to every dial and command.
//! Explicit UI retries can prompt, but an unattended handle can never escalate to interactive.
//! Finite log tails merge both container streams remotely and keep a bounded UTF-8 prefix.

use std::sync::Arc;
use std::time::Duration;

use rokan_collect::docker::{self, Action, ComposeAction, Container, Details, Image, Network, Prefix, ProbeResult, Project, RunError, RunSpec, Volume};
use rokan_collect::{COMMAND, FOLLOW, quote};
use rokan_ssh::channel::{ChannelError, ChannelOwner, CloseReason, Hold};
use tokio::sync::OnceCell;
use tokio::time::timeout;
use uuid::Uuid;

use super::collect::on_runtime;
use super::exec::{OUTPUT_LIMIT, log_text};
use super::manager::{Attached, Key};
use super::{CommandLimit, ConnectionManager, ExecSpec, ManagerError, Mode, Route, StreamEvent, StreamHandle};

const DEADLINE: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub enum DockerError {
    Manager(ManagerError),
    Unavailable(ProbeResult),
    Changed,
    Run(RunError),
    Failed(String),
    InvalidOutput,
}

impl From<ManagerError> for DockerError {
    fn from(error: ManagerError) -> Self {
        Self::Manager(error)
    }
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub containers: Vec<Container>,
    pub projects: Vec<Project>,
}

#[derive(Clone)]
pub struct Docker {
    manager: Arc<ConnectionManager>,
    connection: Uuid,
    mode: Mode,
    route: Arc<OnceCell<Key>>,
    line: Option<super::Line>,
}

struct Session {
    docker: Docker,
    attached: Attached<Hold>,
    prefix: Prefix,
}

impl ConnectionManager {
    pub fn docker(self: &Arc<Self>, connection: Uuid, mode: Mode) -> Docker {
        Docker {
            manager: self.clone(),
            connection,
            mode,
            route: Default::default(),
            line: None,
        }
    }
}

pub(super) struct Detection {
    at: std::time::Instant,
    value: (Prefix, ProbeResult),
}

impl Docker {
    async fn operation<T, F>(&self, work: impl FnOnce(Session, ProbeResult) -> F + Send + 'static) -> Result<T, DockerError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, DockerError>> + Send,
    {
        self.execute(false, work).await
    }

    async fn execute<T, F>(&self, retry: bool, work: impl FnOnce(Session, ProbeResult) -> F + Send + 'static) -> Result<T, DockerError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, DockerError>> + Send,
    {
        let start = std::time::Instant::now();
        let mut docker = self.clone();
        if retry && docker.mode != Mode::Unattended {
            docker.mode = Mode::Interactive;
        }
        on_runtime(&self.manager.runtime, async move {
            let run = async move {
                let manager = &docker.manager;
                let connection = docker.connection;
                manager.ensure_unlocked()?;
                let key = docker
                    .route
                    .get_or_try_init(|| async { Ok::<_, ManagerError>(manager.route(connection).await?.key) })
                    .await?;
                let line = docker.line;
                if line.is_some() && manager.pooled_line(key) != line {
                    return Err(ManagerError::Channel(ChannelError::TransportLost).into());
                }
                let attached = manager
                    .attach(connection, Some(key), docker.mode, move |entry| async move {
                        if line.is_some_and(|line| line.0 != entry.id) {
                            return Err(ChannelError::TransportLost);
                        }
                        entry.transport.hold(ChannelOwner::Command(connection))
                    })
                    .await?;
                let mut session = Session {
                    docker,
                    attached,
                    prefix: Prefix::Docker,
                };
                let (prefix, result) = {
                    let mut cache = session.attached.entry.docker.lock().await;
                    match &*cache {
                        Some(found) if !retry || found.at >= start => found.value.clone(),
                        _ => {
                            let value = session.detect().await?;
                            *cache = Some(Detection {
                                at: std::time::Instant::now(),
                                value: value.clone(),
                            });
                            value
                        }
                    }
                };
                session.prefix = prefix;
                match result {
                    ProbeResult::Ready { .. } => work(session, result).await,
                    other => Err(DockerError::Unavailable(other)),
                }
            };
            timeout(DEADLINE, run).await.map_err(|_| ManagerError::CommandLimit(CommandLimit::Deadline))?
        })
        .await
    }

    pub async fn probe(&self) -> Result<ProbeResult, DockerError> {
        match self.operation(|_, result| async move { Ok(result) }).await {
            Err(DockerError::Unavailable(state)) => Ok(state),
            other => other,
        }
    }

    pub async fn probe_with_prefix(&self) -> Result<(ProbeResult, Prefix), DockerError> {
        self.operation(|session, result| async move { Ok((result, session.prefix)) }).await
    }

    pub async fn retry_probe(&self) -> Result<(ProbeResult, Prefix), DockerError> {
        self.execute(true, |session, result| async move { Ok((result, session.prefix)) }).await
    }

    pub async fn ps(&self) -> Result<Vec<Container>, DockerError> {
        self.operation(|session, _| async move { Ok(session.sample(true, false).await?.containers) })
            .await
    }

    pub async fn refresh(&self) -> Result<Snapshot, DockerError> {
        self.operation(|session, _| async move { session.sample(false, true).await }).await
    }

    pub async fn panel(mut self, line: super::Line) -> Result<Vec<Container>, DockerError> {
        self.line = Some(line);
        self.operation(|session, _| async move { Ok(session.sample(true, true).await?.containers) })
            .await
    }

    pub async fn references(&self, ids: Vec<String>) -> Result<Vec<Details>, DockerError> {
        const FIELDS: &str = r#"{"Id":{{json .Id}},"Name":{{json .Name}},"Image":{{json .Image}},"Config":{"Image":{{json .Config.Image}}},"Mounts":{{json .Mounts}},"NetworkSettings":{"Networks":{{json .NetworkSettings.Networks}}}}"#;
        self.operation(move |session, _| async move {
            let mut result = Vec::new();
            let mut remaining = OUTPUT_LIMIT;
            for batch in ids.chunks(128) {
                let args = batch.iter().map(|id| quote(id)).collect::<Vec<_>>().join(" ");
                let command = format!("{} inspect --type container --format {} -- {args}", session.prefix.command(), quote(FIELDS));
                let output = session.checked(command).await?;
                remaining = remaining.checked_sub(output.len()).ok_or(DockerError::InvalidOutput)?;
                let mut rows = output.lines().filter_map(docker::inspect);
                for id in batch {
                    let row = rows
                        .next()
                        .filter(|row| row.id == *id && !row.image_id.is_empty())
                        .ok_or(DockerError::Changed)?;
                    result.push(row);
                }
            }
            Ok(result)
        })
        .await
    }

    pub async fn compose_file(&self, paths: Vec<String>) -> Result<String, DockerError> {
        const LIMIT: usize = 1024 * 1024;
        self.operation(move |session, _| async move {
            let sftp = super::sftp::shared(&session.attached.entry).await.map_err(ManagerError::Channel)?;
            let mut content = Vec::new();
            for path in paths {
                if !content.is_empty() {
                    content.extend_from_slice(b"\n---\n");
                }
                let limit = LIMIT.checked_sub(content.len()).ok_or(DockerError::InvalidOutput)?;
                let opened = sftp.open_file(&path).await.map_err(|_| DockerError::InvalidOutput)?;
                let (file, _) = opened.ok_or(DockerError::InvalidOutput)?;
                content.extend(file.read_to_eof(limit).await.map_err(|_| DockerError::InvalidOutput)?);
            }
            String::from_utf8(content).map_err(|_| DockerError::InvalidOutput)
        })
        .await
    }

    async fn command(&self, args: String) -> Result<String, DockerError> {
        self.operation(move |session, _| async move { session.checked(format!("{} {args}", session.prefix.command())).await })
            .await
    }

    pub async fn resource_counts(&self) -> Result<Vec<u32>, DockerError> {
        self.operation(|session, _| async move {
            let prefix = session.prefix.command();
            let script = ["image ls", "volume ls", "network ls"]
                .map(|cmd| format!("{prefix} {cmd} --format '.' || exit $?\nprintf '=\\n'"))
                .join("\n");
            let output = session.checked(script).await?;
            let mut counts = vec![];
            let mut n = 0;
            for line in output.lines() {
                match line {
                    "." => n += 1,
                    "=" => {
                        counts.push(n);
                        n = 0;
                    }
                    _ => {}
                }
            }
            if counts.len() != 3 {
                return Err(DockerError::InvalidOutput);
            }
            Ok(counts)
        })
        .await
    }

    pub async fn images(&self) -> Result<Vec<Image>, DockerError> {
        self.operation(|session, _| async move {
            let output = session
                .checked(format!("{} image ls --no-trunc --format '{{{{json .}}}}'", session.prefix.command()))
                .await?;
            let mut list = docker::images(&output);
            session.metadata(&mut list, "image", |i| &i.id, docker::image_details).await?;
            Ok(list)
        })
        .await
    }

    pub async fn volumes(&self) -> Result<Vec<Volume>, DockerError> {
        self.operation(|session, _| async move {
            let output = session
                .checked(format!("{} volume ls --format '{{{{json .}}}}'", session.prefix.command()))
                .await?;
            let mut list = docker::volumes(&output);
            session.metadata(&mut list, "volume", |v| &v.name, docker::volume_details).await?;
            Ok(list)
        })
        .await
    }

    pub async fn networks(&self) -> Result<Vec<Network>, DockerError> {
        self.operation(|session, _| async move {
            let output = session
                .checked(format!("{} network ls --no-trunc --format '{{{{json .}}}}'", session.prefix.command()))
                .await?;
            let mut list = docker::networks(&output);
            session.metadata(&mut list, "network", |n| &n.id, docker::network_details).await?;
            Ok(list)
        })
        .await
    }

    pub async fn inspect(&self, id: &str) -> Result<Details, DockerError> {
        let id = id.to_owned();
        self.operation(move |session, _| async move {
            let mut details = session.inspect(&id).await?;
            if !details.image_id.is_empty() {
                let mut image = Image {
                    id: details.image_id.clone(),
                    ..Default::default()
                };
                session
                    .metadata(std::slice::from_mut(&mut image), "image", |i| &i.id, docker::image_details)
                    .await?;
                details.image_created = image.created_at;
            }
            Ok(details)
        })
        .await
    }

    pub async fn create_volume(&self, name: &str, driver: &str) -> Result<(), DockerError> {
        self.command(docker::create_volume(name, driver).ok_or(DockerError::InvalidOutput)?)
            .await
            .map(drop)
    }

    pub async fn create_network(&self, name: &str, driver: &str, subnet: &str) -> Result<(), DockerError> {
        self.command(docker::create_network(name, driver, subnet).ok_or(DockerError::InvalidOutput)?)
            .await
            .map(drop)
    }

    pub async fn prune_estimate(&self) -> Result<u64, DockerError> {
        self.operation(|session, _| async move {
            let prefix = session.prefix.command();
            let df = session.checked(format!("{prefix} {}", docker::SYSTEM_DF)).await?;
            let images = session.checked(format!("{prefix} {}", docker::DANGLING_IMAGES)).await?;
            docker::prune_estimate(&df, &images).ok_or(DockerError::InvalidOutput)
        })
        .await
    }

    pub async fn prune_system(&self) -> Result<(), DockerError> {
        self.command(docker::SYSTEM_PRUNE.into()).await.map(drop)
    }

    pub async fn act(&self, id: &str, name: &str, action: Action) -> Result<(), DockerError> {
        let (id, name) = (id.to_owned(), name.to_owned());
        self.operation(move |session, _| async move {
            if session.inspect(&id).await?.name != name {
                return Err(DockerError::Changed);
            }
            match session.checked(docker::action_script(session.prefix, action, &id)).await {
                Err(DockerError::Failed(message)) if missing_container(&message) => Err(DockerError::Changed),
                result => result.map(drop),
            }
        })
        .await
    }

    pub async fn compose(&self, project: &Project, action: ComposeAction) -> Result<(), DockerError> {
        self.compose_checked(project, action, Vec::new()).await
    }

    pub async fn compose_checked(&self, project: &Project, action: ComposeAction, members: Vec<(String, String)>) -> Result<(), DockerError> {
        let project = project.clone();
        self.operation(move |session, probe| async move {
            if matches!(probe, ProbeResult::Ready { compose: None, .. }) {
                return Err(DockerError::Failed("Docker Compose is not installed".into()));
            }
            if matches!(action, ComposeAction::Down | ComposeAction::Stop) {
                let current = session.sample(false, false).await?;
                if !current
                    .projects
                    .iter()
                    .any(|p| p.name == project.name && p.config_files == project.config_files)
                    || docker::project_members(current.containers.iter(), &project.name) != members
                {
                    return Err(DockerError::Changed);
                }
            }
            session.checked(docker::compose_script(session.prefix, &project, action)).await?;
            Ok(())
        })
        .await
    }

    pub async fn remove_reference(&self, image: Image) -> Result<(), DockerError> {
        if image.dangling {
            return self.remove_image(&image.id).await;
        }
        self.operation(move |session, _| async move {
            let reference = quote(&format!("{}:{}", image.repository, image.tag));
            let prefix = session.prefix.command();
            let (out, status) = session.output(format!("{prefix} image inspect --format '{{{{.Id}}}}' -- {reference}")).await?;
            if status != Some(0) || out.trim() != image.id {
                return Err(DockerError::Changed);
            }
            session.checked(format!("{prefix} image rm -- {reference}")).await?;
            Ok(())
        })
        .await
    }

    pub async fn remove_image(&self, id: &str) -> Result<(), DockerError> {
        self.command(format!("image rm -- {}", quote(id))).await.map(drop)
    }

    pub async fn prune_images(&self) -> Result<(), DockerError> {
        self.command("image prune -f".into()).await.map(drop)
    }

    pub async fn remove_volume(&self, name: &str) -> Result<(), DockerError> {
        self.command(format!("volume rm -- {}", quote(name))).await.map(drop)
    }

    pub async fn remove_network(&self, id: &str) -> Result<(), DockerError> {
        self.command(format!("network rm -- {}", quote(id))).await.map(drop)
    }

    pub async fn run(&self, spec: RunSpec) -> Result<String, DockerError> {
        let mut args = docker::run_args(&spec).map_err(DockerError::Run)?.join(" ");
        if !spec.env.is_empty() {
            args.push_str(" <<'ROKAN_ENV'\n");
            args.push_str(&spec.env.join("\n"));
            args.push_str("\nROKAN_ENV");
        }
        self.operation(move |session, _| async move {
            let (output, exit) = session.output(format!("{} {args}", session.prefix.command())).await?;
            if exit != Some(0) {
                return Err(DockerError::Failed("docker run failed".into()));
            }
            output
                .lines()
                .find(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned)
                .ok_or(DockerError::InvalidOutput)
        })
        .await
    }

    pub async fn logs(&self, id: &str) -> Result<StreamHandle, DockerError> {
        self.follow(format!("logs -f --tail 500 --timestamps -- {}", quote(id))).await
    }

    pub async fn logs_tail(&self, id: &str, lines: u32) -> Result<(String, bool), DockerError> {
        if id.contains('\0') {
            return Err(DockerError::InvalidOutput);
        }
        let args = format!("logs --tail {lines} --timestamps -- {} 2>&1", quote(id));
        self.operation(move |session, _| async move {
            let script = format!("{} {args}", session.prefix.command());
            let (text, exit, truncated) = session.read(script, true).await?;
            match exit {
                Some(0) => Ok((text, truncated)),
                _ if missing_container(&text) => Err(DockerError::Changed),
                _ => Err(DockerError::Failed("docker logs failed".into())),
            }
        })
        .await
    }

    pub async fn pull(&self, image: &str) -> Result<StreamHandle, DockerError> {
        self.follow(format!("pull -- {}", quote(image))).await
    }

    async fn follow(&self, args: String) -> Result<StreamHandle, DockerError> {
        let session = self.operation(|session, _| async move { Ok(session) }).await?;
        if args.contains(['\n', '\r', '\0']) {
            return Err(DockerError::InvalidOutput);
        }
        session.stream(FOLLOW, format!("{} {args}", session.prefix.command())).await
    }

    pub async fn exec_command(&self, id: &str) -> Result<String, DockerError> {
        if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(DockerError::Changed);
        }
        let id = id.to_owned();
        self.operation(move |session, _| async move { Ok(docker::exec_command(session.prefix, &id)) })
            .await
    }
}

impl Session {
    async fn sample(&self, panel: bool, stats: bool) -> Result<Snapshot, DockerError> {
        let script = if panel {
            docker::panel_script(self.prefix)
        } else {
            docker::refresh_script(self.prefix)
        };
        let (output, exit) = self.output(script).await?;
        if exit != Some(0) {
            return Err(DockerError::Unavailable(docker::probe(&output, exit)));
        }
        let (mut containers, projects) = docker::refresh(&output).ok_or(DockerError::InvalidOutput)?;
        if stats && !containers.is_empty() {
            let script = format!("{} stats --no-stream --no-trunc --format '{{{{json .}}}}'", self.prefix.command());
            if let Ok(Ok(output)) = timeout(Duration::from_millis(1500), self.checked(script)).await {
                docker::apply_stats(&mut containers, &output);
            }
        }
        Ok(Snapshot { containers, projects })
    }

    async fn metadata<T: Send>(&self, items: &mut [T], kind: &str, key: fn(&T) -> &str, apply: fn(&mut [T], &str)) -> Result<(), DockerError> {
        let fields = match kind {
            "image" => {
                r#"{"Id":{{json .Id}},"Created":{{json .Created}},"Os":{{json .Os}},"Architecture":{{json .Architecture}},"RootFS":{{json .RootFS}},"Config":{"Cmd":{{json .Config.Cmd}},"WorkingDir":{{json .Config.WorkingDir}}}}"#
            }
            "volume" => r#"{"Name":{{json .Name}},"Mountpoint":{{json .Mountpoint}},"CreatedAt":{{json .CreatedAt}}}"#,
            _ => r#"{"Id":{{json .Id}},"IPAM":{{json .IPAM}}}"#,
        };
        for batch in items.chunks_mut(64) {
            let args = batch.iter().map(|i| quote(key(i))).collect::<Vec<_>>().join(" ");
            let script = format!("{} {kind} inspect --format {} -- {args}", self.prefix.command(), quote(fields));
            let (output, _) = self.output(script).await?;
            apply(batch, &output);
        }
        Ok(())
    }

    async fn detect(&self) -> Result<(Prefix, ProbeResult), DockerError> {
        let (output, exit) = self.output(docker::probe_script(Prefix::Docker)).await?;
        let result = docker::probe(&output, exit);
        if result != ProbeResult::PermissionDenied {
            return Ok((Prefix::Docker, result));
        }
        let (output, exit) = self.output(docker::probe_script(Prefix::SudoDocker)).await?;
        let result = match docker::probe(&output, exit) {
            ready @ ProbeResult::Ready { .. } => ready,
            _ => ProbeResult::PermissionDenied,
        };
        Ok((Prefix::SudoDocker, result))
    }

    async fn stream(&self, command: &str, script: String) -> Result<StreamHandle, DockerError> {
        let spec = ExecSpec::stream(self.docker.connection, Route(self.attached.key.clone()), self.docker.mode, command, script);
        Ok(self.docker.manager.exec_stream(&spec, Some(self.attached.entry.id)).await?)
    }

    async fn output(&self, script: String) -> Result<(String, Option<u32>), DockerError> {
        let (text, exit, _) = self.read(script, false).await?;
        Ok((text, exit))
    }

    async fn read(&self, script: String, logs: bool) -> Result<(String, Option<u32>, bool), DockerError> {
        let mut stream = self.stream(COMMAND, script).await?;
        let mut truncated = false;
        let mut output = Vec::new();
        let mut errors = Vec::new();
        let mut exit = None;
        while let Some(event) = stream.events().recv().await {
            match event {
                StreamEvent::Stdout(data) | StreamEvent::Stderr(data) if logs => {
                    let count = data.len().min(OUTPUT_LIMIT - output.len());
                    output.extend_from_slice(&data[..count]);
                    truncated |= count < data.len();
                }
                StreamEvent::Stdout(data) => output.extend_from_slice(&data),
                StreamEvent::Stderr(data) => errors.extend_from_slice(&data),
                StreamEvent::Exit(code) => exit = code,
                StreamEvent::Closed(CloseReason::Remote) => {
                    if exit != Some(0) && !errors.is_empty() {
                        output.push(b'\n');
                        output.extend(errors);
                    }
                    return Ok((log_text(&output, truncated), exit, truncated));
                }
                StreamEvent::Closed(CloseReason::TransportLost) => return Err(ManagerError::Channel(ChannelError::TransportLost).into()),
                StreamEvent::Closed(_) => break,
            }
            if output.len() + errors.len() > OUTPUT_LIMIT {
                return Err(ManagerError::CommandLimit(CommandLimit::Output).into());
            }
        }
        Err(ManagerError::Channel(ChannelError::Closed).into())
    }

    async fn checked(&self, script: String) -> Result<String, DockerError> {
        let (output, exit) = self.output(script).await?;
        if exit == Some(0) {
            return Ok(output);
        }
        let mut tail: Vec<_> = output.lines().rev().take(3).map(|line| &line[..line.floor_char_boundary(512)]).collect();
        tail.reverse();
        Err(DockerError::Failed(tail.join("\n")))
    }

    async fn inspect(&self, id: &str) -> Result<Details, DockerError> {
        let script = format!("{} inspect --type container --format '{{{{json .}}}}' -- {}", self.prefix.command(), quote(id));
        let (output, exit) = self.output(script).await?;
        if exit != Some(0) {
            return Err(if missing_container(&output) {
                DockerError::Changed
            } else {
                DockerError::Failed("docker inspect failed".into())
            });
        }
        let details = docker::inspect(&output).ok_or(DockerError::InvalidOutput)?;
        if details.id != id {
            return Err(DockerError::Changed);
        }
        Ok(details)
    }
}

fn missing_container(message: &str) -> bool {
    message.contains("No such container") || message.contains("No such object")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::forward::tests::until;
    use crate::ssh::manager_tests::pooled;
    use crate::ssh::{Route, Settings};
    use crate::testing::{Fixture, WAIT, draft_of, fast, fixture, fixture_with};
    use rokan_ssh::transport::Timeouts;
    use rokan_ssh_testkit::{ExecAnswers, Output, ServerConfig};

    const READY: &str = "{\"Client\":{\"Version\":\"27.3.0\"},\"Server\":{\"Version\":\"27.3.1\"}}\n2.29.7\n";
    const DENIED: &[u8] = b"permission denied while trying to connect to the Docker daemon socket at unix:///var/run/docker.sock";
    const ID: &str = "af13b4723ee7dc256278d80341de9f55bba07652316543bf6fd7fa5eb9bc8acf";

    async fn server() -> (Fixture, ExecAnswers) {
        let answers = ExecAnswers::new();
        let config = ServerConfig {
            exec_answers: Some(answers.clone()),
            ..Default::default()
        };
        (fixture(config, false, fast()).await, answers)
    }

    async fn stream(env: &Fixture) -> StreamHandle {
        let route = Route(env.manager.route(env.id).await.unwrap().key);
        env.manager
            .stream_command(env.id, route, COMMAND.to_owned(), Some(b"test input".to_vec()))
            .await
            .unwrap()
    }

    async fn event(handle: &mut StreamHandle) -> StreamEvent {
        timeout(WAIT, handle.events().recv()).await.unwrap().unwrap()
    }

    async fn ready() -> (Fixture, ExecAnswers, Docker) {
        let (env, answers) = server().await;
        answers.push(READY);
        let docker = env.manager.docker(env.id, Mode::NonInteractive);
        (env, answers, docker)
    }

    async fn manual_server() -> Fixture {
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
    async fn docker_permission_denied_detected_with_chinese_locale() {
        let (env, answers) = server().await;
        answers.later()(DENIED.to_vec(), 1);
        answers.push(READY);
        let docker = env.manager.docker(env.id, Mode::NonInteractive);
        let other = env.manager.docker(env.id, Mode::NonInteractive);
        assert_eq!(env.server.accepted_connections(), 0);
        let (a, b) = tokio::join!(docker.probe(), other.probe());
        let ready = ProbeResult::Ready {
            version: "27.3.1".into(),
            compose: Some("2.29.7".into()),
        };
        assert_eq!(a.unwrap(), ready);
        assert_eq!(b.unwrap(), ready);
        answers.push("\n==> ps <==\n\n==> stats <==\n\n==> compose <==\n[]\n==> end <==\n");
        assert!(docker.refresh().await.unwrap().containers.is_empty());
        let sent = answers.requests();
        assert_eq!(sent.len(), 3);
        assert!(sent.iter().all(|(command, _)| command == COMMAND.as_bytes()));
        assert!(sent[0].1.starts_with(b"LC_MESSAGES=C docker version "));
        assert!(sent[1].1.starts_with(b"LC_MESSAGES=C sudo -n docker version "));
        assert!(String::from_utf8_lossy(&sent[2].1).contains("LC_MESSAGES=C sudo -n docker ps -a"));
        assert_eq!(env.server.accepted_connections(), 1);
        assert!(env.server.pty_modes().is_empty());
        let entry = pooled(&env.manager);
        env.server.disconnect_all("restart").await;
        until(|| entry.transport.is_closed(), "still connected").await;
        answers.later()(b"sh: docker: not found".to_vec(), 127);
        assert_eq!(docker.probe().await.unwrap(), ProbeResult::NotInstalled);
        assert_eq!(env.server.accepted_connections(), 2);
        assert_eq!(answers.requests().len(), 4);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_compose_file_that_is_a_fifo_is_not_opened() {
        use crate::ssh::sftp::tests::served_with;
        use rokan_ssh_testkit::{SftpConfig, fifo};
        let answers = ExecAnswers::new();
        let config = ServerConfig {
            exec_answers: Some(answers.clone()),
            ..Default::default()
        };
        let (env, root, base) = served_with(config, false, fast(), SftpConfig::new).await;
        answers.push(READY);
        let docker = env.manager.docker(env.id, Mode::NonInteractive);
        let file = format!("{base}/a");
        assert_eq!(docker.compose_file(vec![file.clone(), file.clone()]).await.unwrap(), "rokan\n---\nrokan");
        fifo(&root.path().join("fifo"));
        let refused = docker.compose_file(vec![file, format!("{base}/fifo")]).await;
        let opened = env.server.sftp().ops().iter().any(|op| op.starts_with("open ") && op.ends_with("fifo"));
        assert!(matches!(refused, Err(DockerError::InvalidOutput)) && !opened, "{refused:?} {opened}");
    }

    #[tokio::test]
    async fn sudo_password_required_is_denied() {
        for (reply, code) in [("sudo: a password is required", 1), ("sh: sudo: not found", 127)] {
            let (env, answers) = server().await;
            answers.later()(DENIED.to_vec(), 1);
            answers.later()(reply.as_bytes().to_vec(), code);
            let docker = env.manager.docker(env.id, Mode::NonInteractive);
            assert_eq!(docker.probe().await.unwrap(), ProbeResult::PermissionDenied);
            assert_eq!(docker.probe().await.unwrap(), ProbeResult::PermissionDenied);
            assert!(docker.refresh().await.is_err());
            assert_eq!(answers.requests().len(), 2);
        }
    }

    #[tokio::test]
    async fn changed_images_and_containers_are_not_modified() {
        let (env, answers) = server().await;
        answers.push(READY);
        let docker = env.manager.docker(env.id, Mode::NonInteractive);

        answers.push("other-id");
        let image = Image {
            id: "original".into(),
            repository: "web".into(),
            tag: "latest".into(),
            ..Default::default()
        };
        assert!(matches!(docker.remove_reference(image).await, Err(DockerError::Changed)));
        assert!(String::from_utf8_lossy(&answers.requests()[1].1).contains("inspect"));
        let original = format!(r#"{{"Id":"{ID}","Name":"/web","Config":{{"Image":"nginx"}}}}"#);
        answers.push(original.replace(ID, &"b".repeat(64)));
        answers.push(original.replace("/web", "/other"));
        answers.later()(b"Error: No such container: web".to_vec(), 1);
        for _ in 0..3 {
            assert!(matches!(docker.act(ID, "web", Action::Stop).await, Err(DockerError::Changed)));
        }
        let sent = answers.requests();
        assert_eq!(sent.len(), 5);
        assert!(sent[2..].iter().all(|(_, input)| {
            let script = String::from_utf8_lossy(input);
            script.contains("inspect") && script.contains(ID) && !script.contains("stop")
        }));
        answers.push(original.clone());
        answers.push("web");
        docker.act(ID, "web", Action::Stop).await.unwrap();
        assert_eq!(answers.requests().len(), 7);
        assert!(String::from_utf8_lossy(&answers.requests()[6].1).contains(&format!("docker stop -- '{ID}'")));
        answers.push(original);
        answers.later()(b"Error response from daemon: No such container: web".to_vec(), 1);
        assert!(matches!(docker.act(ID, "web", Action::Stop).await, Err(DockerError::Changed)));
        answers.later()(b"Cannot connect to Docker daemon".to_vec(), 1);
        assert!(matches!(docker.inspect(ID).await, Err(DockerError::Failed(_))));
    }

    #[tokio::test]
    async fn refresh_ignores_stderr_between_stdout_chunks() {
        let env = manual_server().await;
        let docker = env.manager.docker(env.id, Mode::NonInteractive);
        let refresh = tokio::spawn(async move { docker.refresh().await });
        for index in 0..2 {
            until(|| env.server.inputs().get(index).is_some_and(|data| !data.is_empty()), "missing script").await;
            if index == 0 {
                env.server.output(index, Output::Stdout(READY.into())).await;
            } else {
                env.server.output(index, Output::Stdout(b"\n==> p".to_vec())).await;
                env.server.output(index, Output::Stderr(b"WARNING: obsolete\n".to_vec())).await;
                env.server.output(index, Output::Stdout(b"s <==\n\n==> end <==\n".to_vec())).await;
            }
            env.server.output(index, Output::Exit(0)).await;
            env.server.output(index, Output::End).await;
        }
        assert!(timeout(WAIT, refresh).await.unwrap().unwrap().unwrap().containers.is_empty());
    }

    #[tokio::test]
    async fn an_idle_handle_does_not_keep_the_transport_alive() {
        let answers = ExecAnswers::new();
        let config = ServerConfig {
            exec_answers: Some(answers.clone()),
            ..Default::default()
        };
        let settings = Settings {
            timeouts: Timeouts {
                idle: Duration::from_millis(200),
                ..Default::default()
            },
            ..Default::default()
        };
        let env = fixture_with(config, false, settings).await;
        answers.push(READY);
        let docker = env.manager.docker(env.id, Mode::NonInteractive);
        assert!(matches!(docker.probe().await.unwrap(), ProbeResult::Ready { .. }));
        until(|| env.server.open_connections() == 0, "idle connection was retained").await;
        answers.later()(b"Cannot connect to the Docker daemon".to_vec(), 1);
        assert_eq!(docker.probe().await.unwrap(), ProbeResult::DaemonDown);
        assert_eq!(env.server.accepted_connections(), 2);
    }

    #[tokio::test]
    async fn operation_deadline_does_not_end_a_live_log() {
        let (_env, answers, docker) = ready().await;

        let release = answers.hold("still live");

        let mut logs = docker.logs(ID).await.unwrap();
        let finish = answers.hold("");
        let request = tokio::spawn(async move { docker.images().await });
        until(|| answers.requests().get(2).is_some_and(|(_, data)| !data.is_empty()), "image request missing").await;
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(61)).await;
        tokio::time::resume();
        assert!(matches!(
            timeout(WAIT, request).await.unwrap().unwrap(),
            Err(DockerError::Manager(ManagerError::CommandLimit(CommandLimit::Deadline)))
        ));
        finish();
        release();
        assert_eq!(event(&mut logs).await, StreamEvent::Stdout("still live".into()));
    }

    #[tokio::test]
    async fn stream_delivers_and_closes() {
        let (env, answers) = server().await;
        answers.later()(b"hello".to_vec(), 3);
        let mut handle = stream(&env).await;
        assert_eq!(event(&mut handle).await, StreamEvent::Stdout("hello".into()));
        assert_eq!(event(&mut handle).await, StreamEvent::Exit(Some(3)));
        assert_eq!(event(&mut handle).await, StreamEvent::Closed(CloseReason::Remote));
        assert!(handle.events().recv().await.is_none());
        assert_eq!(answers.requests(), [(COMMAND.as_bytes().to_vec(), b"test input".to_vec())]);
        let release = answers.hold("late");
        let mut handle = stream(&env).await;
        let before = env.server.client_closes().len();
        handle.close();
        until(|| env.server.client_closes().len() > before, "client close missing").await;
        release();
        assert!(timeout(WAIT, handle.events().recv()).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn stream_separates_stderr_and_reports_missing_status() {
        let env = manual_server().await;
        let mut handle = stream(&env).await;
        env.server.output(0, Output::Stderr(b"warning".to_vec())).await;
        env.server.output(0, Output::End).await;
        assert_eq!(event(&mut handle).await, StreamEvent::Stderr("warning".into()));
        assert_eq!(event(&mut handle).await, StreamEvent::Exit(None));
        assert_eq!(event(&mut handle).await, StreamEvent::Closed(CloseReason::Remote));
    }

    #[tokio::test]
    async fn stream_stops_on_route_change() {
        let (env, answers) = server().await;
        let release = answers.hold("late");
        let route = Route(env.manager.route(env.id).await.unwrap().key);
        let mut handle = stream(&env).await;
        {
            let vault = env.manager.vault.lock().unwrap();
            let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
            draft.user = "another".into();
            vault.update_connection(env.id, draft).unwrap();
        }
        assert_eq!(event(&mut handle).await, StreamEvent::Closed(CloseReason::Local));
        until(|| !env.server.client_closes().is_empty(), "stale channel still open").await;
        release();
        assert!(env.manager.stream_command(env.id, route, COMMAND.to_owned(), None).await.is_err());
        assert_eq!(answers.requests().len(), 1);
    }

    #[tokio::test]
    async fn logs_close_on_drop() {
        let (env, answers, docker) = ready().await;

        let release = answers.hold("late");

        let logs = docker.logs(ID).await.unwrap();
        until(|| answers.requests().get(1).is_some_and(|(_, stdin)| !stdin.is_empty()), "missing script").await;
        let sent = answers.requests();
        assert!(String::from_utf8_lossy(&sent[1].1).contains(&format!("docker logs -f --tail 500 --timestamps -- '{ID}'")));
        let before = env.server.client_closes().len();
        drop(logs);
        until(|| env.server.client_closes().len() > before, "log channel still open").await;
        release();
        assert_eq!(pooled(&env.manager).transport.channel_count(), 0);
    }

    #[tokio::test]
    async fn run_validates_before_dial_and_redacts_errors() {
        let (env, answers) = server().await;
        let docker = env.manager.docker(env.id, Mode::NonInteractive);
        let mut spec = RunSpec {
            image: "alpine".into(),
            env: vec!["TOKEN=hidden\nvalue".into()],
            ..Default::default()
        };
        assert!(matches!(docker.run(spec.clone()).await, Err(DockerError::Run(RunError::Newline))));
        assert_eq!(env.server.accepted_connections(), 0);
        spec.env[0] = "TOKEN=it's $hidden".into();
        answers.push(READY);
        answers.later()(b"TOKEN=it's $hidden".to_vec(), 1);
        let err = docker.run(spec.clone()).await.unwrap_err();
        assert!(!format!("{err:?}").contains("hidden"));
        let sent = answers.requests();
        let script = std::str::from_utf8(&sent[1].1).unwrap();
        assert_eq!(sent[1].0, COMMAND.as_bytes());
        assert!(script.starts_with(&docker::run_preview(&spec)));
        assert!(!script.lines().next().unwrap().contains("hidden"));
        assert!(script.lines().any(|s| s == "TOKEN=it's $hidden"));
        assert_eq!(
            docker.exec_command(ID).await.unwrap(),
            format!("exec docker exec -it '{ID}' sh -c 'command -v bash >/dev/null && exec bash || exec sh'")
        );
    }

    #[tokio::test]
    async fn lists_operations_and_resource_management_share_the_probed_prefix() {
        let (env, answers) = server().await;
        let docker = env.manager.docker(env.id, Mode::NonInteractive);
        answers.later()(DENIED.to_vec(), 1);
        answers.push(READY);
        answers.push(r#"{"ID":"abc","Repository":"web","Tag":"v1","Size":"4MB"}"#);
        answers.push(r#"{"Id":"abc","Architecture":"amd64","Os":"linux"}"#);
        answers.push(r#"{"Name":"data","Driver":"local"}"#);
        answers.push(r#"{"Name":"data","CreatedAt":"today"}"#);
        answers.push(r#"{"ID":"abc","Name":"app","Driver":"bridge","Scope":"local"}"#);
        answers.push(r#"{"Id":"abc","IPAM":{"Config":[{"Gateway":"10.0.0.1"}]}}"#);
        let images = docker.images().await.unwrap();
        assert_eq!(images[0].tag, "v1");
        assert_eq!(images[0].architecture, "linux/amd64");
        assert_eq!(docker.volumes().await.unwrap()[0].name, "data");
        assert_eq!(docker.networks().await.unwrap()[0].name, "app");
        docker.remove_image("abc").await.unwrap();
        docker.prune_images().await.unwrap();
        docker.remove_volume("a'b").await.unwrap();
        docker.remove_network("abc").await.unwrap();
        let project = Project {
            name: "site".into(),
            status: "running(1)".into(),
            config_files: vec!["/web site/app.yaml".into()],
        };
        docker.compose(&project, ComposeAction::Restart).await.unwrap();
        answers.push("done");
        let mut pull = docker.pull("web:v2").await.unwrap();
        assert_eq!(event(&mut pull).await, StreamEvent::Stdout("done".into()));
        let sent = answers.requests();
        let commands: Vec<_> = sent[2..]
            .iter()
            .map(|(_, s)| std::str::from_utf8(s).unwrap().strip_prefix("sudo -n docker ").unwrap())
            .collect();
        assert_eq!(
            commands[6..],
            [
                "image rm -- 'abc'",
                "image prune -f",
                r"volume rm -- 'a'\''b'",
                "network rm -- 'abc'",
                "compose -p 'site' -f '/web site/app.yaml' restart",
                "pull -- 'web:v2'\n"
            ]
        );

        answers.push("cache");
        docker.create_volume("cache", "").await.unwrap();
        answers.push("app");
        docker.create_network("app", "", "10.0.0.0/8").await.unwrap();
        answers.push("{\"Type\":\"Containers\",\"Reclaimable\":\"10MB (10%)\"}\n{\"Type\":\"Build Cache\",\"Reclaimable\":\"0B (0%)\"}");
        answers.push("{\"ID\":\"a\",\"Size\":\"1MB\"}");
        assert_eq!(docker.prune_estimate().await.unwrap(), 11_000_000);
        answers.push("ok");
        docker.prune_system().await.unwrap();
        let sent = answers.requests();
        assert!(sent[2..].iter().all(|(_, s)| s.starts_with(b"sudo -n docker ")));
        assert_eq!(sent.last().unwrap().1, b"sudo -n docker system prune -f");
    }

    #[tokio::test]
    async fn stalled_stats_preserve_rows() {
        let (_env, answers, docker) = ready().await;

        answers.push(format!(
            "\n==> ps <==\n{{\"ID\":\"{ID}\",\"Names\":\"web\",\"Image\":\"web\",\"State\":\"running\",\"Status\":\"Up\"}}\n==> end <==\n"
        ));
        let release = answers.hold("");
        let rows = docker.refresh().await.unwrap().containers;
        assert_eq!(answers.requests().len(), 3);
        assert_eq!(rows[0].cpu, None);
        release();
    }

    #[tokio::test]
    async fn retry_reprobes_once_and_refresh_distinguishes_errors_from_empty_results() {
        let (env, answers) = server().await;
        let docker = env.manager.docker(env.id, Mode::NonInteractive);
        answers.later()(b"Cannot connect".to_vec(), 1);
        assert_eq!(docker.probe().await.unwrap(), ProbeResult::DaemonDown);
        assert_eq!(docker.probe().await.unwrap(), ProbeResult::DaemonDown);
        answers.push(READY);
        let (a, b) = tokio::join!(docker.retry_probe(), docker.retry_probe());
        assert!(a.is_ok() && b.is_ok());
        assert_eq!(answers.requests().len(), 2);
        assert_eq!(env.server.accepted_connections(), 1);

        answers.push("\n==> ps <==\n\n==> end <==\n");
        assert!(docker.refresh().await.is_ok());
        answers.later()(DENIED.to_vec(), 1);
        assert!(matches!(docker.refresh().await, Err(DockerError::Unavailable(ProbeResult::PermissionDenied))));
        answers.later()(b"Cannot connect to Docker daemon".to_vec(), 1);
        assert!(matches!(docker.refresh().await, Err(DockerError::Unavailable(ProbeResult::DaemonDown))));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unattended_docker_skips_agent_on_offline_connection() {
        use crate::connections::AuthRef;
        let (_tmp, vault) = crate::testing::vault();
        let info = vault.generate_ed25519("agent").unwrap();
        let key = vault.private_key(info.id).unwrap();
        let env = fixture(
            ServerConfig {
                authorized_keys: vec![key.public_key().clone()],
                ..Default::default()
            },
            false,
            fast(),
        )
        .await;
        let socket = env.home.path().join("agent");
        let agent = rokan_ssh_testkit::TestAgent::start(&socket, &[key]).await;
        {
            let v = env.vault.lock().unwrap();
            let mut d = draft_of(&v.get_connection(env.id).unwrap().unwrap());
            d.auth = vec![AuthRef::AgentPath(socket)];
            v.update_connection(env.id, d).unwrap();
        }
        let initial = agent.connections();
        let docker = env.manager.docker(env.id, Mode::Unattended);
        let result = docker.refresh().await;
        assert!(matches!(docker.logs_tail(ID, 10).await, Err(DockerError::Manager(ManagerError::Connect(_)))));
        assert_eq!(agent.connections(), initial);
        assert!(!env.server.methods_tried().contains(&"publickey"));
        assert!(matches!(result, Err(DockerError::Manager(ManagerError::Connect(_)))));
    }

    #[tokio::test]
    async fn logs_tail_uses_probe_and_returns_bounded_output_without_following() {
        let (env, answers) = server().await;
        let docker = env.manager.docker(env.id, Mode::Unattended);
        answers.later()(DENIED.to_vec(), 1);
        answers.push(READY);
        answers.push("short");
        assert_eq!(docker.logs_tail("a'b", 17).await.unwrap(), ("short".into(), false));
        let prefix = "x".repeat(OUTPUT_LIMIT - 1);
        answers.push(format!("{prefix}界"));
        let (text, truncated) = docker.logs_tail(ID, 3).await.unwrap();
        assert!(truncated && text == prefix);
        let sent = answers.requests();
        assert_eq!(sent.len(), 4);
        assert!(sent.iter().all(|(command, _)| command == COMMAND.as_bytes()));
        assert_eq!(
            sent[2].1,
            format!("sudo -n docker logs --tail 17 --timestamps -- {} 2>&1", quote("a'b")).as_bytes()
        );
    }
}
