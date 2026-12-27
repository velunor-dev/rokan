//! Localized backend errors and incomplete import reasons. Keep raw platform, file and
//! server diagnostics out of user-facing messages. Alternative login rejection can also
//! mean that an agent key needed a touch. A staged restore error must warn that the
//! restore may still complete on restart.

use crate::backend::BackendError;
use crate::i18n::{self, Arg, Text};
use rokan_core::connections::{ConnectionError, ConnectionField};
use rokan_core::datadir::DataDirError;
use rokan_core::import::{ImportError, ImportFailure, Incomplete, KeyProblem, RejectedChoice};
use rokan_core::keys::KeyError;
use rokan_core::ssh::{CommandLimit, ConnectError, FileError, ForwardError, ManagerError, SftpError};
use rokan_core::vault::backup::BackupError;
use rokan_core::vault::open::VaultError;
use rokan_core::vault::recovery::RecoveryError;
use std::io;
use std::path::Path;

pub(crate) fn cloud_error(error: &rokan_core::cloud::CloudError) -> &'static str {
    use rokan_core::cloud::CloudError::*;
    match error {
        Unauthorized => "error-cloud-unauthorized",
        TooLarge => "error-cloud-too-large",
        RateLimited { .. } => "error-cloud-rate-limited",
        NotFound => "error-cloud-not-found",
        UpgradeRequired => "error-cloud-upgrade",
        PlanRequired => "error-cloud-plan",
        QuotaExceeded { .. } => "error-cloud-quota",
        TransferBusy { retry_after: 0 } => "error-cloud-busy-no-delay",
        TransferBusy { .. } => "error-cloud-busy",
        InvalidCode => "error-cloud-invalid-code",
        CorruptBackup => "error-cloud-corrupt",
        InvalidDevice => "error-cloud-invalid-device",
        InvalidBackup => "error-cloud-invalid-backup",
        InvalidCiphertext => "error-cloud-invalid-pairing",
        BadRequest => "error-cloud-bad-request",
        Unavailable { .. } | Server(_) => "error-cloud-server",
        Network(_) => "error-cloud-network",
        Format => "error-cloud-format",
    }
}

pub(crate) fn error_text(e: &BackendError) -> Text {
    match e {
        BackendError::DataDir(DataDirError::Locked) => Text::new("error-data-dir-locked"),
        BackendError::DataDir(DataDirError::Io(_)) => Text::new("error-data-dir-io"),
        BackendError::Vault(e) => vault_text(e),
        BackendError::Connection(e) => connection_text(e),
        BackendError::Key(e) => key_text(e),
        BackendError::Manager(e) => manager_text(e),
        BackendError::Import(e) => import_text(e),
        BackendError::Source(e) => source_text(e),
        BackendError::Io(_) => Text::new("error-io"),
        BackendError::ThemesUnreadable(path) => file_text("error-themes-unreadable", path),
        BackendError::LocalUserUnknown => Text::new("error-local-user-unknown"),
        #[cfg(windows)]
        BackendError::Recycle { .. } => Text::new("error-file-local"),
        BackendError::TerminalThread => Text::new("error-terminal-thread"),
        BackendError::Unavailable => Text::new("error-unavailable"),
        BackendError::Unapproved { keys, .. } => Text::new("ui-ai-move-note").arg("keys", Arg::Str(keys.clone())),
        BackendError::File(e) => file_error_text(e),
        BackendError::InDataDir => Text::new("error-backup-in-data-dir"),
        BackendError::Staged(e) => Text::new("error-restore-may-finish").arg("error", Arg::Str(error_text(e).render(&i18n::current()))),
    }
}

pub(crate) fn file_error_text(e: &FileError) -> Text {
    match e {
        FileError::Connection(e) => manager_text(e),
        FileError::Remote(e) => sftp_text(e),
        FileError::Local(io::ErrorKind::NotFound) => Text::new("error-file-local-not-found"),
        FileError::Local(io::ErrorKind::PermissionDenied) => Text::new("error-file-local-permission"),
        FileError::Local(io::ErrorKind::StorageFull) => Text::new("error-file-local-full"),
        FileError::Local(_) => Text::new("error-file-local"),
        FileError::Invalid(_) => Text::new("error-file-invalid"),
        FileError::Exists => Text::new("error-file-exists"),
        FileError::NotAFile => Text::new("error-file-not-a-file"),
        FileError::Busy => Text::new("error-file-busy"),
        FileError::CannotReplace => Text::new("error-file-cannot-replace"),
        FileError::SourceChanged => Text::new("error-file-source-changed"),
        FileError::Mismatch => Text::new("error-file-mismatch"),
        FileError::Unverified => Text::new("error-file-unverified"),
        FileError::Unconfirmed => Text::new("error-file-unconfirmed"),
        FileError::TooMany => Text::new("error-file-too-many"),
    }
}

