//! What a Windows server needs beyond a plain exec. The transport's greeting tells the system (see
//! rokan_ssh::transport); the login shell is asked once per connection, before the first script.
//!
//! `echo %OS%$PSHOME` names the shell without a terminal: cmd expands the first half, PowerShell the second, and anything
//! else (Git Bash, WSL) neither. Only the last line counts, since a profile may print before it. No output at all is a
//! failure and is not remembered: every shell prints something.
//!
//! Scripts go through standard input to Windows PowerShell 5.1, started by one fixed command, so their length and
//! characters never meet a command line. They travel as base64, because $input decodes with the system code page. Do not
//! read them from [Console]::OpenStandardInput() instead: on the pipe of Windows' sshd such a read never returns once it
//! had to wait for data (seen with OpenSSH 9.5), so a slow line or a script over 64 KB hangs.
//! A line with a dot follows the script. Without it the connection broke on the way, and the command exits with 1 before
//! it runs anything.
//!
//! A login shell that is PowerShell turns every exit code into 1 unless told otherwise, hence its suffix; cmd would pass
//! that suffix on as an argument. Scripts written for /bin/sh are refused in refuse_sh before anything is sent.
//!
//! The greeting also corrects what is remembered of a host, in remember_system: the system saved with its hardware
//! decides what the app offers while the host is disconnected. Failing to write it never fails a connection.
//!
//! Old programs that print in the system code page instead of UTF-8 come out with replacement characters. Masking still
//! finds ASCII secret values in such output, but not other ones. A command has no terminal: after a disconnect, a
//! cancellation or a timeout it keeps running, as on Linux. -NoProfile covers only the PowerShell started here: when the
//! login shell is PowerShell, what its profile prints comes before the output of a command, like a .bashrc on Linux.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use rokan_collect::{Info, info};
use rokan_ssh::channel::{ChannelError, ChannelOwner};
use rokan_ssh::stream::StreamTarget;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;
use zeroize::Zeroizing;

use super::ManagerError;
use super::collect::DEADLINE;
use super::exec::OUTPUT_LIMIT;
use super::manager::Entry;
use crate::vault::open::{Vault, random_uuid};

const NAME_SHELL: &str = "echo %OS%$PSHOME";
const BOOT: &str = "$ProgressPreference='SilentlyContinue';$u=New-Object Text.UTF8Encoding $false;[Console]::OutputEncoding=$u;$OutputEncoding=$u;$t=@($input);if($t[-1] -cne '.'){exit 1};$s=$u.GetString([Convert]::FromBase64String($t[0]));$global:LASTEXITCODE=0;try{& ([scriptblock]::Create($s))}catch{[Console]::Error.WriteLine(($_|Out-String).Trim());exit 1};exit $LASTEXITCODE";
const UNSUPPORTED: &str = "not supported on Windows";
const NEEDS_AGENT: &str = "the Rokan agent is needed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginShell {
    Cmd,
    PowerShell,
    Other,
}

pub async fn login_shell(entry: &Entry) -> Result<LoginShell, ChannelError> {
    entry.shell.get_or_try_init(|| ask(entry)).await.copied()
}

async fn ask(entry: &Entry) -> Result<LoginShell, ChannelError> {
    let owner = ChannelOwner::Command(random_uuid().map_err(|_| ChannelError::Closed)?);
    let asking = async {
        let mut stream = entry.transport.open_stream(owner, StreamTarget::Exec(NAME_SHELL.to_owned())).await?;
        let _ = stream.shutdown().await;
        let mut output = Vec::new();
        let read = stream.take(OUTPUT_LIMIT as u64).read_to_end(&mut output).await;
        read.map_err(|_| ChannelError::TransportLost)?;
        if output.trim_ascii().is_empty() {
            return Err(ChannelError::Closed);
        }
        Ok(output)
    };
    let output = timeout(DEADLINE, asking).await.unwrap_or(Err(ChannelError::Timeout))?;
    let shell = named(&String::from_utf8_lossy(&output));
    log::debug!(target: "ssh.channel", "login shell={shell:?} conn={}", entry.connection);
    Ok(shell)
}

