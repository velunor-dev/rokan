//! Pin both attempts to the same route and share one deadline. Only diagnostic output can
//! trigger sudo: successful journal entries can themselves contain permission errors.
//! Service snapshots need complete sections. A journal can return a truncated UTF-8 prefix.
//! Never put remote output in an error, since it may contain log data.
//! On Windows the agent lists the services, with systemd's words for their states and nothing in `load`.
//! A line that fails there is looked at once more, since only a missing agent is worth saying that one is needed.

use std::sync::Arc;
use std::time::Duration;

use rokan_collect::C_MESSAGES;
use rokan_collect::manage::{ManageReply, ManageRequest, Scope};
use rokan_collect::systemd::{journal_script, services, services_script};
use rokan_ssh::channel::ChannelOwner;
use tokio::time::timeout;
use uuid::Uuid;

use super::agent::Link;
use super::collect::on_runtime;
use super::exec::{OUTPUT_LIMIT, log_text};
use super::windows::needs_agent;
use super::{ChannelError, CommandEnd, CommandLimit, ConnectionManager, ExecSpec, Line, ManageFault, ManagerError, Mode, Route, Service};

impl ConnectionManager {
    pub async fn services(self: &Arc<Self>, connection: Uuid, mode: Mode) -> Result<Vec<Service>, ManagerError> {
        let (output, truncated) = match self.systemd(connection, mode, "systemctl", services_script()).await {
            Err(error) if error.is_unsupported() => return self.agent_services(connection, mode).await,
            listed => listed?,
        };
        if truncated {
            return Err(ManagerError::CommandLimit(CommandLimit::Output));
        }
        Ok(services(&output))
    }

    async fn agent_services(self: &Arc<Self>, connection: Uuid, mode: Mode) -> Result<Vec<Service>, ManagerError> {
        let attached = self
            .attach(connection, None, mode, move |entry| async move {
                entry.transport.hold(ChannelOwner::Command(connection))
            })
            .await?;
        let request = ManageRequest::ServiceList { scope: Scope::System };
        let listed = self.manage(Line(attached.entry.id), request, None).await;
        if listed == Err(ManageFault::Unavailable) {
            let absent = async move { Ok::<_, ManagerError>(matches!(Link::if_present(&attached.entry).await, Ok(None))) };
            return Err(if on_runtime(&self.runtime, absent).await? {
                needs_agent()
            } else {
                rejected("agent unavailable")
            });
        }
        let body = listed.map_err(|fault| match fault {
            ManageFault::NeedsUpdate | ManageFault::Denied => needs_agent(),
            ManageFault::Timeout => ManagerError::CommandLimit(CommandLimit::Deadline),
            _ => rejected("agent refused"),
        })?;
        let services = match ManageReply::<Vec<rokan_collect::manage::Service>>::decode(&body) {
            Ok(ManageReply::Data { truncated: true, .. }) => return Err(ManagerError::CommandLimit(CommandLimit::Output)),
            Ok(ManageReply::Data { data, .. }) => data,
            Ok(ManageReply::Error(_)) => return Err(rejected("agent refused")),
            Err(_) => return Err(rejected("invalid service list")),
        };
        let row = |service: rokan_collect::manage::Service| Service {
            unit: service.unit,
            load: String::new(),
            active: service.active,
            sub: service.sub,
            description: service.description,
        };
        Ok(services.into_iter().map(row).collect())
    }

    pub async fn journal(self: &Arc<Self>, connection: Uuid, mode: Mode, unit: &str, lines: u32) -> Result<(String, bool), ManagerError> {
        let script = journal_script(unit, lines).map_err(|_| rejected("invalid service unit"))?;
        self.systemd(connection, mode, "journalctl", script).await
    }

    async fn systemd(self: &Arc<Self>, connection: Uuid, mode: Mode, command: &'static str, script: String) -> Result<(String, bool), ManagerError> {
        let manager = self.clone();
        on_runtime(&self.runtime, async move {
            let run = async {
                manager.ensure_unlocked()?;
                let route = Route(manager.route(connection).await?.key);
                for sudo in [false, true] {
                    let prefix = if sudo { "sudo -n " } else { "" };
                    let script = script.replacen(command, &format!("{C_MESSAGES}{prefix}{command}"), 1);
                    let result = manager
                        .exec(ExecSpec {
                            connection,
                            route: route.clone(),
                            mode,
                            script,
                            stdin_tail: None,
                            timeout: None,
                            stdout_limit: OUTPUT_LIMIT,
                            stderr_limit: OUTPUT_LIMIT,
                            follow: false,
                            stopped: manager.lock_changes(),
                        })
                        .await?;
                    let success = match result.end {
                        CommandEnd::Exited(code) => code == Some(0),
                        CommandEnd::TimedOut => return Err(ManagerError::CommandLimit(CommandLimit::Deadline)),
                        CommandEnd::Stopped => return Err(ManagerError::Locked),
                    };
                    let truncated = result.stdout_truncated || result.stderr_truncated;
                    let stdout = log_text(&result.stdout, result.stdout_truncated);
                    if denied(&String::from_utf8_lossy(&result.stderr)) || (!success && denied(&stdout)) {
                        continue;
                    }
                    if success {
                        return Ok((stdout, truncated));
                    }
                    return Err(rejected(if sudo { "permission denied" } else { "systemd command failed" }));
                }
                Err(rejected("permission denied"))
            };
            timeout(Duration::from_secs(60), run)
                .await
                .map_err(|_| ManagerError::CommandLimit(CommandLimit::Deadline))?
        })
        .await
    }
}

