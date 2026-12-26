//! Test-only SSH servers, proxies, relays and container fixtures. E2eEnv rejects non-loopback
//! jump addresses before tests can connect.

#[cfg(unix)]
mod agent;
mod relay;
mod server;
mod sftp;

use std::net::IpAddr;
use std::path::PathBuf;

use russh::keys::PublicKey;

#[cfg(unix)]
pub use agent::TestAgent;
pub use relay::{HttpProxy, HttpReply, HttpRequest, Relay, Socks5Proxy, SocksRequest, SocksTarget};
pub use russh::{MethodKind, Pty};
pub use server::{
    AgentOpen, Arrival, Attempt, ExecAnswers, KbdQuestion, Output, RawKexServer, ServerConfig, Solicited, TestServer, Unsolicited, ed25519_key,
    host_certificate, question, rsa_key,
};
pub use sftp::{SftpConfig, SftpControl};
#[cfg(unix)]
pub use sftp::{fifo, regroup};

#[derive(Debug, Clone)]
pub struct E2eEnv {
    pub host: String,
    pub port: u16,
    pub host_key: PublicKey,
    pub user_key: PathBuf,
    pub container: String,
    pub target_name: String,
    pub target_host_key: PublicKey,
}

impl E2eEnv {
    pub fn from_env() -> Option<E2eEnv> {
        let var = |name: &str| std::env::var(name).ok();
        let host = var("ROKAN_E2E_HOST")?;
        let loopback = host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
        assert!(loopback, "ROKAN_E2E_HOST must be a loopback address, got {host:?}");
        Some(E2eEnv {
            host,
            port: var("ROKAN_E2E_PORT")?.parse().ok()?,
            host_key: PublicKey::from_openssh(&var("ROKAN_E2E_HOST_KEY")?).ok()?,
            user_key: var("ROKAN_E2E_USER_KEY")?.into(),
            container: var("ROKAN_E2E_CONTAINER")?,
            target_name: var("ROKAN_E2E_TARGET_NAME")?,
            target_host_key: PublicKey::from_openssh(&var("ROKAN_E2E_TARGET_HOST_KEY")?).ok()?,
        })
    }
}