fn sftp_text(e: &SftpError) -> Text {
    match e {
        SftpError::NotFound => Text::new("error-file-not-found"),
        SftpError::PermissionDenied => Text::new("error-file-permission"),
        SftpError::Unsupported => Text::new("error-file-unsupported"),
        SftpError::Failure(_) => Text::new("error-file-refused"),
        SftpError::Protocol(_) => Text::new("error-file-protocol"),
        SftpError::TooMany => Text::new("error-file-too-many"),
        SftpError::Timeout => Text::new("error-file-timeout"),
        SftpError::Closed => Text::new("error-file-closed"),
    }
}

fn vault_text(e: &VaultError) -> Text {
    match e {
        VaultError::KeyStoreUnavailable(_) | VaultError::KeyStoreSystemUnavailable(_) => Text::new("error-keystore-unavailable"),
        VaultError::KeyStoreRejected(_) => Text::new("error-keystore-rejected"),
        VaultError::KeyStoreChanged => Text::new("error-keystore-changed"),
        VaultError::KeyStoreUnconfirmed => Text::new("error-keystore-unconfirmed"),
        VaultError::Slots(_) => Text::new("error-vault-slots"),
        VaultError::Mismatch => Text::new("error-vault-mismatch"),
        VaultError::RootReappeared => Text::new("error-vault-root-reappeared"),
        VaultError::RecoveryNeeded => Text::new("error-vault-recovery-needed"),
        VaultError::UnsupportedFormat(version) => Text::new("error-vault-format").arg("version", Arg::Num((*version).into())),
        VaultError::Store(_) => Text::new("error-vault-store"),
        VaultError::Crypto(_) => Text::new("error-vault-crypto"),
        VaultError::Rng => Text::new("error-vault-rng"),
        VaultError::WrongPassword => Text::new("error-vault-wrong-password"),
        VaultError::Locked => Text::new("error-locked"),
        VaultError::Recovery(RecoveryError::WordCount(n)) => Text::new("error-recovery-word-count").arg("count", count(*n)),
        VaultError::Recovery(RecoveryError::UnknownWord(position)) => Text::new("error-recovery-unknown-word").arg("position", count(*position)),
        VaultError::Recovery(RecoveryError::Checksum) => Text::new("error-recovery-checksum"),
        VaultError::Recovery(RecoveryError::OtherVault) => Text::new("error-recovery-other-vault"),
        VaultError::NotRecoverable => Text::new("error-vault-not-recoverable"),
        VaultError::Backup(e) => backup_text(e),
        VaultError::RestoreItemMissing => Text::new("error-restore-item-missing"),
        VaultError::RestoreStaged => Text::new("error-restore-staged"),
        VaultError::PasswordRequired => Text::new("error-vault-password-required"),
        VaultError::RootChangeInterrupted => Text::new("error-root-change-interrupted"),
    }
}

fn backup_text(e: &BackupError) -> Text {
    match e {
        BackupError::NotABackup => Text::new("error-backup-not-a-backup"),
        BackupError::TooLarge => Text::new("error-backup-too-large"),
        BackupError::OtherRoot => Text::new("error-backup-other-root"),
        BackupError::OtherVault => Text::new("error-backup-other-vault"),
        BackupError::Damaged => Text::new("error-backup-damaged"),
        BackupError::Unsafe => Text::new("error-backup-unsafe"),
        BackupError::Rng => Text::new("error-vault-rng"),
        BackupError::Io(_) => Text::new("error-io"),
    }
}

