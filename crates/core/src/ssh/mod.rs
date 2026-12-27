//! SSH sessions and services over ConnectionManager routes and pooled transports.
//!
//! Only interactive authentication may prompt. None means cancellation. Background
//! modes require trusted host keys. Unattended dials also exclude agents and hardware
//! keys (see policy.rs). Pass host key decisions back with the displayed hop revision.
//! Trial refusals, including jump refusals, are display-only.

mod agent;
mod bench;
mod checksum;
mod collect;
mod control;
mod deploy;
mod desktop;
mod docker;
mod encoding;
mod exec;
mod forward;
mod kept;
mod limit;
mod manage;
mod manager;
mod openssh;
mod path;
mod pin;
pub mod policy;
mod reconnect;
mod replace;
mod sftp;
mod socks;
mod systemd;
mod terminal;
mod transfer;
mod tree;
mod trial;
mod windows;

use std::fmt;
use std::time::Duration;

use rokan_ssh::transport::Timeouts;
use ssh_key::PublicKey;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::connections::ConnectionError;

pub use agent::{AgentArch, AgentError, AgentFailure, AgentProbe, AgentRun, AgentSystem, AgentTarget, RootAccess, Upload};
pub use bench::{BenchFault, BenchRun, BenchState};
pub use collect::{CollectError, Collector, Source};
pub use control::Control;
pub use deploy::{DeployRequest, DeployTarget, DeploymentWrites, Guard, Revocable};
pub use desktop::{Desktop, DesktopLine, Preview, Shot, UseFault};
pub use docker::{Docker, DockerError, Snapshot};
pub use exec::{CommandCapture, CommandEnd, ExecOutcome, ExecSpec, StreamEvent, StreamHandle, log_text};
pub use forward::{ForwardChannel, ForwardError, ForwardStats, RunningForward};
pub use kept::Kept;
pub use limit::limit_transfers;
pub use manage::ManageFault;
#[cfg(test)]
pub(crate) use manager::tests as manager_tests;
pub use manager::{ConnectionManager, Line, TrustKind};
pub use openssh::{OpensshRemoval, OpensshSource, WINDOWS_SETUP};
pub use path::{shown_path, windows_path, windows_target, windows_writable};
pub use pin::RunningPin;
pub use replace::replace_file;
pub use rokan_collect::systemd::Service;
pub use rokan_collect::{Listing, Past, Process, Signal, Signalled, Target};
pub use rokan_ssh::auth::{AuthError, KbdPrompt, KbdRequest};
pub use rokan_ssh::channel::{ChannelError, CloseReason};
pub use rokan_ssh::sftp::{CopyError, Entry, Extension, Handle as FileHandle, Kind, Metadata, Sftp, SftpError};
pub use rokan_ssh::transport::{ConnectError, Disconnect, ProxyKind};
pub use rokan_ssh::trust::{KeySource, KnownKey, TrustState, Undecidable};
pub use rokan_ssh::{BoxFuture, Endpoint};
pub use terminal::{Keeping, Open, SessionEvent, Shell, SshTerminal};
pub use transfer::{
    Direction, Discarded, FileError, Leftover, Route, RunningTransfer, TransferEvent, TransferProgress, TransferRequest, split_local, split_remote,
};
pub use tree::{Tree, TreeEntry, local_tree, remote_tree, remove_tree};
pub use trial::{TrialReport, hidden};
pub use windows::{ps_quote, windows_info};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Settings {
    pub timeouts: Timeouts,
    pub reconnect: ReconnectPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconnectPolicy {
    pub initial: Duration,
    pub max: Duration,
    pub attempts: u32,
}

impl Default for ReconnectPolicy {
    fn default() -> Self {
        ReconnectPolicy {
            initial: Duration::from_secs(1),
            max: Duration::from_secs(30),
            attempts: 8,
        }
    }
}

impl ReconnectPolicy {
    pub fn delay(&self, attempt: u32) -> Option<Duration> {
        if attempt >= self.attempts {
            return None;
        }
        let mut delay = self.initial.min(self.max);
        for _ in 0..attempt {
            if delay.is_zero() || delay == self.max {
                break;
            }
            delay = delay.saturating_mul(2).min(self.max);
        }
        Some(delay)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    Interactive,
    NonInteractive,
    Unattended,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKeyPrompt {
    pub connection: Uuid,
    pub endpoint: Endpoint,
    pub algorithm: String,
    pub fingerprint: String,
}

pub trait UserPrompts: Send + Sync {
    fn confirm_new_host_key<'a>(&'a self, prompt: &'a HostKeyPrompt) -> BoxFuture<'a, bool>;
    fn password<'a>(&'a self, connection: Uuid, user: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>>;
    fn keyboard_interactive<'a>(&'a self, connection: Uuid, request: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>>;
    fn banner(&self, connection: Uuid, hop: Uuid, text: &str);
}

#[derive(Clone)]
pub struct LoginError {
    pub connection: Uuid,
    pub address: String,
    pub banner: Option<String>,
    pub cause: ConnectError,
}

impl fmt::Debug for LoginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.cause, f)
    }
}