fn rejected(message: &str) -> ManagerError {
    ManagerError::Channel(ChannelError::Rejected(message.into()))
}

fn denied(message: &str) -> bool {
    let error = message.to_ascii_lowercase();
    [
        "permission denied",
        "access denied",
        "insufficient permissions",
        "not seeing messages from other users",
        "a password is required",
    ]
    .iter()
    .any(|phrase| error.contains(phrase))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Fixture, fast, fixture};
    use rokan_collect::COMMAND;
    use rokan_ssh_testkit::{ExecAnswers, ServerConfig};

    async fn server() -> (Fixture, ExecAnswers) {
        let answers = ExecAnswers::new();
        let config = ServerConfig {
            exec_answers: Some(answers.clone()),
            ..Default::default()
        };
        (fixture(config, false, fast()).await, answers)
    }

    #[tokio::test]
    async fn systemd_permission_denied_detected_with_chinese_locale() {
        let (env, answers) = server().await;
        let read = || env.manager.journal(env.id, Mode::Unattended, "sshd.service", 12);
        assert!(env.manager.journal(env.id, Mode::Unattended, "--all.service", 12).await.is_err());
        assert_eq!(env.server.accepted_connections(), 0);

        let log = "2026-12-10T23:41:12+0000 host sshd[438]: Permission denied\n";
        answers.push(log);
        assert_eq!(read().await.unwrap(), (log.into(), false));
        answers.later()(b"Failed to open journal: Permission denied".to_vec(), 1);
        answers.push(log);
        assert_eq!(read().await.unwrap(), (log.into(), false));
        let script = "journalctl -u 'sshd.service' -n '12' --no-pager -o short-iso";
        let requests = answers.requests();
        assert_eq!(requests.len(), 3);
        assert!(requests.iter().all(|(command, _)| command == COMMAND.as_bytes()));
        assert_eq!(requests[0].1, format!("LC_MESSAGES=C {script}").as_bytes());
        assert_eq!(requests[1].1, requests[0].1);
        assert_eq!(requests[2].1, format!("LC_MESSAGES=C sudo -n {script}").as_bytes());

        answers.later()(b"No journal files were opened due to insufficient permissions.".to_vec(), 1);
        answers.later()(b"sudo: a password is required".to_vec(), 1);
        assert!(matches!(read().await, Err(ManagerError::Channel(ChannelError::Rejected(message))) if message == "permission denied"));
        answers.later()(b"journalctl: command not found".to_vec(), 127);
        assert!(read().await.is_err());
        assert_eq!(answers.requests().len(), 6);
    }

    #[tokio::test]
    async fn services_use_sectioned_output_and_retry_permission_errors() {
        let (env, answers) = server().await;
        answers.later()(b"Failed to connect to bus: Access denied".to_vec(), 1);
        answers.push("==> services <==\nsshd.service loaded active running OpenSSH server daemon\n==> version <==\nsystemd 219\n==> end <==\n");
        let rows = env.manager.services(env.id, Mode::Unattended).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].unit, "sshd.service");
        let requests = answers.requests();
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|(command, _)| command == COMMAND.as_bytes()));
        let script = std::str::from_utf8(&requests[0].1).unwrap();
        let command = "systemctl list-units --type=service --all --no-legend --no-pager --plain";
        assert!(script.find(&format!("LC_MESSAGES=C {command}")).unwrap() < script.find("systemctl --version").unwrap());
        assert!(!script.contains("sudo"));
        assert!(
            std::str::from_utf8(&requests[1].1)
                .unwrap()
                .contains(&format!("LC_MESSAGES=C sudo -n {command}"))
        );
    }
    #[tokio::test]
    async fn journal_keeps_complete_utf8_prefix_on_truncation() {
        let (env, answers) = server().await;
        let prefix = "x".repeat(OUTPUT_LIMIT - 1);
        answers.push(format!("{prefix}界"));
        let (text, truncated) = env.manager.journal(env.id, Mode::Unattended, "sshd.service", 5000).await.unwrap();
        assert!(truncated);
        assert_eq!(text.len(), prefix.len());
        assert!(text == prefix);
        answers.push(vec![b'x'; OUTPUT_LIMIT + 1]);
        assert!(matches!(
            env.manager.services(env.id, Mode::Unattended).await,
            Err(ManagerError::CommandLimit(CommandLimit::Output))
        ));
    }
}
