//! Connection profiles, password references and deployments.
//!
//! A transport revision invalidates pooled routes. Password changes leave
//! it intact but advance the editor's edit_version, as do profile writes (not touches).
//! Use save_connection for atomic version checks and secret changes. Keep must clear a
//! password when its login endpoint or user changes, or its proxy changes. Passwords
//! stay in the vault, outside profiles and errors. Existing key references can dangle
//! after reset so the editor must allow repair without accepting new dangling ids.
//!
//! Import validates the final jump graph itself. Even intermediate target changes
//! (host, port, user, auth or jumps) must pause covering access keys in the same
//! transaction. Traverse reverse jumps with cycle detection despite the final one-level
//! limit. Proxy, trust and transport option changes alone do not pause access keys.
//!
//! Deployment updates compare the last write and verification states and require no
//! revocation. Revocation also matches the line and prior revoke state, propagating
//! success to duplicate lines on the same connection and account. Commit verification
//! and any promotion together against every pinned revision.
//! Unknown JSON options are lost on rewrite.
//!
//! `host_key` is the fingerprint the target has to present the first time ("SHA256:" and 43 characters), `install_agent`
//! asks for the agent once the host is connected. Both are used up by the first connection and are not part of the
//! transport: the route of a connection stays valid when they go. A line can outlive an edit that names another computer,
//! so an install counts only for a line that reached what is saved now.
//! shortcut: `known_hosts` and agent socket paths must be valid UTF-8 (anything else is `Invalid`),
//! upgrade to an `OsString` encoding when a user hits a non-UTF-8 path or when Windows paths need it.

use std::collections::HashSet;
use std::fmt;
use std::path::PathBuf;

use rokan_import::Incomplete;
use rokan_ssh::Endpoint;
use rokan_ssh::transport::ProxyKind;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::groups::group_exists;
use crate::keys::key_exists;
use crate::store::StoreError;
use crate::vault::envelope::EnvelopeError;
use crate::vault::open::{Vault, VaultError, random_uuid};
use crate::vault::secrets::{FIELD_PASSWORD, FIELD_PROXY_PASSWORD, RECORD_CONNECTION};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionProfile {
    pub id: Uuid,
    pub revision: u64,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: Vec<AuthRef>,
    pub jump: Vec<Uuid>,
    pub proxy: Option<ProxyConfig>,
    pub known_hosts: Option<Vec<PathBuf>>,
    pub group: Option<Uuid>,
    pub notes: String,
    pub incomplete: Vec<Incomplete>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub last_used_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub edit_version: u64,
    pub options: ConnectionOptions,
}

