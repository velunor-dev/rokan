//! Reading the line the setup command ends with, `user@address:port SHA256:fingerprint`, out of whatever was pasted:
//! output of the script before it, a prompt after it, and line breaks a terminal put into it.
//!
//! The script leaves an empty line before that line. So up to four lines from an empty line to the fingerprint are
//! one folded line. Otherwise the text above can be anything, and a line above only joins while there is no `@` yet.
//! What Windows allows in no user name, and what no address contains, shows that something else was taken in.

use crate::editor::{EditorAddress, split_address};
use crate::forwards::parse_port;
use rokan_core::ssh::Endpoint;
use std::fmt;

const FINGERPRINT: &str = "SHA256:";
const DIGITS: usize = 43;
const LINES: usize = 4;
const NOT_IN_USER: &str = "@\"/[]:;|=,+*?<>：，。";

#[derive(Clone, PartialEq, Eq)]
pub(super) struct SetupInfo {
    pub(super) user: String,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) fingerprint: String,
}

impl SetupInfo {
    pub(super) fn address(&self) -> String {
        Endpoint {
            host: self.host.clone(),
            port: self.port,
        }
        .authority()
    }
}

impl fmt::Display for SetupInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{} {}", self.user, self.address(), self.fingerprint)
    }
}

pub(super) fn setup_info(text: &str) -> Option<SetupInfo> {
    let (before, after) = text.rsplit_once(FINGERPRINT)?;
    let line = login(before.trim_end())?;
    let (user, address) = line.rsplit_once('@')?;
    let user = user.trim();
    if user.is_empty() || user.contains(|c: char| c.is_control() || NOT_IN_USER.contains(c)) || user.matches('\\').count() > 1 {
        return None;
    }
    let address: String = address.split_whitespace().collect();
    if address.contains(|c| matches!(c, '\u{ff00}'..='\u{ffef}')) || !address.starts_with('[') && address.matches(':').count() > 1 {
        return None;
    }
    let EditorAddress::Parsed { user: None, host, port } = split_address(address) else {
        return None;
    };
    Some(SetupInfo {
        user: user.into(),
        host: Endpoint::parse_host(&host).ok()?,
        port: port.map_or(Some(22), |port| parse_port(&port))?,
        fingerprint: format!("{FINGERPRINT}{}", digits(after)?),
    })
}

fn digits(text: &str) -> Option<String> {
    let mut rest = text.chars();
    let found: String = rest.by_ref().filter(|c| !c.is_whitespace()).take(DIGITS).collect();
    let whole = found.len() == DIGITS && found.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'));
    (whole && rest.next().is_none_or(char::is_whitespace)).then_some(found)
}

fn login(before: &str) -> Option<String> {
    let lines: Vec<&str> = before.lines().collect();
    let above = lines.iter().rposition(|line| line.trim().is_empty());
    let own = &lines[above.map_or(0, |at| at + 1)..];
    if above.is_some() && own.len() <= LINES {
        return Some(own.concat());
    }
    (1..=own.len().min(LINES))
        .map(|n| own[own.len() - n..].concat())
        .find(|joined| joined.contains('@'))
}
