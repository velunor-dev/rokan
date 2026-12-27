//! Each operation opens its own stream on the still-trusted line. No retry after sending
//! a request, since even a lost response can mean that a write succeeded. During follows
//! the reader and heartbeat writer run concurrently so a tick cannot discard a partial frame.
//! `unsupported` is what an agent of the same protocol says to a request it does not know: the line works, so it counts
//! as `Invalid` and not as `Unavailable`.

use super::agent::Link;
use super::collect::{DEADLINE, on_runtime};
use super::windows::{login_shell, powershell, ps_input};
use super::{ConnectionManager, Line, ManagerError};
use rokan_collect::manage::{LoginMethod, ManageRequest, SshLink};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc::Sender;
use tokio::time::{sleep, timeout};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManageFault {
    NeedsUpdate,
    AppOutdated,
    Denied,
    Timeout,
    Busy,
    Unavailable,
    Invalid,
}

impl From<ManagerError> for ManageFault {
    fn from(_: ManagerError) -> Self {
        Self::Unavailable
    }
}

pub(super) fn transport(word: String) -> ManageFault {
    match word.as_str() {
        "timeout" => ManageFault::Timeout,
        "denied" => ManageFault::Denied,
        "busy" => ManageFault::Busy,
        "request" | "invalid" | "unsupported" => ManageFault::Invalid,
        _ => ManageFault::Unavailable,
    }
}

fn parse_ssh_link(text: &str, user: String, method: LoginMethod) -> Option<SshLink> {
    let port = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse::<u16>().ok())
            .flatten()
            .filter(|v| *v != 0)
    };
    let mut fields = text.split_ascii_whitespace();
    let client = fields.next()?.parse::<std::net::IpAddr>().ok()?;
    port(fields.next()?)?;
    fields.next()?.parse::<std::net::IpAddr>().ok()?;
    let port = port(fields.next()?)?;
    fields.next().is_none().then(|| SshLink {
        user,
        method,
        client: client.to_string(),
        port,
    })
}

impl ConnectionManager {
    pub async fn cert_modified(self: &Arc<Self>, line: Line, id: String) -> Option<u64> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let manager = self.clone();
        on_runtime(&self.runtime, async move {
            let entry = manager.held(line).await?;
            let read = async {
                let sftp = super::sftp::shared(&entry).await.ok()?;
                let meta = sftp.lstat(&format!("/etc/nginx/rokan/certs/{id}/fullchain.pem")).await.ok()?;
                (meta.kind == rokan_ssh::sftp::Kind::File).then_some(meta.modified).flatten()
            };
            timeout(DEADLINE, read).await.map_err(|_| ManageFault::Timeout)
        })
        .await
        .ok()?
    }

    pub async fn ssh_link(self: &Arc<Self>, line: Line) -> Option<SshLink> {
        let manager = self.clone();
        let (output, status) = on_runtime(&self.runtime, async move {
            let read = async {
                let entry = manager.held(line).await?;
                let (command, input) = if entry.transport.windows() {
                    let shell = login_shell(&entry).await.map_err(ManagerError::Channel)?;
                    (powershell(shell), ps_input("$env:SSH_CONNECTION"))
                } else {
                    (r#"printf '%s\n' "$SSH_CONNECTION""#.to_owned(), Default::default())
                };
                manager.agent_exec(line, &command, input, false, DEADLINE).await
            };
            timeout(DEADLINE, read).await.map_err(|_| super::agent::AgentError::Paused)?
        })
        .await
        .ok()?;
        if status != Some(0) {
            return None;
        }
        let entry = self.held(line).await.ok()?;
        parse_ssh_link(&output, entry.user.clone(), entry.method?)
    }

    pub async fn manage(self: &Arc<Self>, line: Line, request: ManageRequest, chunks: Option<Sender<Vec<u8>>>) -> Result<Vec<u8>, ManageFault> {
        let manager = self.clone();
        on_runtime(&self.runtime, async move {
            if matches!(request, ManageRequest::Heartbeat) || request.follows() != chunks.is_some() {
                return Err(ManageFault::Invalid);
            }
            let request = request.encode().map_err(|_| ManageFault::Invalid)?;
            let mut link = timeout(DEADLINE, async {
                let entry = manager.held(line).await?;
                let link = Link::open(&entry).await?;
                manager.held(line).await?;
                Ok::<_, ManageFault>(link)
            })
            .await
            .map_err(|_| ManageFault::Timeout)??;
            if let Some(tx) = chunks {
                timeout(DEADLINE, Link::send(&mut link.stream, request))
                    .await
                    .map_err(|_| ManageFault::Timeout)?
                    .map_err(|_| ManageFault::Unavailable)?;
                follow(link.stream, tx).await?;
                return Ok(Vec::new());
            }
            link.ask(request, Duration::from_secs(35))
                .await
                .map_err(|_| ManageFault::Unavailable)?
                .map_err(transport)
        })
        .await
    }
}