fn connection_text(e: &ConnectionError) -> Text {
    match e {
        ConnectionError::NotFound => Text::new("error-connection-not-found"),
        ConnectionError::InUse { by } => Text::new("error-connection-in-use").arg("count", count(by.len())),
        ConnectionError::JumpCycle => Text::new("error-connection-jump-cycle"),
        ConnectionError::NestedJump => Text::new("error-connection-nested-jump"),
        ConnectionError::Incomplete { .. } => Text::new("error-connection-incomplete"),
        ConnectionError::Invalid(ConnectionField::ProxyPort) => Text::new("editor-proxy-port-invalid"),
        ConnectionError::Invalid(field) => Text::new("error-connection-invalid").arg("field", Arg::Label(field_label(*field))),
        ConnectionError::RouteChanged => Text::new("error-host-settings-changed"),
        ConnectionError::DeploymentChanged => Text::new("error-deployment-changed"),
        ConnectionError::Changed => Text::new("error-connection-changed"),
        ConnectionError::Vault(e) => vault_text(e),
    }
}

fn field_label(field: ConnectionField) -> &'static str {
    use ConnectionField::*;
    match field {
        Host => "ui-editor-host",
        Port => "ui-editor-port",
        User => "ui-editor-user",
        Auth => "ui-editor-section-auth",
        Jump => "ui-editor-jump",
        Proxy | ProxyPort | ProxyUser => "ui-editor-proxy",
        ProxyHost => "ui-editor-proxy-host",
        KnownHosts | HostKey => "ui-editor-section-hostkeys",
        Tags => "ui-editor-tags",
        Group => "ui-editor-group",
        Keepalive => "ui-editor-keepalive",
        Encoding => "ui-editor-encoding",
        Startup => "ui-editor-startup",
        Options => "ui-editor-section-session",
        Incomplete => "ui-editor-section-basic",
        Bind => "forwards-column-listen",
        TargetHost | TargetPort => "forwards-column-target",
        Key => "ui-editor-auth-key",
        WriteStatus | VerifyStatus | RevokeStatus => "ui-editor-section-deployments",
    }
}

fn key_text(e: &KeyError) -> Text {
    match e {
        KeyError::NeedPassphrase => Text::new("error-key-need-passphrase"),
        KeyError::BadPassphrase => Text::new("error-key-bad-passphrase"),
        KeyError::TooManyRounds => Text::new("error-key-too-many-rounds"),
        KeyError::InvalidName => Text::new("error-key-name"),
        KeyError::Unsupported(algorithm) => Text::new("error-key-unsupported").arg("algorithm", Arg::Str(algorithm.clone())),
        KeyError::Malformed => Text::new("error-key-malformed"),
        KeyError::NotFound => Text::new("error-key-not-found"),
        KeyError::InUse { by } => Text::new("error-key-in-use").arg("count", count(by.len())),
        KeyError::Deploying => Text::new("error-key-deploying"),
        KeyError::Vault(e) => vault_text(e),
    }
}

fn manager_text(e: &ManagerError) -> Text {
    match e {
        ManagerError::Connect(ConnectError::Io { .. }) => Text::new("error-ssh-io"),
        ManagerError::Connect(ConnectError::Timeout { .. }) => Text::new("error-ssh-timeout"),
        ManagerError::Connect(ConnectError::Proxy { .. }) => Text::new("error-ssh-proxy"),
        ManagerError::Connect(ConnectError::HostKeyRejected { .. }) => Text::new("error-ssh-host-key-rejected"),
        ManagerError::Login(_) | ManagerError::Connect(ConnectError::Auth { .. }) => Text::new("error-ssh-auth"),
        ManagerError::Connect(ConnectError::Protocol { .. }) => Text::new("error-ssh-protocol"),
        ManagerError::HostKey { endpoint, .. } => Text::new("error-ssh-host-key").arg("host", Arg::Str(endpoint.authority())),
        ManagerError::HostKeyUnexpected { .. } => Text::new("win-setup-key-mismatch"),
        ManagerError::Channel(_) => Text::new("error-ssh-channel"),
        ManagerError::Profile(e) => connection_text(e),
        ManagerError::Locked => Text::new("error-locked"),
        ManagerError::CommandLimit(CommandLimit::Output) => Text::new("error-command-output"),
        ManagerError::CommandLimit(CommandLimit::Deadline) => Text::new("error-command-deadline"),
        ManagerError::DeploymentChanged => Text::new("error-deployment-changed"),
        ManagerError::NoAlternative => Text::new("error-key-revoke-no-alternative"),
        ManagerError::AlternativeNeedsConfirmation => Text::new("error-key-revoke-confirm"),
        ManagerError::AlternativeRejected => Text::new("error-key-revoke-rejected"),
        ManagerError::InUseElsewhere(by) => Text::new("error-key-revoke-in-use").arg("count", count(by.len())),
        ManagerError::Deploying => Text::new("error-key-deploying"),
        ManagerError::Forward(ForwardError::PortInUse) => Text::new("error-forward-port-in-use"),
        ManagerError::Forward(ForwardError::PermissionDenied) => Text::new("error-forward-permission-denied"),
        ManagerError::Forward(ForwardError::Bind(_)) => Text::new("error-forward-bind"),
    }
}

