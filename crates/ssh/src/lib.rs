//! SSH and SFTP interfaces. Normalize host names with ASCII case folding. Strip brackets only
//! around IPv6 literals so parsing is idempotent. Restore them for host-port authorities.
//!
//! Interaction uses zero-based hop indices ending at the target. Keep returned secrets in
//! Zeroizing buffers. See auth.rs for key exclusions, signature authorization and agent lookup.

pub mod auth;
pub mod channel;
pub mod forward;
mod handler;
pub mod known_hosts;
mod proxy;
mod relay;
pub mod sftp;
pub mod stream;
pub mod transport;
pub mod trust;

use std::fmt;
use std::future::Future;
use std::net::Ipv6Addr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use russh::keys::{PrivateKey, PublicKey};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::auth::{AuthError, KbdRequest};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait Interaction: Send + Sync {
    fn interactive(&self) -> bool;
    fn known_host_keys(&self, hop: usize, endpoint: &Endpoint) -> Vec<PublicKey>;
    fn verify_host_key<'a>(&'a self, hop: usize, endpoint: &'a Endpoint, key: &'a PublicKey) -> BoxFuture<'a, bool>;
    fn password<'a>(&'a self, hop: usize, endpoint: &'a Endpoint, user: &'a str) -> BoxFuture<'a, Result<Option<Zeroizing<String>>, AuthError>>;
    fn private_key<'a>(&'a self, hop: usize, key: Uuid) -> BoxFuture<'a, Result<Arc<PrivateKey>, AuthError>>;
    fn keyboard_interactive<'a>(&'a self, hop: usize, request: &'a KbdRequest) -> BoxFuture<'a, Result<Option<Vec<Zeroizing<String>>>, AuthError>>;
    fn proxy_password<'a>(&'a self) -> BoxFuture<'a, Result<Option<Zeroizing<String>>, AuthError>>;
    fn authorize_signature<'a>(&'a self, hop: usize) -> BoxFuture<'a, Result<(), AuthError>>;
    fn banner(&self, hop: usize, text: &str);
    fn ssh_auth_sock(&self) -> Option<PathBuf> {
        std::env::var_os("SSH_AUTH_SOCK").map(PathBuf::from)
    }
    fn excluded(&self, _key: &PublicKey) -> bool {
        false
    }
    fn authenticated(&self, _hop: usize, _kind: &auth::AuthKind) {}
    fn key_accepted(&self, _hop: usize, _key: &PublicKey, _partial: bool) {}
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidHost;

impl Endpoint {
    pub fn parse_host(host: &str) -> Result<String, InvalidHost> {
        let host = match host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
            Some(inner) if inner.parse::<Ipv6Addr>().is_ok() => inner,
            _ => host,
        };
        let forbidden = |c: char| c.is_whitespace() || c.is_control() || "/@?#\\\",[]".contains(c);
        if host.is_empty() || host.len() > 253 || host.contains(forbidden) {
            return Err(InvalidHost);
        }
        Ok(host.to_ascii_lowercase())
    }

    pub fn authority(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

impl fmt::Display for InvalidHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid host name")
    }
}

impl std::error::Error for InvalidHost {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_host_normalizes() {
        assert_eq!(Endpoint::parse_host("Host.Example"), Ok("host.example".to_owned()));
        assert_eq!(Endpoint::parse_host("[::1]"), Ok("::1".to_owned()));
        assert_eq!(Endpoint::parse_host(&"a".repeat(253)).map(|h| h.len()), Ok(253));
        for bad in [
            "",
            "[]",
            "a b",
            "a\tb",
            "a\r\nb",
            "x/y",
            "u@h",
            "a?b",
            "a#b",
            "a\\b",
            "a\"b",
            "a,b",
            "[[::1]]",
            "[host]",
            "[server:22]",
            "[a:b]",
            "[::1",
            "::1]",
            "a[b",
            &"a".repeat(254),
        ] {
            assert_eq!(Endpoint::parse_host(bad), Err(InvalidHost), "{bad:?}");
        }
        for host in ["[::1]", "::1", "Host.Example"] {
            let once = Endpoint::parse_host(host).unwrap();
            assert_eq!(Endpoint::parse_host(&once), Ok(once.clone()), "{host:?}");
        }
    }

    #[test]
    fn authority_brackets_ipv6() {
        let v6 = Endpoint {
            host: "::1".to_owned(),
            port: 2222,
        };
        let name = Endpoint {
            host: "host.example".to_owned(),
            port: 22,
        };
        assert_eq!(v6.authority(), "[::1]:2222");
        assert_eq!(name.authority(), "host.example:22");
    }
}