async fn follow(stream: impl AsyncRead + AsyncWrite + Unpin, tx: Sender<Vec<u8>>) -> Result<(), ManageFault> {
    let (mut read, mut write) = tokio::io::split(stream);
    let reader = async {
        loop {
            let body = Link::frame(&mut read).await.map_err(|_| ManageFault::Unavailable)?.map_err(transport)?;
            if body.is_empty() || tx.send(body).await.is_err() {
                return Ok(());
            }
        }
    };
    let writer = async {
        loop {
            sleep(Duration::from_secs(30)).await;
            let heartbeat = ManageRequest::Heartbeat.encode().map_err(|_| ManageFault::Invalid)?;
            timeout(DEADLINE, Link::send(&mut write, heartbeat))
                .await
                .map_err(|_| ManageFault::Timeout)?
                .map_err(|_| ManageFault::Unavailable)?;
        }
    };
    tokio::select! {
        result=reader=>result,
        result=writer=>result,
        _=tx.closed()=>Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn an_unknown_request_is_not_a_lost_line() {
        for (word, fault) in [
            ("unsupported", ManageFault::Invalid),
            ("invalid", ManageFault::Invalid),
            ("busy", ManageFault::Busy),
            ("anything", ManageFault::Unavailable),
        ] {
            assert_eq!(transport(word.into()), fault, "{word}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn follow_sends_heartbeat() {
        let (client, mut agent) = tokio::io::duplex(256);
        let (tx, mut rx) = tokio::sync::mpsc::channel(2);
        let task = tokio::spawn(follow(client, tx));
        agent.write_all(b"ok 6\nab").await.unwrap();
        let mut bytes = [0; b"manage.heartbeat 0\n".len()];
        for _ in 0..2 {
            let start = tokio::time::Instant::now();
            agent.read_exact(&mut bytes).await.unwrap();
            assert_eq!(start.elapsed(), Duration::from_secs(30));
            assert_eq!(&bytes, b"manage.heartbeat 0\n");
        }
        agent.write_all(b"cdefok 0\n").await.unwrap();
        assert_eq!(rx.recv().await.unwrap(), b"abcdef");
        task.await.unwrap().unwrap();
        assert_eq!(rx.recv().await, None);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn uploaded_certificate_time_respects_the_held_line_and_directory_permissions() {
        use crate::ssh::{Mode, manager_tests::line, sftp::tests::served};
        use rokan_ssh_testkit::SftpConfig;

        let (env, _root, _) = served(SftpConfig::new).await;
        let _session = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        let connected = line(&env.manager);
        assert_eq!(env.manager.cert_modified(connected, "../other".into()).await, None);
        assert_eq!(env.manager.cert_modified(connected, "3f9a61c2".into()).await, None);
        assert_eq!(env.server.subsystems(), ["sftp"]);
        env.manager.lock_vault();
        assert_eq!(env.manager.cert_modified(connected, "3f9a61c2".into()).await, None);
        assert_eq!(env.server.subsystems(), ["sftp"]);
    }

    #[test]
    fn ssh_link_parses_ipv6() {
        for (value, client, port) in [
            ("2001:db8::5 51234 2001:db8::1 22", "2001:db8::5", 22),
            ("::ffff:198.51.100.24 51234 ::ffff:10.0.0.2 2222", "::ffff:198.51.100.24", 2222),
        ] {
            let link = parse_ssh_link(value, "alice".into(), LoginMethod::Password).unwrap();
            assert_eq!((link.client.as_str(), link.port), (client, port));
        }
        for bad in [
            "",
            "1.2.3.4 123 22",
            "bad 123 ::1 22",
            "::1 0 ::1 22",
            "::1 +1 ::1 22",
            "::1 123 bad 22",
            "::1 123 ::1 65536",
            "::1 123 ::1 0",
            "::1 123 ::1 22 extra",
        ] {
            assert!(parse_ssh_link(bad, "alice".into(), LoginMethod::Password).is_none(), "{bad}");
        }
    }
}