fn import_text(e: &ImportFailure) -> Text {
    match e {
        ImportFailure::Connection(e) => connection_text(e),
        ImportFailure::Key(e) => key_text(e),
        ImportFailure::Choice(RejectedChoice::StalePreview) => Text::new("error-import-stale"),
        ImportFailure::Choice(RejectedChoice::BadIndex) => Text::new("error-import-bad-index"),
        ImportFailure::Choice(RejectedChoice::OverwriteTwice) => Text::new("error-import-overwrite-twice"),
        ImportFailure::Choice(RejectedChoice::KeyNotConfirmed) => Text::new("error-import-key-unconfirmed"),
    }
}

fn source_text(e: &ImportError) -> Text {
    match e {
        ImportError::NotFound(path) => file_text("error-source-not-found", path),
        ImportError::Unreadable(path) => file_text("error-source-unreadable", path),
        ImportError::TooLarge(path) => file_text("error-source-too-large", path),
        ImportError::NotUtf8(path) => file_text("error-source-not-utf8", path),
        ImportError::Malformed { file, line: Some(line), .. } => {
            file_text("error-source-malformed-line", file).arg("line", Arg::Num(i64::try_from(*line).unwrap_or(i64::MAX)))
        }
        ImportError::Malformed { file, line: None, .. } => file_text("error-source-malformed", file),
        ImportError::UnsupportedVersion(version) => Text::new("error-source-version").arg("version", Arg::Num(i64::try_from(*version).unwrap_or(i64::MAX))),
    }
}

fn file_text(id: &'static str, path: &Path) -> Text {
    Text::new(id).arg("file", Arg::Str(path.display().to_string()))
}

fn count(n: usize) -> Arg {
    Arg::Num(i64::try_from(n).unwrap_or(i64::MAX))
}

pub(crate) fn incomplete_text(i: &Incomplete) -> Text {
    let str = |value: &str| Arg::Str(value.to_owned());
    let located = |id, file: &str, line: &u32| Text::new(id).arg("file", str(file)).arg("line", Arg::Num((*line).into()));
    match i {
        Incomplete::UnsupportedOption { option, file, line } => located("incomplete-unsupported-option", file, line).arg("option", str(option)),
        Incomplete::UnknownOption { option, file, line } => located("incomplete-unknown-option", file, line).arg("option", str(option)),
        Incomplete::UnsupportedMatch { criterion, file, line } => located("incomplete-unsupported-match", file, line).arg("criterion", str(criterion)),
        Incomplete::BadLine { file, line } => located("incomplete-bad-line", file, line),
        Incomplete::IncludeFailed { file, line } => located("incomplete-include-failed", file, line),
        Incomplete::UnresolvedToken { option, token } => Text::new("incomplete-unresolved-token").arg("option", str(option)).arg("token", str(token)),
        Incomplete::InvalidValue { field } => Text::new("incomplete-invalid-value").arg("field", str(field)),
        Incomplete::UnknownField { field } => Text::new("incomplete-unknown-field").arg("field", str(field)),
        Incomplete::NestedJump { hop } => Text::new("incomplete-nested-jump").arg("hop", str(hop)),
        Incomplete::JumpNotImported { hop } => Text::new("incomplete-jump-not-imported").arg("hop", str(hop)),
        Incomplete::MissingUser => Text::new("incomplete-missing-user"),
        Incomplete::NoAuthMethod => Text::new("incomplete-no-auth-method"),
        Incomplete::KeyUnusable { path, problem } => Text::new("incomplete-key-unusable")
            .arg("path", str(path))
            .arg("problem", str(problem_name(*problem))),
        Incomplete::KeyNotFound { fingerprint } => Text::new("incomplete-key-not-found").arg("fingerprint", str(fingerprint)),
        Incomplete::KeyAuthUnsupported => Text::new("incomplete-key-auth-unsupported"),
        Incomplete::ProxyUnsupported => Text::new("incomplete-proxy-unsupported"),
    }
}