pub fn windows_info() -> Info {
    Info {
        os: "Windows".to_owned(),
        ..info("")
    }
}

pub(super) fn remember_system(vault: &Vault, entry: &Entry) {
    let (id, now) = (entry.connection, entry.transport.windows());
    let write = || match (vault.host_os(id)?.is_some_and(|os| os.starts_with("Windows")), now) {
        (false, true) => vault.save_host_info(id, Some(&entry.endpoint), &windows_info()).map(drop),
        (true, false) => vault.forget_host_info(id),
        _ => Ok(()),
    };
    if let Err(error) = write() {
        log::debug!(target: "ssh.channel", "system not remembered error={error:?} conn={id}");
    }
}

pub(super) fn unsupported() -> ManagerError {
    ManagerError::Channel(ChannelError::Rejected(UNSUPPORTED.to_owned()))
}

pub(super) fn needs_agent() -> ManagerError {
    ManagerError::Channel(ChannelError::Rejected(NEEDS_AGENT.to_owned()))
}

pub(super) fn powershell(shell: LoginShell) -> String {
    let units: Vec<u8> = BOOT.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let tail = if shell == LoginShell::PowerShell { "; exit $LASTEXITCODE" } else { "" };
    format!(
        "powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {}{tail}",
        STANDARD.encode(units)
    )
}

pub(super) fn ps_input(script: &str) -> Zeroizing<Vec<u8>> {
    Zeroizing::new((STANDARD.encode(script) + "\n.\n").into_bytes())
}

pub fn ps_quote(value: &str) -> Zeroizing<String> {
    let quotes = |c: &char| matches!(c, '\'' | '\u{2018}'..='\u{201b}');
    let mut quoted = Zeroizing::new(String::with_capacity(value.len() + 2 + 3 * value.chars().filter(quotes).count()));
    quoted.push('\'');
    for c in value.chars() {
        quoted.push(c);
        if quotes(&c) {
            quoted.push(c);
        }
    }
    quoted.push('\'');
    quoted
}

pub(super) fn refuse_sh(entry: &Entry) -> Result<(), ChannelError> {
    if entry.transport.windows() {
        return Err(ChannelError::Rejected(UNSUPPORTED.to_owned()));
    }
    Ok(())
}

impl ManagerError {
    pub fn is_unsupported(&self) -> bool {
        self.rejected(UNSUPPORTED)
    }

    pub fn needs_agent(&self) -> bool {
        self.rejected(NEEDS_AGENT)
    }

    fn rejected(&self, why: &str) -> bool {
        matches!(self, ManagerError::Channel(ChannelError::Rejected(reason)) if reason == why)
    }
}

fn named(output: &str) -> LoginShell {
    let last = output.lines().rfind(|line| !line.trim().is_empty()).unwrap_or_default();
    if last.contains("Windows_NT") {
        LoginShell::Cmd
    } else if last.to_ascii_lowercase().contains("powershell") {
        LoginShell::PowerShell
    } else {
        LoginShell::Other
    }
}

#[cfg(test)]
mod tests {
    use rokan_ssh::Endpoint;
    use rokan_ssh_testkit::{ExecAnswers, ServerConfig};
    use tokio::sync::watch;

    use super::*;
    use crate::connections::{SecretChange, WriteStatus};
    use crate::ssh::forward::tests::until;
    use crate::ssh::manager_tests::line;
    use crate::ssh::{AgentError, CommandEnd, DockerError, ExecSpec, Mode, Route};
    use crate::testing::{Fixture, draft_of, fast, fixture, windows};

