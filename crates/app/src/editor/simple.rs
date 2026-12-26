//! Parse the whole draft before writing any field. Invalid addresses only carry a reason,
//! never the input. Port range and required fields are checked when validating the form.

//! IPv6 recognition reads the address up to the first NUL, as inet_pton does.

use super::{AuthChoice, EditorField, EditorSnapshot};
use std::net::Ipv6Addr;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AuthKind {
    Password,
    Key,
    Agent,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn editor_auth_kind(auth: Vec<AuthChoice>) -> Option<AuthKind> {
    auth_kind(&auth)
}

fn auth_kind(auth: &[AuthChoice]) -> Option<AuthKind> {
    match auth {
        [AuthChoice::Password] => Some(AuthKind::Password),
        [AuthChoice::Key { .. }] => Some(AuthKind::Key),
        [AuthChoice::Agent] => Some(AuthKind::Agent),
        _ => None,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn editor_needs_advanced(snapshot: &EditorSnapshot) -> bool {
    (!snapshot.auth.is_empty() && auth_kind(&snapshot.auth).is_none())
        || !snapshot.jump.is_empty()
        || snapshot.proxy.is_some()
        || !snapshot.tags.is_empty()
        || !snapshot.notes.is_empty()
        || !snapshot.startup.is_empty()
        || snapshot.forward_agent
        || snapshot.shell_integration
        || snapshot.keep
        || snapshot.keepalive != "15"
        || snapshot.encoding != "UTF-8"
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum EditorSection {
    Basic,
    Auth,
    Network,
    Session,
    Forwards,
    HostKeys,
    Deployments,
    Notes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EditorPage {
    pub section: EditorSection,
    pub title: String,
    pub count: u32,
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EditorReveal {
    pub section: EditorSection,
    pub field: EditorField,
    pub advanced: bool,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn editor_reveal(fields: &[EditorField]) -> Option<EditorReveal> {
    use EditorField::*;
    let section = |field| {
        Some(match field {
            Form => return None,
            Name | Host | Port | User | Group | Tags => EditorSection::Basic,
            Auth => EditorSection::Auth,
            Jump | Proxy => EditorSection::Network,
            Keepalive | Encoding | Startup => EditorSection::Session,
            Notes => EditorSection::Notes,
        })
    };
    let (section, field) = fields
        .iter()
        .filter_map(|field| Some((section(*field)?, *field)))
        .min_by_key(|(section, _)| *section)?;
    Some(EditorReveal {
        section,
        field,
        advanced: fields.iter().any(|field| !matches!(field, Form | Name | Host | Port | User | Group | Auth)),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AddressIssue {
    Password,
    User,
    Host,
    Port,
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum EditorAddress {
    Parsed { user: Option<String>, host: String, port: Option<String> },
    Invalid { issue: AddressIssue },
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn split_address(text: String) -> EditorAddress {
    let text = Zeroizing::new(text);
    let rest = if text.get(..6).is_some_and(|prefix| prefix.eq_ignore_ascii_case("ssh://")) {
        &text[6..]
    } else {
        &text
    };
    let invalid = |issue| EditorAddress::Invalid { issue };
    let (user, rest) = match rest.rsplit_once('@') {
        Some((info, _)) if info.contains(':') => return invalid(AddressIssue::Password),
        Some((info, _)) if info.split('@').any(str::is_empty) => return invalid(AddressIssue::User),
        Some((info, rest)) => (Some(info.to_owned()), rest),
        None => (None, rest),
    };
    let (host, port) = if let Some(inner) = rest.strip_prefix('[') {
        let Some((host, tail)) = inner.split_once(']') else {
            return invalid(AddressIssue::Host);
        };
        if !is_ipv6(host) || !(tail.is_empty() || tail.starts_with(':')) {
            return invalid(AddressIssue::Host);
        }
        (host, tail.strip_prefix(':'))
    } else if is_ipv6(rest) {
        (rest, None)
    } else {
        match rest.split_once(':') {
            Some((_, port)) if port.contains(':') => return invalid(AddressIssue::Host),
            Some((host, port)) => (host, Some(port)),
            None => (rest, None),
        }
    };
    if port.is_some_and(|port| port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit())) {
        return invalid(AddressIssue::Port);
    }
    EditorAddress::Parsed {
        user,
        host: host.into(),
        port: port.map(String::from),
    }
}

fn is_ipv6(host: &str) -> bool {
    host.split_once('\0').map_or(host, |(prefix, _)| prefix).parse::<Ipv6Addr>().is_ok()
}