pub(crate) fn problem_name(problem: KeyProblem) -> &'static str {
    match problem {
        KeyProblem::Missing => "missing",
        KeyProblem::Unreadable => "unreadable",
        KeyProblem::TooLarge => "too_large",
        KeyProblem::Format => "format",
        KeyProblem::Unsupported => "unsupported",
        KeyProblem::Certificate => "certificate",
        KeyProblem::NeedsPassphrase => "needs_passphrase",
        KeyProblem::BadPassphrase => "bad_passphrase",
        KeyProblem::TooManyRounds => "too_many_rounds",
        KeyProblem::Skipped => "skipped",
        KeyProblem::Changed => "changed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::tests::{assert_complete, source_messages};
    use rokan_core::cloud::CloudError;
    use rokan_core::ssh::AuthError;
    use rokan_core::ssh::ChannelError;
    use rokan_core::ssh::Endpoint;
    use rokan_core::ssh::TrustState;
    use rokan_core::store::StoreError;
    use rokan_core::vault::envelope::EnvelopeError;
    use rokan_core::vault::slots::SlotError;
    use ssh_key::PublicKey;
    use ssh_key::public::{Ed25519PublicKey, KeyData};
    use std::collections::BTreeSet;
    use std::path::PathBuf;
    use uuid::Uuid;

    fn vault_errors() -> Vec<VaultError> {
        vec![
            VaultError::KeyStoreUnavailable("detail".into()),
            VaultError::KeyStoreSystemUnavailable(-25308),
            VaultError::KeyStoreRejected("detail".into()),
            VaultError::Slots(SlotError::Malformed),
            VaultError::Mismatch,
            VaultError::RootReappeared,
            VaultError::RecoveryNeeded,
            VaultError::UnsupportedFormat(9),
            VaultError::Store(StoreError::Malformed),
            VaultError::Crypto(EnvelopeError::Auth),
            VaultError::Rng,
            VaultError::WrongPassword,
            VaultError::KeyStoreChanged,
            VaultError::KeyStoreUnconfirmed,
            VaultError::Locked,
            VaultError::Recovery(RecoveryError::WordCount(3)),
            VaultError::Recovery(RecoveryError::UnknownWord(2)),
            VaultError::Recovery(RecoveryError::Checksum),
            VaultError::Recovery(RecoveryError::OtherVault),
            VaultError::NotRecoverable,
            VaultError::Backup(BackupError::NotABackup),
            VaultError::Backup(BackupError::TooLarge),
            VaultError::Backup(BackupError::OtherRoot),
            VaultError::Backup(BackupError::OtherVault),
            VaultError::Backup(BackupError::Damaged),
            VaultError::Backup(BackupError::Unsafe),
            VaultError::Backup(BackupError::Rng),
            VaultError::Backup(BackupError::Io(io::Error::other("detail"))),
            VaultError::RestoreItemMissing,
            VaultError::RestoreStaged,
            VaultError::PasswordRequired,
            VaultError::RootChangeInterrupted,
        ]
    }

    fn connection_errors() -> Vec<ConnectionError> {
        let mut errors = vec![
            ConnectionError::NotFound,
            ConnectionError::InUse { by: vec![Uuid::nil()] },
            ConnectionError::JumpCycle,
            ConnectionError::NestedJump,
            ConnectionError::Incomplete { connection: Uuid::nil() },
            ConnectionError::Invalid(ConnectionField::Host),
            ConnectionError::Changed,
            ConnectionError::RouteChanged,
            ConnectionError::DeploymentChanged,
        ];
        errors.extend(vault_errors().into_iter().map(ConnectionError::Vault));
        errors
    }

    #[test]
    fn connection_errors_speak_the_language() {
        use ConnectionField::*;
        let fields = [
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
        ];
        let errors = fields
            .map(|field| (ConnectionError::Invalid(field), field.as_str()))
            .into_iter()
            .chain([(ConnectionError::RouteChanged, "changed"), (ConnectionError::DeploymentChanged, "changed")]);
        for (error, english) in errors {
            for lang in ["zh-Hans", "ja", "ko", "ru"] {
                let text = connection_text(&error).render(lang);
                if (lang, english) != ("ru", "keepalive") {
                    assert!(!text.contains(english), "{lang}: {text}");
                }
            }
        }
    }

    fn key_errors() -> Vec<KeyError> {
        let mut errors = vec![
            KeyError::NeedPassphrase,
            KeyError::BadPassphrase,
            KeyError::TooManyRounds,
            KeyError::Unsupported("ssh-dss".into()),
            KeyError::InvalidName,
            KeyError::Malformed,
            KeyError::NotFound,
            KeyError::InUse { by: vec![Uuid::nil()] },
            KeyError::Deploying,
        ];
        errors.extend(vault_errors().into_iter().map(KeyError::Vault));
        errors
    }

    fn manager_errors() -> Vec<ManagerError> {
        let mut errors: Vec<_> = [
            ConnectError::Io {
                hop: 0,
                error: "detail".into(),
            },
            ConnectError::Timeout { hop: 0 },
            ConnectError::Proxy { error: "detail".into() },
            ConnectError::HostKeyRejected { hop: 0 },
            ConnectError::Auth {
                hop: 0,
                error: AuthError::Cancelled,
            },
            ConnectError::Protocol {
                hop: 0,
                error: "detail".into(),
            },
        ]
        .into_iter()
        .map(ManagerError::Connect)
        .collect();
        errors.extend([
            ManagerError::HostKey {
                connection: Uuid::nil(),
                endpoint: Endpoint {
                    host: "a.example".into(),
                    port: 22,
                },
                state: TrustState::Unknown,
                fingerprint: "SHA256:x".into(),
                key: Box::new(PublicKey::new(KeyData::Ed25519(Ed25519PublicKey([7; 32])), "")),
                revision: 1,
            },
            ManagerError::HostKeyUnexpected {
                connection: Uuid::nil(),
                endpoint: Endpoint {
                    host: "a.example".into(),
                    port: 22,
                },
            },
            ManagerError::Channel(ChannelError::Closed),
            ManagerError::Locked,
            ManagerError::CommandLimit(CommandLimit::Output),
            ManagerError::CommandLimit(CommandLimit::Deadline),
            ManagerError::DeploymentChanged,
            ManagerError::Deploying,
            ManagerError::NoAlternative,
            ManagerError::AlternativeNeedsConfirmation,
            ManagerError::AlternativeRejected,
            ManagerError::InUseElsewhere(vec![Uuid::nil()]),
            ManagerError::Forward(ForwardError::PortInUse),
            ManagerError::Forward(ForwardError::PermissionDenied),
            ManagerError::Forward(ForwardError::Bind(io::ErrorKind::AddrNotAvailable)),
        ]);
        errors.extend(connection_errors().into_iter().map(ManagerError::Profile));
        errors
    }

    fn import_failures() -> Vec<ImportFailure> {
        let mut failures: Vec<_> = [
            RejectedChoice::StalePreview,
            RejectedChoice::BadIndex,
            RejectedChoice::OverwriteTwice,
            RejectedChoice::KeyNotConfirmed,
        ]
        .into_iter()
        .map(ImportFailure::Choice)
        .collect();
        failures.extend(connection_errors().into_iter().map(ImportFailure::Connection));
        failures.extend(key_errors().into_iter().map(ImportFailure::Key));
        failures
    }

    fn source_errors() -> Vec<ImportError> {
        let file = PathBuf::from("/h/hosts.csv");
        vec![
            ImportError::NotFound(file.clone()),
            ImportError::Unreadable(file.clone()),
            ImportError::TooLarge(file.clone()),
            ImportError::NotUtf8(file.clone()),
            ImportError::Malformed {
                file: file.clone(),
                line: Some(3),
                message: "detail",
            },
            ImportError::Malformed {
                file,
                line: None,
                message: "detail",
            },
            ImportError::UnsupportedVersion(2),
        ]
    }

    fn backend_errors() -> Vec<BackendError> {
        let mut errors = vec![
            BackendError::DataDir(DataDirError::Locked),
            BackendError::DataDir(DataDirError::Io(io::Error::other("detail"))),
            BackendError::Io(io::Error::other("detail")),
            BackendError::ThemesUnreadable(PathBuf::from("/data/themes")),
            BackendError::LocalUserUnknown,
            BackendError::TerminalThread,
            BackendError::Unavailable,
            BackendError::InDataDir,
            BackendError::Staged(Box::new(BackendError::Vault(VaultError::Locked))),
        ];
        errors.extend(vault_errors().into_iter().map(BackendError::Vault));
        errors.extend(connection_errors().into_iter().map(BackendError::Connection));
        errors.extend(key_errors().into_iter().map(BackendError::Key));
        errors.extend(manager_errors().into_iter().map(BackendError::Manager));
        errors.extend(import_failures().into_iter().map(BackendError::Import));
        errors.extend(source_errors().into_iter().map(BackendError::Source));
        errors.extend(file_errors().into_iter().map(BackendError::File));
        errors
    }

    fn file_errors() -> Vec<FileError> {
        let mut errors: Vec<_> = [
            SftpError::NotFound,
            SftpError::PermissionDenied,
            SftpError::Unsupported,
            SftpError::Failure("detail".into()),
            SftpError::Protocol("detail".into()),
            SftpError::TooMany,
            SftpError::Timeout,
            SftpError::Closed,
        ]
        .into_iter()
        .map(FileError::Remote)
        .collect();
        errors.extend(
            [
                io::ErrorKind::NotFound,
                io::ErrorKind::PermissionDenied,
                io::ErrorKind::StorageFull,
                io::ErrorKind::Other,
            ]
            .into_iter()
            .map(FileError::Local),
        );
        errors.extend([
            FileError::Invalid("remote"),
            FileError::Exists,
            FileError::NotAFile,
            FileError::Busy,
            FileError::CannotReplace,
            FileError::SourceChanged,
            FileError::Mismatch,
            FileError::Unverified,
            FileError::Unconfirmed,
            FileError::TooMany,
        ]);
        errors.extend(manager_errors().into_iter().map(FileError::Connection));
        errors
    }

    fn prefixed(prefix: &str) -> BTreeSet<String> {
        source_messages().into_keys().filter(|id| id.starts_with(prefix)).collect()
    }

    #[test]
    fn every_variant_has_text() {
        let mut ids = BTreeSet::new();
        for error in backend_errors() {
            let text = error_text(&error);
            ids.insert(assert_complete(&text).to_owned());
            assert!(!text.render("en").contains("detail"), "{error:?}");
        }
        for error in [
            CloudError::Unauthorized,
            CloudError::TooLarge,
            CloudError::RateLimited { retry_after: 60 },
            CloudError::NotFound,
            CloudError::UpgradeRequired,
            CloudError::PlanRequired,
            CloudError::QuotaExceeded { retry_after: None },
            CloudError::TransferBusy { retry_after: 0 },
            CloudError::TransferBusy { retry_after: 60 },
            CloudError::Unavailable { retry_after: 60 },
            CloudError::InvalidCode,
            CloudError::CorruptBackup,
            CloudError::InvalidDevice,
            CloudError::InvalidBackup,
            CloudError::InvalidCiphertext,
            CloudError::BadRequest,
            CloudError::Server(500),
            CloudError::Network(rokan_https::HttpError::Timeout),
            CloudError::Format,
        ] {
            let mut text = Text::new(cloud_error(&error));
            if let CloudError::TransferBusy { retry_after: seconds @ 1.. } = error {
                text = text.arg("seconds", Arg::Str(seconds.to_string()));
            }
            ids.insert(assert_complete(&text).to_owned());
        }
        ids.extend(
            [
                "error-password-empty",
                "error-backup-password",
                "error-restore-stale",
                "error-key-revoke-first",
                "error-key-revoke-kept",
                "error-cloud-locked",
                "error-cloud-storage",
                "error-cloud-login",
                "error-cloud-changed",
                "error-cloud-refresh",
                "error-cloud-backup-missing",
                "error-access-paused",
            ]
            .map(str::to_owned),
        );
        let refusals = [
            ManagerError::DeploymentChanged,
            ManagerError::NoAlternative,
            ManagerError::AlternativeNeedsConfirmation,
            ManagerError::AlternativeRejected,
            ManagerError::InUseElsewhere(vec![Uuid::nil()]),
        ];
        let texts: BTreeSet<_> = refusals.iter().map(|e| manager_text(e).render("en")).collect();
        assert_eq!(texts.len(), refusals.len(), "{texts:?}");
        ids.remove("win-setup-key-mismatch");
        assert_eq!(ids, prefixed("error-"));
        let staged = error_text(&BackendError::Staged(Box::new(BackendError::Vault(VaultError::Backup(BackupError::Damaged))))).render("en");
        assert!(
            staged.starts_with(&error_text(&BackendError::Vault(VaultError::Backup(BackupError::Damaged))).render("en")),
            "{staged}"
        );
        let local_user = error_text(&BackendError::LocalUserUnknown);
        assert_eq!(local_user.render("en"), "Local username is unknown");
        assert_eq!(local_user.render("zh-Hans"), "本机用户名未知");
        let rendered = error_text(&BackendError::Source(ImportError::TooLarge("/h/hosts.csv".into()))).render("en");
        assert!(rendered.contains("/h/hosts.csv"), "{rendered}");

        let file = || "/h/.ssh/config".to_owned();
        let reasons = [
            (
                Incomplete::UnsupportedOption {
                    option: "ProxyCommand".into(),
                    file: file(),
                    line: 7,
                },
                vec!["ProxyCommand", "/h/.ssh/config", "7"],
            ),
            (
                Incomplete::UnknownOption {
                    option: "Frobnicate".into(),
                    file: file(),
                    line: 8,
                },
                vec!["Frobnicate", "/h/.ssh/config", "8"],
            ),
            (
                Incomplete::UnsupportedMatch {
                    criterion: "exec".into(),
                    file: file(),
                    line: 9,
                },
                vec!["exec", "/h/.ssh/config", "9"],
            ),
            (Incomplete::BadLine { file: file(), line: 10 }, vec!["/h/.ssh/config", "10"]),
            (Incomplete::IncludeFailed { file: file(), line: 11 }, vec!["/h/.ssh/config", "11"]),
            (
                Incomplete::UnresolvedToken {
                    option: "HostName".into(),
                    token: "%z".into(),
                },
                vec!["HostName", "%z"],
            ),
            (Incomplete::InvalidValue { field: "port".into() }, vec!["port"]),
            (Incomplete::UnknownField { field: "jump_list".into() }, vec!["jump_list"]),
            (Incomplete::NestedJump { hop: "bastion".into() }, vec!["bastion"]),
            (Incomplete::JumpNotImported { hop: "gate".into() }, vec!["gate"]),
            (Incomplete::MissingUser, vec![]),
            (Incomplete::NoAuthMethod, vec![]),
            (
                Incomplete::KeyUnusable {
                    path: "/h/.ssh/id_rsa".into(),
                    problem: KeyProblem::Format,
                },
                vec!["/h/.ssh/id_rsa"],
            ),
            (
                Incomplete::KeyNotFound {
                    fingerprint: "SHA256:abc".into(),
                },
                vec!["SHA256:abc"],
            ),
            (Incomplete::KeyAuthUnsupported, vec![]),
            (Incomplete::ProxyUnsupported, vec![]),
        ];
        let mut ids = BTreeSet::new();
        for (reason, parts) in &reasons {
            let text = incomplete_text(reason);
            ids.insert(assert_complete(&text).to_owned());
            let rendered = text.render("en");
            for part in parts {
                assert!(rendered.contains(part), "{rendered} lacks {part}");
            }
        }
        assert_eq!(ids.len(), 16);
        assert_eq!(ids, prefixed("incomplete-"));

        let problems = [
            KeyProblem::Missing,
            KeyProblem::Unreadable,
            KeyProblem::TooLarge,
            KeyProblem::Format,
            KeyProblem::Unsupported,
            KeyProblem::Certificate,
            KeyProblem::NeedsPassphrase,
            KeyProblem::BadPassphrase,
            KeyProblem::TooManyRounds,
            KeyProblem::Skipped,
            KeyProblem::Changed,
        ];
        for lang in ["en", "zh-Hans"] {
            let texts: BTreeSet<_> = problems
                .into_iter()
                .map(|problem| incomplete_text(&Incomplete::KeyUnusable { path: "k".into(), problem }).render(lang))
                .collect();
            assert_eq!(texts.len(), problems.len(), "{lang}: {texts:?}");
        }
    }
}