    async fn server() -> (Fixture, ExecAnswers) {
        let answers = ExecAnswers::new();
        let config = windows(ServerConfig {
            exec_answers: Some(answers.clone()),
            ..ServerConfig::default()
        });
        (fixture(config, false, fast()).await, answers)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_login_shell_is_asked_once_per_connection() {
        let (env, answers) = server().await;
        for (n, (output, shell)) in [
            ("Windows_NT$PSHOME\r\n", LoginShell::Cmd),
            (
                "Welcome to Windows_NT\r\n%OS%C:\\Windows\\System32\\WindowsPowerShell\\v1.0\r\n\r\n",
                LoginShell::PowerShell,
            ),
            ("%OS%\n", LoginShell::Other),
        ]
        .into_iter()
        .enumerate()
        {
            let session = env.open().await;
            let entry = env.manager.held(line(&env.manager)).await.unwrap();
            answers.push(output);
            assert_eq!(login_shell(&entry).await.unwrap(), shell);
            assert_eq!(login_shell(&entry).await.unwrap(), shell);
            assert_eq!(answers.requests().len(), n + 1);
            assert_eq!(answers.requests()[n], (b"echo %OS%$PSHOME".to_vec(), Vec::new()));
            entry.transport.close();
            drop((session, entry));
            until(|| env.server.open_connections() == 0, "the connection stayed open").await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_login_shell_that_says_nothing_is_asked_again() {
        let (env, answers) = server().await;
        let _session = env.open().await;
        let entry = env.manager.held(line(&env.manager)).await.unwrap();
        for silence in ["", "\r\n"] {
            answers.push(silence);
            assert_eq!(login_shell(&entry).await, Err(ChannelError::Closed));
        }
        answers.push("Windows_NT$PSHOME\r\n");
        assert_eq!(login_shell(&entry).await, Ok(LoginShell::Cmd));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_address_of_this_computer_is_read_with_powershell() {
        let (env, answers) = server().await;
        let _session = env.open().await;
        answers.push("Windows_NT$PSHOME\r\n");
        answers.push("198.51.100.24 51234 10.0.0.2 22\r\n");
        let link = env.manager.ssh_link(line(&env.manager)).await.unwrap();
        assert_eq!((link.client.as_str(), link.port), ("198.51.100.24", 22));
        let expected = (powershell(LoginShell::Cmd).into_bytes(), ps_input("$env:SSH_CONNECTION").to_vec());
        assert_eq!(answers.requests()[1], expected);
    }

    #[test]
    fn the_bootstrap_command_is_exact() {
        for (shell, tail) in [(LoginShell::Cmd, ""), (LoginShell::PowerShell, "; exit $LASTEXITCODE"), (LoginShell::Other, "")] {
            let command = powershell(shell);
            assert!(command.len() < 8191);
            let encoded = command
                .strip_prefix("powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand ")
                .and_then(|rest| rest.strip_suffix(tail))
                .unwrap();
            let units: Vec<u16> = STANDARD
                .decode(encoded)
                .unwrap()
                .chunks(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            assert_eq!(String::from_utf16(&units).unwrap(), BOOT);
        }
    }

    #[test]
    fn every_powershell_quote_is_doubled() {
        for (value, quoted) in [
            ("", "''"),
            (
                "a'b\u{2018}c\u{2019}d\u{201a}e\u{201b}f",
                "'a''b\u{2018}\u{2018}c\u{2019}\u{2019}d\u{201a}\u{201a}e\u{201b}\u{201b}f'",
            ),
            ("$x `n\n\"", "'$x `n\n\"'"),
        ] {
            assert_eq!(ps_quote(value).as_str(), quoted);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_long_script_goes_through_stdin() {
        let (env, answers) = server().await;
        let script = format!("$x = '中文'\n{}\r\n$x", "é".repeat(60_000));
        answers.push("Windows_NT$PSHOME\r\n");
        answers.push("done");
        let (_stop, stopped) = watch::channel(false);
        let spec = ExecSpec {
            stopped,
            ..ExecSpec::stream(
                env.id,
                Route(env.manager.route(env.id).await.unwrap().key),
                Mode::Unattended,
                rokan_collect::COMMAND,
                "sh only".to_owned(),
            )
        };
        let mut started = false;
        let done = env.manager.exec_native(spec, script.clone().into(), &mut started, None).await.unwrap();
        assert_eq!((done.end, done.stdout), (CommandEnd::Exited(Some(0)), b"done".to_vec()));
        assert!(started);
        let requests = answers.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1].0, powershell(LoginShell::Cmd).as_bytes());
        assert!(STANDARD.decode(requests[1].1.strip_suffix(b"\n.\n").unwrap()).unwrap() == script.as_bytes());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_trial_names_windows_without_a_command() {
        let (env, _answers) = server().await;
        let profile = env.vault.lock().unwrap().get_connection(env.id).unwrap().unwrap();
        let (saved, draft) = (Some((profile.id, profile.edit_version)), draft_of(&profile));
        let report = env
            .manager
            .test_connection(uuid::Uuid::from_u128(9), saved, draft, SecretChange::Keep, SecretChange::Keep)
            .await
            .unwrap();
        assert_eq!(report.system, "Windows");
        assert!(env.server.commands().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sh_scripts_are_refused_on_windows() {
        let (env, answers) = server().await;
        let _session = env.open().await;
        let docker = env.manager.docker(env.id, Mode::Unattended).ps().await;
        assert!(matches!(&docker, Err(DockerError::Manager(error)) if error.is_unsupported()), "{docker:?}");
        let journal = env.manager.journal(env.id, Mode::Unattended, "a.service", 10).await.unwrap_err();
        assert!(journal.is_unsupported() && !journal.needs_agent(), "{journal:?}");
        let upload = env.manager.upload_file(line(&env.manager), b"plugin".as_slice().into()).await;
        assert!(matches!(upload, Err(AgentError::Unsupported)), "{upload:?}");
        let key = env.vault.lock().unwrap().generate_ed25519("k").unwrap().id;
        let deployed = env.manager.deploy_public_key(env.id, key).await.unwrap();
        assert_eq!(deployed.write, WriteStatus::Unsupported);
        env.set_options(|options| options.keep = true);
        assert_eq!(env.manager.kept_of(env.id).await.unwrap(), Some(Vec::new()));
        assert_eq!(answers.requests(), []);
        assert!(env.server.commands().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_last_system_follows_the_greeting() {
        let named = |os: &str| Info {
            os: os.into(),
            cores_logical: Some(4),
            ..info("")
        };
        for (config, before, after) in [
            (windows(ServerConfig::default()), None, Some(windows_info())),
            (windows(ServerConfig::default()), Some(named("Debian 13")), Some(windows_info())),
            (windows(ServerConfig::default()), Some(named("Windows 11 Pro")), Some(named("Windows 11 Pro"))),
            (ServerConfig::default(), Some(named("Windows 11 Pro")), None),
            (ServerConfig::default(), Some(named("Debian 13")), Some(named("Debian 13"))),
            (ServerConfig::default(), None, None),
        ] {
            let env = fixture(config, false, fast()).await;
            let endpoint = Endpoint {
                host: "127.0.0.1".into(),
                port: env.server.port(),
            };
            let saved = || env.vault.lock().unwrap().list_host_info().unwrap().remove(&env.id).map(|(info, _)| info);
            if let Some(info) = &before {
                env.vault.lock().unwrap().save_host_info(env.id, Some(&endpoint), info).unwrap().unwrap();
            }
            let _terminal = env.open().await;
            until(|| saved() == after, "the system was never remembered").await;
            let entry = env.manager.held(line(&env.manager)).await.unwrap();
            remember_system(&env.vault.lock().unwrap(), &entry);
            assert_eq!(saved(), after);
            env.manager.lock_vault();
            remember_system(&env.vault.lock().unwrap(), &entry);
        }
    }
}