#[derive(Debug)]
pub enum ManagerError {
    Login(Box<LoginError>),
    Connect(ConnectError),
    HostKey {
        connection: Uuid,
        endpoint: Endpoint,
        state: TrustState,
        fingerprint: String,
        key: Box<PublicKey>,
        revision: u64,
    },
    HostKeyUnexpected {
        connection: Uuid,
        endpoint: Endpoint,
    },
    Channel(ChannelError),
    Profile(ConnectionError),
    Locked,
    CommandLimit(CommandLimit),
    DeploymentChanged,
    Deploying,
    NoAlternative,
    AlternativeNeedsConfirmation,
    AlternativeRejected,
    InUseElsewhere(Vec<Uuid>),
    Forward(ForwardError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandLimit {
    Output,
    Deadline,
}

impl fmt::Display for ManagerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManagerError::Connect(e) => e.fmt(f),
            ManagerError::Login(e) => e.cause.fmt(f),
            ManagerError::HostKey {
                endpoint, state, fingerprint, ..
            } => {
                write!(f, "host key {fingerprint} of {} ", endpoint.authority())?;
                match state {
                    TrustState::Trusted => f.write_str("is trusted"),
                    TrustState::Unknown => f.write_str("is not known"),
                    TrustState::Mismatch { .. } => f.write_str("does not match the known host key"),
                    TrustState::Revoked => f.write_str("is revoked"),
                    TrustState::Undecidable(Undecidable::CertAuthorityOnly) => f.write_str("is only covered by a @cert-authority entry"),
                    TrustState::Undecidable(Undecidable::FileMissing(path)) => write!(f, "cannot be checked: {} is missing", path.display()),
                    TrustState::Undecidable(Undecidable::FileUnreadable(path)) => write!(f, "cannot be checked: {} is unreadable", path.display()),
                    TrustState::Undecidable(Undecidable::UnparsedEntry(path)) => {
                        write!(f, "cannot be checked: {} has an unreadable entry for this host", path.display())
                    }
                }
            }
            ManagerError::HostKeyUnexpected { endpoint, .. } => write!(f, "host key of {} is not the expected one", endpoint.authority()),
            ManagerError::Channel(e) => e.fmt(f),
            ManagerError::Profile(e) => e.fmt(f),
            ManagerError::Locked => f.write_str("Rokan is locked"),
            ManagerError::CommandLimit(CommandLimit::Output) => write!(f, "command printed more than {} bytes", exec::OUTPUT_LIMIT),
            ManagerError::CommandLimit(CommandLimit::Deadline) => f.write_str("command did not finish in time"),
            ManagerError::DeploymentChanged => f.write_str("deployment record or target changed"),
            ManagerError::Deploying => f.write_str("the key is being deployed"),
            ManagerError::NoAlternative => f.write_str("no other way to log in"),
            ManagerError::AlternativeNeedsConfirmation => f.write_str("the other way to log in needs a confirmation"),
            ManagerError::AlternativeRejected => f.write_str("the other way to log in was rejected"),
            ManagerError::InUseElsewhere(by) => write!(f, "{} other connections use this key on the same account", by.len()),
            ManagerError::Forward(ForwardError::PortInUse) => f.write_str("port already in use"),
            ManagerError::Forward(ForwardError::PermissionDenied) => f.write_str("not allowed to listen on this port"),
            ManagerError::Forward(ForwardError::Bind(kind)) => write!(f, "cannot listen: {kind}"),
        }
    }
}

impl std::error::Error for ManagerError {}

impl From<ConnectionError> for ManagerError {
    fn from(error: ConnectionError) -> Self {
        ManagerError::Profile(error)
    }
}
