//! The OpenSSH server that windows_setup.ps1 put on a Windows computer: who installed it, and taking it back.
//!
//! The same script is served as https://dl.rokan.dev/windows.ps1, where the user runs it. Its note in
//! C:\ProgramData\Rokan names the source; only administrators may write there, on the terms of the agent's own folder.
//! What the note says is only an offer to the user: the script reads it again and checks who may change it.
//!
//! A stopped server leaves its open sessions alone, so the exit code normally arrives, while new connections are refused
//! at once. Should the line be cut before that, the port is asked instead: only refusals count, since a computer that
//! is off or out of reach does not answer at all. It is only asked directly: behind a jump host or a proxy the port says
//! nothing about the server.

use std::io::ErrorKind;
use std::sync::Arc;
use std::time::Duration;

use rokan_ssh::Endpoint;
use rokan_ssh::channel::ChannelError;
use serde::Deserialize;
use tokio::net::TcpStream;
use tokio::time::{MissedTickBehavior, interval, timeout};

use super::agent::AgentError;
use super::collect::{DEADLINE, on_runtime};
use super::manager::Line;
use super::sftp::shared;
use super::windows::{login_shell, powershell, ps_input};
use super::{CommandLimit, ConnectionManager, ManagerError};

pub const WINDOWS_SETUP: &str = include_str!("windows_setup.ps1");
const NOTE: &str = "/C:/ProgramData/Rokan/ssh.json";
const NOTE_LIMIT: usize = 64 << 10;
const REMOVAL_WAIT: Duration = Duration::from_secs(600);
#[cfg(not(test))]
const STEP: Duration = Duration::from_secs(2);
#[cfg(test)]
const STEP: Duration = Duration::from_millis(50);
const ATTEMPTS: u32 = 15;
const REMOVED_AFTER: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpensshSource {
    Existing,
    Rokan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpensshRemoval {
    Removed,
    Failed,
    Unconfirmed,
}

#[derive(Deserialize)]
struct Note {
    source: String,
}

impl ConnectionManager {
    pub async fn openssh_source(self: &Arc<Self>, line: Line) -> Option<OpensshSource> {
        let manager = self.clone();
        let reading = async move {
            let entry = manager.held(line).await?;
            let read = async {
                let sftp = shared(&entry).await.ok()?;
                sftp.read_all(NOTE, NOTE_LIMIT).await.ok()
            };
            Ok::<_, ManagerError>(timeout(DEADLINE, read).await.ok().flatten())
        };
        let note: Note = serde_json::from_slice(&on_runtime(&self.runtime, reading).await.ok()??).ok()?;
        match note.source.as_str() {
            "existing" => Some(OpensshSource::Existing),
            "feature" | "package" | "service" => Some(OpensshSource::Rokan),
            _ => None,
        }
    }

    pub async fn remove_openssh(self: &Arc<Self>, line: Line) -> Result<OpensshRemoval, ManagerError> {
        let manager = self.clone();
        on_runtime(&self.runtime, async move {
            let entry = manager.held(line).await?;
            let conn = entry.connection;
            let route = manager.route(conn).await?;
            let direct = route.proxy.is_none() && route.hops.len() == 1;
            let command = powershell(login_shell(&entry).await.map_err(ManagerError::Channel)?);
            log::info!(target: "ssh.connect", "removing openssh conn={conn}");
            let ran = manager.agent_exec(line, &command, ps_input(&removal()), true, REMOVAL_WAIT).await;
            let removal = match ran {
                Ok((_, Some(0))) => OpensshRemoval::Removed,
                Ok((_, Some(_))) => OpensshRemoval::Failed,
                Ok((_, None)) | Err(AgentError::Manager(ManagerError::Channel(ChannelError::TransportLost | ChannelError::Closed))) => {
                    entry.transport.close();
                    let Endpoint { host, port } = &entry.endpoint;
                    match direct && refuses(|| TcpStream::connect((host.as_str(), *port))).await {
                        true => OpensshRemoval::Removed,
                        false => OpensshRemoval::Unconfirmed,
                    }
                }
                Err(AgentError::Manager(ManagerError::CommandLimit(CommandLimit::Deadline))) => OpensshRemoval::Unconfirmed,
                Err(AgentError::Manager(error)) => return Err(error),
                Err(error) => return Err(ManagerError::Channel(ChannelError::Rejected(format!("{error:?}")))),
            };
            if removal == OpensshRemoval::Removed {
                entry.transport.close();
            }
            log::info!(target: "ssh.connect", "openssh removal={removal:?} conn={conn}");
            Ok(removal)
        })
        .await
    }
}

fn removal() -> String {
    format!("& {{\n{WINDOWS_SETUP}\n}} -Remove\n")
}

async fn refuses<T, F: Future<Output = std::io::Result<T>>>(connect: impl Fn() -> F) -> bool {
    let mut ticks = interval(STEP);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut refused = 0;
    for _ in 0..ATTEMPTS {
        ticks.tick().await;
        refused = match timeout(STEP, connect()).await {
            Err(_) => return false,
            Ok(Err(error)) if error.kind() == ErrorKind::ConnectionRefused => refused + 1,
            Ok(_) => 0,
        };
        if refused == REMOVED_AFTER {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use rokan_collect::agent::WINDOWS_DATA_SDDL;
    use rokan_ssh::trust::preferred_host_key_algorithms;
    use rokan_ssh_testkit::{ServerConfig, SftpConfig};

    use super::*;
    use crate::ssh::agent::tests::{Answering, answering, arrived, bounded, sent, windows_host};
    use crate::testing::{draft_of, windows};

    type Removing = tokio::task::JoinHandle<Result<OpensshRemoval, ManagerError>>;

    async fn removing(a: &Answering) -> (Removing, impl FnOnce(Vec<u8>, u32) + use<>) {
        let n = a.answers.requests().len().max(1);
        let answer = a.answers.later();
        let (manager, line) = (a.env.manager.clone(), a.line);
        let running = tokio::spawn(async move { manager.remove_openssh(line).await });
        let (command, script) = arrived(&a.answers, n, |stdin| !sent(stdin).is_empty()).await;
        assert!(command.starts_with(b"powershell -NoProfile "));
        let script = String::from_utf8(sent(&script)).unwrap();
        assert!(script.contains(WINDOWS_SETUP) && script.ends_with("\n} -Remove\n"));
        (running, answer)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn removal_reads_the_exit_code() {
        for (code, expected) in [(0, OpensshRemoval::Removed), (1, OpensshRemoval::Failed)] {
            let home = tempfile::tempdir().unwrap();
            let a = windows_host(home.path(), ServerConfig::default()).await;
            let (running, answer) = removing(&a).await;
            answer(Vec::new(), code);
            assert_eq!(bounded(running).await.unwrap().unwrap(), expected);
            assert_eq!(a.env.manager.held(a.line).await.is_err(), expected == OpensshRemoval::Removed);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn removal_after_a_cut_line_probes_the_port() {
        for (closed, routed, expected) in [
            (true, false, OpensshRemoval::Removed),
            (false, false, OpensshRemoval::Unconfirmed),
            (true, true, OpensshRemoval::Unconfirmed),
        ] {
            let home = tempfile::tempdir().unwrap();
            let a = windows_host(home.path(), ServerConfig::default()).await;
            if routed {
                let vault = a.env.vault.lock().unwrap();
                let mut draft = draft_of(&vault.get_connection(a.env.id).unwrap().unwrap());
                let mut jump = draft.clone();
                jump.name = "jump".into();
                draft.jump = vec![vault.create_connection(jump).unwrap().id];
                vault.update_connection(a.env.id, draft).unwrap();
            }
            let (running, _answer) = removing(&a).await;
            a.env.server.disconnect_all("sshd stopped").await;
            let server = (!closed).then_some(a.env.server);
            assert_eq!(bounded(running).await.unwrap().unwrap(), expected, "closed {closed}, routed {routed}");
            drop(server);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn only_refusals_in_a_row_count_as_removed() {
        use ErrorKind::{ConnectionRefused as Refused, NetworkUnreachable as Unreachable, TimedOut as Silent};
        for (answers, expected) in [
            (vec![Refused; 3], true),
            (vec![Refused, Refused, Unreachable, Refused, Refused, Refused], true),
            (vec![Refused, Refused, Silent, Refused, Refused, Refused], false),
            (vec![Unreachable; 15], false),
        ] {
            let left = std::sync::Mutex::new(answers.clone().into_iter());
            let connect = || {
                let answer = left.lock().unwrap().next().unwrap();
                async move {
                    match answer {
                        Silent => std::future::pending().await,
                        kind => Err::<(), _>(kind.into()),
                    }
                }
            };
            assert_eq!(refuses(connect).await, expected, "{answers:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn source_of_a_foreign_note_is_unknown() {
        let root = tempfile::tempdir().unwrap();
        let sftp = SftpConfig {
            mount: Some("/C:/ProgramData/Rokan".into()),
            ..SftpConfig::new(root.path().to_owned())
        };
        let config = windows(ServerConfig {
            sftp: Some(sftp),
            ..ServerConfig::default()
        });
        let a = answering(config).await;
        let source = || bounded(a.env.manager.openssh_source(a.line));
        assert_eq!(source().await, None);
        let note = root.path().join("ssh.json");
        for (text, expected) in [
            (r#"{"source":  "feature", "keys": ["k"]}"#.to_owned(), Some(OpensshSource::Rokan)),
            (r#"{"source":  "package", "product": "{1}"}"#.to_owned(), Some(OpensshSource::Rokan)),
            (r#"{"source":  "service"}"#.to_owned(), Some(OpensshSource::Rokan)),
            (r#"{"source":  "existing"}"#.to_owned(), Some(OpensshSource::Existing)),
            (r#"{"source":  "other"}"#.to_owned(), None),
            ("source".to_owned(), None),
            (format!(r#"{{"source":  "feature", "keys": ["{}"]}}"#, "k".repeat(NOTE_LIMIT)), None),
        ] {
            std::fs::write(&note, &text).unwrap();
            assert_eq!(source().await, expected, "{}", &text[..text.len().min(40)]);
        }
    }

    #[test]
    fn the_script_has_no_bom_and_no_carriage_return() {
        assert!(!WINDOWS_SETUP.starts_with('\u{feff}'));
        for part in ["param(", "-Remove", WINDOWS_DATA_SDDL] {
            assert!(WINDOWS_SETUP.contains(part), "{part}");
        }
        assert!(!WINDOWS_SETUP.contains('\r'));
    }

    #[test]
    fn the_script_names_the_key_a_new_connection_gets() {
        let mut names: Vec<String> = Vec::new();
        for algorithm in preferred_host_key_algorithms(&[]) {
            let name = match algorithm.as_str() {
                name if name.starts_with("rsa-sha2-") => "'ssh-rsa'".to_owned(),
                name => format!("'{name}'"),
            };
            if !names.contains(&name) {
                names.push(name);
            }
        }
        assert!(WINDOWS_SETUP.contains(&format!("$order = {}\n", names.join(", "))), "{names:?}");
    }
}