/// The account and the computer at the end of an open line.
#[derive(Clone)]
pub struct Reached {
    pub user: String,
    pub endpoint: Endpoint,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionDraft {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: Vec<AuthRef>,
    pub jump: Vec<Uuid>,
    pub proxy: Option<ProxyConfig>,
    pub known_hosts: Option<Vec<PathBuf>>,
    pub group: Option<Uuid>,
    pub notes: String,
    pub incomplete: Vec<Incomplete>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub options: ConnectionOptions,
}

pub const ENCODINGS: [&str; 7] = ["UTF-8", "gb18030", "Big5", "Shift_JIS", "EUC-JP", "EUC-KR", "windows-1252"];
pub const KEEPALIVE_MAX: u16 = 3600;
pub const STARTUP_LIMIT: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionOptions {
    pub keepalive: u16,
    pub startup: String,
    pub encoding: String,
    pub forward_agent: bool,
    pub shell_integration: bool,
    pub keep: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_key: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub install_agent: bool,
}

impl Default for ConnectionOptions {
    fn default() -> Self {
        ConnectionOptions {
            keepalive: 15,
            startup: String::new(),
            encoding: ENCODINGS[0].to_owned(),
            forward_agent: false,
            shell_integration: false,
            keep: false,
            host_key: None,
            install_agent: false,
        }
    }
}

pub enum SecretChange {
    Keep,
    Clear,
    Set(Zeroizing<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthRef {
    Password,
    Key(Uuid),
    Agent,
    AgentPath(PathBuf),
    KeyboardInteractive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyConfig {
    #[serde(with = "ProxyKindDef")]
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "ProxyKind")]
enum ProxyKindDef {
    Socks5,
    Http,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deployment {
    pub id: Uuid,
    pub connection: Uuid,
    pub key: Uuid,
    pub fingerprint: String,
    pub target: Endpoint,
    pub user: String,
    pub revision: u64,
    pub write: WriteStatus,
    pub verify: VerifyStatus,
    pub updated_at: i64,
    pub line: Option<String>,
    pub revoke: Option<RevokeStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WriteStatus {
    Pending,
    Written,
    AlreadyPresent,
    AlreadyPresentRestricted,
    Unsupported,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VerifyStatus {
    NotRun,
    Verified,
    VerifiedSecondFactor,
    Rejected,
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RevokeStatus {
    Sent,
    Revoked { found: Found, manual: bool, server: ServerCheck },
    Kept(KeptReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Found {
    Line,
    NoLine,
    NoFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerCheck {
    Unchecked,
    Refused,
    StillAccepted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeptReason {
    Ambiguous,
    Changed,
    Denied,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionField {
    Host,
    Port,
    User,
    Auth,
    Jump,
    Proxy,
    ProxyHost,
    ProxyPort,
    ProxyUser,
    KnownHosts,
    Tags,
    Group,
    Keepalive,
    Encoding,
    Startup,
    Options,
    Incomplete,
    Bind,
    TargetHost,
    TargetPort,
    HostKey,
    Key,
    WriteStatus,
    VerifyStatus,
    RevokeStatus,
}

impl ConnectionField {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Port => "port",
            Self::User => "user",
            Self::Auth => "auth",
            Self::Jump => "jump",
            Self::Proxy => "proxy",
            Self::ProxyHost => "proxy host",
            Self::ProxyPort => "proxy port",
            Self::ProxyUser => "proxy user",
            Self::KnownHosts => "known_hosts",
            Self::Tags => "tags",
            Self::Group => "group",
            Self::Keepalive => "keepalive",
            Self::Encoding => "encoding",
            Self::Startup => "startup",
            Self::Options => "options",
            Self::Incomplete => "incomplete",
            Self::Bind => "bind",
            Self::TargetHost => "target host",
            Self::TargetPort => "target port",
            Self::HostKey => "host key",
            Self::Key => "key",
            Self::WriteStatus => "write status",
            Self::VerifyStatus => "verify status",
            Self::RevokeStatus => "revoke status",
        }
    }
}

#[derive(Debug)]
pub enum ConnectionError {
    NotFound,
    InUse { by: Vec<Uuid> },
    JumpCycle,
    NestedJump,
    Incomplete { connection: Uuid },
    Invalid(ConnectionField),
    RouteChanged,
    DeploymentChanged,
    Changed,
    Vault(VaultError),
}

const SELECT_PROFILE: &str = "SELECT id, revision, name, host, port, user, auth, jump, proxy, known_hosts, group_id, notes, incomplete,
     tags, favorite, last_used_at, created_at, updated_at, edit_version, options FROM connections";
const SELECT_DEPLOYMENT: &str = "SELECT id, connection, key, fingerprint, target_host, target_port, user, revision, write, verify, updated_at,
     line, revoke FROM key_deployments";

impl Vault {
    pub fn create_connection(&self, draft: ConnectionDraft) -> Result<ConnectionProfile, ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let draft = validate_in(&tx, None, draft)?;
        let profile = write_unvalidated(&tx, random_uuid()?, draft, None)?;
        tx.commit()?;
        Ok(profile)
    }

    pub(crate) fn move_ssh_port(&self, id: Uuid, revision: u64, port: u16, key: Option<&ssh_key::PublicKey>) -> Result<(), ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let old = load(&tx, id)?.ok_or(ConnectionError::NotFound)?;
        if old.revision != revision {
            return Err(ConnectionError::Changed);
        }
        let mut draft = draft_of(old.clone());
        draft.port = port;
        let draft = validate_in(&tx, Some(&old), draft)?;
        if let Some(key) = key {
            crate::trust_store::insert_host_key(&tx, &draft.host, port, key)?;
        }
        write_unvalidated(&tx, id, draft, Some(&old))?;
        tx.commit()?;
        Ok(())
    }

    pub fn update_connection(&self, id: Uuid, draft: ConnectionDraft) -> Result<ConnectionProfile, ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let old = load(&tx, id)?.ok_or(ConnectionError::NotFound)?;
        let draft = validate_in(&tx, Some(&old), draft)?;
        let profile = write_unvalidated(&tx, id, draft, Some(&old))?;
        tx.commit()?;
        Ok(profile)
    }

    pub fn save_connection(
        &self,
        id: Option<Uuid>,
        draft: ConnectionDraft,
        expected_version: Option<u64>,
        password: SecretChange,
        proxy_password: SecretChange,
    ) -> Result<ConnectionProfile, ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let old = match id {
            Some(id) => {
                let old = load(&tx, id)?.ok_or(ConnectionError::NotFound)?;
                if Some(old.edit_version) != expected_version {
                    return Err(ConnectionError::Changed);
                }
                Some(old)
            }
            None => None,
        };
        let draft = validate_in(&tx, old.as_ref(), draft)?;
        let (password, proxy_password) = match &old {
            Some(old) => (
                retarget(password, (&old.host, old.port, &old.user) != (&draft.host, draft.port, &draft.user)),
                retarget(proxy_password, old.proxy != draft.proxy),
            ),
            None => (password, proxy_password),
        };
        let id = match id {
            Some(id) => id,
            None => random_uuid()?,
        };
        let profile = write_unvalidated(&tx, id, draft, old.as_ref())?;
        for (field, change) in [(FIELD_PASSWORD, password), (FIELD_PROXY_PASSWORD, proxy_password)] {
            match change {
                SecretChange::Keep => {}
                SecretChange::Clear => self.delete_secret(RECORD_CONNECTION, &id.to_string(), field)?,
                SecretChange::Set(value) => self.put_secret(RECORD_CONNECTION, &id.to_string(), field, value.as_bytes())?,
            }
        }
        tx.commit()?;
        Ok(profile)
    }

    pub fn touch_connection(&self, id: Uuid, at: i64) -> Result<(), ConnectionError> {
        let touched = self
            .active_store()?
            .conn
            .execute("UPDATE connections SET last_used_at = ?2 WHERE id = ?1", params![id.to_string(), at])?;
        if touched == 0 {
            return Err(ConnectionError::NotFound);
        }
        Ok(())
    }

    pub fn clear_expected_host_key(&self, id: Uuid, fingerprint: &str) -> Result<bool, ConnectionError> {
        self.change_options(id, |options| options.host_key.take_if(|expected| expected == fingerprint).is_some())
    }

    /// Whether the agent is still to be installed and `reached` is the computer that `id` names now.
    pub fn wants_agent_install(&self, id: Uuid, reached: &Reached) -> Result<bool, ConnectionError> {
        let saved = self.get_connection(id)?.ok_or(ConnectionError::NotFound)?;
        Ok(saved.options.install_agent
            && (&saved.user, &saved.host, saved.port) == (&reached.user, &reached.endpoint.host, reached.endpoint.port)
            && saved.options.host_key.is_none_or(|expected| expected == reached.fingerprint))
    }

    pub fn take_agent_install(&self, id: Uuid, reached: &Reached) -> Result<bool, ConnectionError> {
        Ok(self.wants_agent_install(id, reached)? && self.change_options(id, |options| std::mem::take(&mut options.install_agent))?)
    }

    fn change_options(&self, id: Uuid, change: impl FnOnce(&mut ConnectionOptions) -> bool) -> Result<bool, ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let old = load(&tx, id)?.ok_or(ConnectionError::NotFound)?;
        let mut draft = draft_of(old.clone());
        if !change(&mut draft.options) {
            return Ok(false);
        }
        write_unvalidated(&tx, id, draft, Some(&old))?;
        tx.commit()?;
        Ok(true)
    }

    pub fn get_connection(&self, id: Uuid) -> Result<Option<ConnectionProfile>, ConnectionError> {
        Ok(load(&self.active_store()?.conn, id)?)
    }

    pub fn list_connections(&self) -> Result<Vec<ConnectionProfile>, ConnectionError> {
        Ok(list(&self.active_store()?.conn)?)
    }

    pub fn delete_connection(&self, id: Uuid) -> Result<(), ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let by = jump_users(&tx, id)?;
        if !by.is_empty() {
            return Err(ConnectionError::InUse { by });
        }
        self.unlink_costs(&tx, id)?;
        let id = id.to_string();
        if tx.execute("DELETE FROM connections WHERE id = ?1", [&id])? == 0 {
            return Err(ConnectionError::NotFound);
        }
        tx.execute("DELETE FROM secrets WHERE record_type = ?1 AND record_id = ?2", params![RECORD_CONNECTION, id])?;
        tx.execute("DELETE FROM key_deployments WHERE connection = ?1", [&id])?;
        tx.execute("DELETE FROM forwards WHERE connection = ?1", [&id])?;
        tx.execute("DELETE FROM recent_paths WHERE connection = ?1", [&id])?;
        tx.execute(
            "DELETE FROM bench_results WHERE connection = ?1 AND connection != ?2",
            params![id, Uuid::nil().to_string()],
        )?;
        tx.execute(
            "DELETE FROM host_info WHERE connection = ?1 AND connection != ?2",
            params![id, Uuid::nil().to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn set_connection_password(&self, id: Uuid, password: Option<&str>) -> Result<(), ConnectionError> {
        self.set_connection_secret(id, FIELD_PASSWORD, password)
    }

    pub(crate) fn connection_password(&self, id: Uuid) -> Result<Option<Zeroizing<String>>, ConnectionError> {
        self.connection_secret(id, FIELD_PASSWORD)
    }

    #[cfg(test)]
    pub(crate) fn set_proxy_password(&self, id: Uuid, password: Option<&str>) -> Result<(), ConnectionError> {
        self.set_connection_secret(id, FIELD_PROXY_PASSWORD, password)
    }

    pub(crate) fn proxy_password(&self, id: Uuid) -> Result<Option<Zeroizing<String>>, ConnectionError> {
        self.connection_secret(id, FIELD_PROXY_PASSWORD)
    }

    pub fn connection_password_matches(&self, id: Uuid, expected: &str) -> Result<bool, ConnectionError> {
        Ok(self.connection_password(id)?.is_some_and(|password| password.as_str() == expected))
    }

    pub fn has_connection_password(&self, id: Uuid) -> Result<bool, ConnectionError> {
        self.has_connection_secret(id, FIELD_PASSWORD)
    }

    pub fn has_proxy_password(&self, id: Uuid) -> Result<bool, ConnectionError> {
        self.has_connection_secret(id, FIELD_PROXY_PASSWORD)
    }

    pub fn promote_auth_key(&self, id: Uuid, expected_revision: u64, key: Uuid) -> Result<bool, ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let promoted = promote_in(&tx, id, expected_revision, key)?;
        tx.commit()?;
        Ok(promoted)
    }

    pub fn record_deployment(&self, d: &Deployment, expected: Option<(WriteStatus, VerifyStatus)>) -> Result<(), ConnectionError> {
        write_deployment(&self.active_store()?.conn, d, expected)
    }

    pub fn record_verification(&self, d: &Deployment, expected: Option<(WriteStatus, VerifyStatus)>, route: &[(Uuid, u64)]) -> Result<bool, ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        if !route_current(&tx, route)? {
            return Ok(false);
        }
        write_deployment(&tx, d, expected)?;
        if matches!(d.verify, VerifyStatus::Verified | VerifyStatus::VerifiedSecondFactor) {
            promote_in(&tx, d.connection, d.revision, d.key)?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn record_revoke(&self, d: &Deployment, expected: Option<RevokeStatus>, line: &str) -> Result<(), ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let (id, connection, revoke) = (d.id.to_string(), d.connection.to_string(), revoke_json(d.revoke)?);
        let stored = tx.execute(
            "UPDATE key_deployments SET revoke = ?2, updated_at = ?3
             WHERE id = ?1 AND connection = ?4 AND write = ?5 AND verify = ?6 AND line IS ?7 AND revoke IS ?8",
            params![
                id,
                revoke,
                d.updated_at,
                connection,
                to_json(&d.write, ConnectionField::WriteStatus)?,
                to_json(&d.verify, ConnectionField::VerifyStatus)?,
                d.line,
                revoke_json(expected)?,
            ],
        )?;
        if stored == 0 {
            return Err(ConnectionError::DeploymentChanged);
        }
        if matches!(d.revoke, Some(RevokeStatus::Revoked { .. })) {
            tx.execute(
                "UPDATE key_deployments SET revoke = ?2, updated_at = ?3
                 WHERE connection = ?4 AND id != ?1 AND line = ?5 AND target_host = ?6 AND target_port = ?7 AND user = ?8",
                params![id, revoke, d.updated_at, connection, line, endpoint_host(&d.target)?, d.target.port, d.user],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn key_users_at(&self, at: Option<(&str, &str)>, keys: &[Uuid]) -> Result<Vec<Uuid>, ConnectionError> {
        let uses = |auth: &AuthRef| matches!(auth, AuthRef::Key(key) if keys.contains(key));
        let profiles = list(&self.active_store()?.conn)?.into_iter();
        Ok(profiles
            .filter(|p| at.is_none_or(|(host, user)| p.host == host && p.user == user) && p.auth.iter().any(uses))
            .map(|p| p.id)
            .collect())
    }

    pub fn deployment(&self, id: Uuid) -> Result<Option<Deployment>, ConnectionError> {
        Ok(self.deployments("id", id)?.pop())
    }

    pub fn deployments_for_connection(&self, connection: Uuid) -> Result<Vec<Deployment>, ConnectionError> {
        self.deployments("connection", connection)
    }

    pub fn deployments_for_key(&self, key: Uuid) -> Result<Vec<Deployment>, ConnectionError> {
        self.deployments("key", key)
    }

    fn deployments(&self, column: &str, id: Uuid) -> Result<Vec<Deployment>, ConnectionError> {
        deployments_in(&self.active_store()?.conn, column, id)
    }

    #[cfg(test)]
    fn set_connection_secret(&self, id: Uuid, field: &str, value: Option<&str>) -> Result<(), ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        if tx.execute("UPDATE connections SET edit_version = edit_version + 1 WHERE id = ?1", [id.to_string()])? == 0 {
            return Err(ConnectionError::NotFound);
        }
        match value {
            Some(value) => self.put_secret(RECORD_CONNECTION, &id.to_string(), field, value.as_bytes())?,
            None => self.delete_secret(RECORD_CONNECTION, &id.to_string(), field)?,
        }
        tx.commit()?;
        Ok(())
    }

    fn has_connection_secret(&self, id: Uuid, field: &str) -> Result<bool, ConnectionError> {
        self.key()?;
        Ok(self.active_store()?.get_secret(RECORD_CONNECTION, &id.to_string(), field)?.is_some())
    }

    fn connection_secret(&self, id: Uuid, field: &str) -> Result<Option<Zeroizing<String>>, ConnectionError> {
        let Some(bytes) = self.get_secret(RECORD_CONNECTION, &id.to_string(), field)? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes).map_err(|_| VaultError::Crypto(EnvelopeError::Malformed))?;
        Ok(Some(Zeroizing::new(text.to_owned())))
    }
}

pub(crate) fn validate_in(conn: &Connection, previous: Option<&ConnectionProfile>, draft: ConnectionDraft) -> Result<ConnectionDraft, ConnectionError> {
    let id = previous.map(|old| old.id);
    let draft = validate_own(conn, draft, previous)?;
    if id.is_some_and(|id| draft.jump.contains(&id)) {
        return Err(ConnectionError::JumpCycle);
    }
    for (i, hop) in draft.jump.iter().enumerate() {
        if draft.jump[..i].contains(hop) {
            return Err(ConnectionError::Invalid(ConnectionField::Jump));
        }
    }
    for hop in &draft.jump {
        let hop = load(conn, *hop)?.ok_or(ConnectionError::NotFound)?;
        if !hop.jump.is_empty() || hop.proxy.is_some() {
            return Err(ConnectionError::NestedJump);
        }
    }
    if let Some(id) = id
        && (!draft.jump.is_empty() || draft.proxy.is_some())
        && !jump_users(conn, id)?.is_empty()
    {
        return Err(ConnectionError::NestedJump);
    }
    Ok(draft)
}

pub fn validate_proxy_user(kind: ProxyKind, user: Option<&str>) -> Result<(), ConnectionError> {
    if let Some(user) = user
        && (user.contains(char::is_control) || (kind == ProxyKind::Socks5 && user.len() > 255))
    {
        return Err(ConnectionError::Invalid(ConnectionField::ProxyUser));
    }
    Ok(())
}

pub(crate) fn validate_own(conn: &Connection, mut draft: ConnectionDraft, previous: Option<&ConnectionProfile>) -> Result<ConnectionDraft, ConnectionError> {
    draft.host = Endpoint::parse_host(&draft.host).map_err(|_| ConnectionError::Invalid(ConnectionField::Host))?;
    if draft.port == 0 {
        return Err(ConnectionError::Invalid(ConnectionField::Port));
    }
    let complete = draft.incomplete.is_empty();
    if (complete && draft.user.is_empty()) || draft.user.contains(char::is_control) {
        return Err(ConnectionError::Invalid(ConnectionField::User));
    }
    if complete && draft.auth.is_empty() {
        return Err(ConnectionError::Invalid(ConnectionField::Auth));
    }
    for auth in &draft.auth {
        if let AuthRef::Key(key) = auth
            && !previous.is_some_and(|old| old.auth.contains(auth))
            && !key_exists(conn, *key)?
        {
            return Err(ConnectionError::Invalid(ConnectionField::Auth));
        }
    }
    draft.tags = normalized_tags(draft.tags)?;
    if let Some(group) = draft.group
        && !group_exists(conn, group)?
    {
        return Err(ConnectionError::NotFound);
    }
    if let Some(proxy) = &mut draft.proxy {
        proxy.host = Endpoint::parse_host(&proxy.host).map_err(|_| ConnectionError::Invalid(ConnectionField::ProxyHost))?;
        if proxy.port == 0 {
            return Err(ConnectionError::Invalid(ConnectionField::ProxyPort));
        }
        validate_proxy_user(proxy.kind, proxy.user.as_deref())?;
    }
    let options = &draft.options;
    if options.keepalive > KEEPALIVE_MAX {
        return Err(ConnectionError::Invalid(ConnectionField::Keepalive));
    }
    if !ENCODINGS.contains(&options.encoding.as_str()) {
        return Err(ConnectionError::Invalid(ConnectionField::Encoding));
    }
    if options.startup.chars().count() > STARTUP_LIMIT || options.startup.contains(char::is_control) {
        return Err(ConnectionError::Invalid(ConnectionField::Startup));
    }
    Ok(draft)
}

fn target_changed(old: &ConnectionProfile, draft: &ConnectionDraft) -> bool {
    (&old.host, old.port, &old.user, &old.auth, &old.jump) != (&draft.host, draft.port, &draft.user, &draft.auth, &draft.jump)
}

pub fn transport_changed(old: &ConnectionProfile, draft: &ConnectionDraft) -> bool {
    target_changed(old, draft)
        || old.proxy != draft.proxy
        || old.known_hosts != draft.known_hosts
        || (old.options.keepalive, old.options.forward_agent) != (draft.options.keepalive, draft.options.forward_agent)
        || old.incomplete.is_empty() != draft.incomplete.is_empty()
}

pub(crate) fn write_unvalidated(
    conn: &Connection,
    id: Uuid,
    draft: ConnectionDraft,
    previous: Option<&ConnectionProfile>,
) -> Result<ConnectionProfile, ConnectionError> {
    let revision = previous.map_or(1, |old| old.revision + u64::from(transport_changed(old, &draft)));
    save(conn, id, revision, &draft)?;
    if previous.is_some_and(|old| old.host != draft.host || old.port != draft.port) {
        conn.execute("DELETE FROM host_info WHERE connection = ?1", [id.to_string()])?;
    }
    if previous.is_some_and(|old| target_changed(old, &draft)) {
        let mut pending = vec![id];
        let mut visited = HashSet::new();
        while let Some(target) = pending.pop() {
            if visited.insert(target) {
                crate::access::pause_covering(conn, target)?;
                pending.extend(jump_users(conn, target)?);
            }
        }
    }
    load(conn, id)?.ok_or(ConnectionError::NotFound)
}

pub(crate) fn endpoint_host(endpoint: &Endpoint) -> Result<String, ConnectionError> {
    Endpoint::parse_host(&endpoint.host).map_err(|_| ConnectionError::Invalid(ConnectionField::Host))
}

pub fn normalized_tags(tags: Vec<String>) -> Result<Vec<String>, ConnectionError> {
    let mut kept: Vec<String> = Vec::with_capacity(tags.len());
    for tag in &tags {
        let tag = tag.trim();
        if !(1..=32).contains(&tag.chars().count()) || tag.contains(|c: char| c.is_control() || c == ',') {
            return Err(ConnectionError::Invalid(ConnectionField::Tags));
        }
        if !kept.iter().any(|seen| seen == tag) {
            kept.push(tag.to_owned());
        }
    }
    if kept.len() > 16 {
        return Err(ConnectionError::Invalid(ConnectionField::Tags));
    }
    Ok(kept)
}

fn retarget(change: SecretChange, moved: bool) -> SecretChange {
    match change {
        SecretChange::Keep if moved => SecretChange::Clear,
        change => change,
    }
}

#[cfg(test)]
pub(crate) fn test_draft(profile: &ConnectionProfile) -> ConnectionDraft {
    draft_of(profile.clone())
}

fn draft_of(p: ConnectionProfile) -> ConnectionDraft {
    ConnectionDraft {
        name: p.name,
        host: p.host,
        port: p.port,
        user: p.user,
        auth: p.auth,
        jump: p.jump,
        proxy: p.proxy,
        known_hosts: p.known_hosts,
        group: p.group,
        notes: p.notes,
        incomplete: p.incomplete,
        tags: p.tags,
        favorite: p.favorite,
        options: p.options,
    }
}

fn write_deployment(conn: &Connection, d: &Deployment, expected: Option<(WriteStatus, VerifyStatus)>) -> Result<(), ConnectionError> {
    let host = endpoint_host(&d.target)?;
    if load(conn, d.connection)?.is_none() {
        return Err(ConnectionError::NotFound);
    }
    let (id, connection, key) = (d.id.to_string(), d.connection.to_string(), d.key.to_string());
    let (write, verify) = (
        to_json(&d.write, ConnectionField::WriteStatus)?,
        to_json(&d.verify, ConnectionField::VerifyStatus)?,
    );
    let stored = match expected {
        None => conn.execute(
            "INSERT INTO key_deployments
             (id, connection, key, fingerprint, target_host, target_port, user, revision, write, verify, updated_at, line, revoke)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) ON CONFLICT (id) DO NOTHING",
            params![
                id,
                connection,
                key,
                d.fingerprint,
                host,
                d.target.port,
                d.user,
                d.revision,
                write,
                verify,
                d.updated_at,
                d.line,
                revoke_json(d.revoke)?,
            ],
        )?,
        Some((was_write, was_verify)) => conn.execute(
            "UPDATE key_deployments SET connection = ?2, key = ?3, fingerprint = ?4, target_host = ?5, target_port = ?6,
             user = ?7, revision = ?8, write = ?9, verify = ?10, updated_at = ?11, line = ?14
             WHERE id = ?1 AND write = ?12 AND verify = ?13 AND revoke IS NULL",
            params![
                id,
                connection,
                key,
                d.fingerprint,
                host,
                d.target.port,
                d.user,
                d.revision,
                write,
                verify,
                d.updated_at,
                to_json(&was_write, ConnectionField::WriteStatus)?,
                to_json(&was_verify, ConnectionField::VerifyStatus)?,
                d.line,
            ],
        )?,
    };
    if stored == 0 {
        return Err(ConnectionError::DeploymentChanged);
    }
    Ok(())
}

pub(crate) fn deployments_in(conn: &Connection, column: &str, id: Uuid) -> Result<Vec<Deployment>, ConnectionError> {
    let sql = format!("{SELECT_DEPLOYMENT} WHERE {column} = ?1 ORDER BY updated_at, id");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([id.to_string()], |row| {
        Ok(Deployment {
            id: uuid_at(row, 0)?,
            connection: uuid_at(row, 1)?,
            key: uuid_at(row, 2)?,
            fingerprint: row.get(3)?,
            target: Endpoint {
                host: row.get(4)?,
                port: row.get(5)?,
            },
            user: row.get(6)?,
            revision: row.get(7)?,
            write: json_at(row, 8)?,
            verify: json_at(row, 9)?,
            updated_at: row.get(10)?,
            line: row.get(11)?,
            revoke: row.get::<_, Option<String>>(12)?.map(|text| parse_json(12, &text)).transpose()?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn written(d: &Deployment) -> bool {
    matches!(
        d.write,
        WriteStatus::Written | WriteStatus::AlreadyPresent | WriteStatus::AlreadyPresentRestricted
    )
}

fn route_current(conn: &Connection, route: &[(Uuid, u64)]) -> Result<bool, ConnectionError> {
    for &(id, revision) in route {
        if load(conn, id)?.map(|p| p.revision) != Some(revision) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn revoke_json(revoke: Option<RevokeStatus>) -> Result<Option<String>, ConnectionError> {
    revoke.map(|revoke| to_json(&revoke, ConnectionField::RevokeStatus)).transpose()
}

fn promote_in(conn: &Connection, id: Uuid, expected_revision: u64, key: Uuid) -> Result<bool, ConnectionError> {
    let profile = load(conn, id)?.ok_or(ConnectionError::NotFound)?;
    if profile.revision != expected_revision || profile.auth.first() == Some(&AuthRef::Key(key)) || !key_exists(conn, key)? {
        return Ok(false);
    }
    let mut draft = draft_of(profile.clone());
    draft.auth.retain(|auth| *auth != AuthRef::Key(key));
    draft.auth.insert(0, AuthRef::Key(key));
    write_unvalidated(conn, id, draft, Some(&profile))?;
    Ok(true)
}

fn save(conn: &Connection, id: Uuid, revision: u64, p: &ConnectionDraft) -> Result<(), ConnectionError> {
    conn.execute(
        "INSERT INTO connections (id, revision, name, host, port, user, auth, jump, proxy, known_hosts, group_id, notes,
             incomplete, tags, favorite, options, created_at, updated_at, edit_version)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, unixepoch(), unixepoch(), 1)
         ON CONFLICT (id) DO UPDATE SET revision = excluded.revision, name = excluded.name, host = excluded.host,
             port = excluded.port, user = excluded.user, auth = excluded.auth, jump = excluded.jump,
             proxy = excluded.proxy, known_hosts = excluded.known_hosts, group_id = excluded.group_id,
             notes = excluded.notes, incomplete = excluded.incomplete, tags = excluded.tags,
             favorite = excluded.favorite, options = excluded.options, updated_at = excluded.updated_at,
             edit_version = edit_version + 1",
        params![
            id.to_string(),
            revision,
            p.name,
            p.host,
            p.port,
            p.user,
            to_json(&p.auth, ConnectionField::Auth)?,
            to_json(&p.jump, ConnectionField::Jump)?,
            to_json(&p.proxy, ConnectionField::Proxy)?,
            to_json(&p.known_hosts, ConnectionField::KnownHosts)?,
            p.group.map(|group| group.to_string()),
            p.notes,
            to_json(&p.incomplete, ConnectionField::Incomplete)?,
            to_json(&p.tags, ConnectionField::Tags)?,
            p.favorite,
            to_json(&p.options, ConnectionField::Options)?,
        ],
    )?;
    Ok(())
}

pub(crate) fn load(conn: &Connection, id: Uuid) -> rusqlite::Result<Option<ConnectionProfile>> {
    conn.query_row(&format!("{SELECT_PROFILE} WHERE id = ?1"), [id.to_string()], profile_row)
        .optional()
}

pub(crate) fn list(conn: &Connection) -> rusqlite::Result<Vec<ConnectionProfile>> {
    let mut stmt = conn.prepare(&format!("{SELECT_PROFILE} ORDER BY created_at, rowid"))?;
    let rows = stmt.query_map([], profile_row)?;
    rows.collect()
}

pub(crate) fn jump_users(conn: &Connection, id: Uuid) -> rusqlite::Result<Vec<Uuid>> {
    let mut stmt = conn.prepare("SELECT c.id FROM connections c, json_each(c.jump) j WHERE j.value = ?1 ORDER BY c.created_at, c.rowid")?;
    let rows = stmt.query_map([id.to_string()], |row| uuid_at(row, 0))?;
    rows.collect()
}

pub(crate) fn key_users(conn: &Connection, key: Uuid) -> rusqlite::Result<Vec<Uuid>> {
    let mut stmt = conn.prepare(
        "SELECT c.id FROM connections c WHERE EXISTS (SELECT 1 FROM json_tree(c.auth) t WHERE t.key = 'Key' AND t.value = ?1)
         ORDER BY c.created_at, c.rowid",
    )?;
    let rows = stmt.query_map([key.to_string()], |row| uuid_at(row, 0))?;
    rows.collect()
}

fn profile_row(row: &Row) -> rusqlite::Result<ConnectionProfile> {
    Ok(ConnectionProfile {
        id: uuid_at(row, 0)?,
        revision: row.get(1)?,
        name: row.get(2)?,
        host: row.get(3)?,
        port: row.get(4)?,
        user: row.get(5)?,
        auth: json_at(row, 6)?,
        jump: json_at(row, 7)?,
        proxy: json_at(row, 8)?,
        known_hosts: json_at(row, 9)?,
        group: opt_uuid_at(row, 10)?,
        notes: row.get(11)?,
        incomplete: json_at(row, 12)?,
        tags: json_at(row, 13)?,
        favorite: row.get(14)?,
        last_used_at: row.get(15)?,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
        edit_version: row.get(18)?,
        options: json_at(row, 19)?,
    })
}

fn to_json<T: Serialize>(value: &T, field: ConnectionField) -> Result<String, ConnectionError> {
    serde_json::to_string(value).map_err(|_| ConnectionError::Invalid(field))
}

pub(crate) fn uuid_at(row: &Row, idx: usize) -> rusqlite::Result<Uuid> {
    let text: String = row.get(idx)?;
    parse_uuid(idx, &text)
}

pub(crate) fn opt_uuid_at(row: &Row, idx: usize) -> rusqlite::Result<Option<Uuid>> {
    let text: Option<String> = row.get(idx)?;
    text.map(|text| parse_uuid(idx, &text)).transpose()
}

fn parse_uuid(idx: usize, text: &str) -> rusqlite::Result<Uuid> {
    Uuid::parse_str(text).map_err(|e| rusqlite::Error::FromSqlConversionFailure(idx, Type::Text, Box::new(e)))
}

fn parse_json<T: DeserializeOwned>(idx: usize, text: &str) -> rusqlite::Result<T> {
    serde_json::from_str(text).map_err(|e| rusqlite::Error::FromSqlConversionFailure(idx, Type::Text, Box::new(e)))
}

pub(crate) fn json_at<T: DeserializeOwned>(row: &Row, idx: usize) -> rusqlite::Result<T> {
    parse_json(idx, &row.get::<_, String>(idx)?)
}

impl From<VaultError> for ConnectionError {
    fn from(e: VaultError) -> Self {
        ConnectionError::Vault(e)
    }
}

impl From<StoreError> for ConnectionError {
    fn from(e: StoreError) -> Self {
        ConnectionError::Vault(VaultError::Store(e))
    }
}

impl From<rusqlite::Error> for ConnectionError {
    fn from(e: rusqlite::Error) -> Self {
        ConnectionError::Vault(VaultError::Store(StoreError::Sqlite(e)))
    }
}

impl fmt::Display for ConnectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConnectionError::NotFound => f.write_str("connection not found"),
            ConnectionError::InUse { by } => write!(f, "connection is the jump host of {} other connections", by.len()),
            ConnectionError::JumpCycle => f.write_str("jump chain contains the connection itself"),
            ConnectionError::NestedJump => f.write_str("a jump host cannot have its own jump hosts or proxy"),
            ConnectionError::Incomplete { .. } => f.write_str("connection is incomplete and must be completed before connecting"),
            ConnectionError::Invalid(field) => write!(f, "invalid {}", field.as_str()),
            ConnectionError::RouteChanged => f.write_str("invalid connection changed"),
            ConnectionError::DeploymentChanged => f.write_str("invalid deployment changed"),
            ConnectionError::Changed => f.write_str("connection was changed elsewhere"),
            ConnectionError::Vault(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ConnectionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConnectionError::Vault(e) => Some(e),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
