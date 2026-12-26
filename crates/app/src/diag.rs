//! Native diagnostics entry points. Only application launches install the logger. Export is a
//! synchronous file operation for a background caller. Read the entire connection library
//! (jump IDs refer to other profiles) and fail closed if it cannot be read.

use crate::app::{App, AppError, failed};
use crate::backend::BackendError;
use rokan_core::connections::ConnectionProfile;
use rokan_core::diag::{self, Known, Level};
use rokan_core::ssh::FileError;
use std::net::IpAddr;
use std::path::Path;

#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[cfg_attr(feature = "uniffi", uniffi(name = "DiagnosticLogLevel"))]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn log_default_dir(home: String, development: bool) -> String {
    diag::default_dir(Path::new(&home), development).display().to_string()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn log_install(dir: String, banner: String) -> Result<(), AppError> {
    diag::install(Path::new(&dir), &banner).map_err(|e| failed(&BackendError::Io(e)))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn log_write(level: LogLevel, target: String, message: String) {
    let level = match level {
        LogLevel::Error => Level::Error,
        LogLevel::Warn => Level::Warn,
        LogLevel::Info => Level::Info,
        LogLevel::Debug => Level::Debug,
    };
    diag::log!(target: &target, level, "{message}");
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn log_set_verbose(on: bool) {
    diag::set_verbose(on);
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn log_verbose() -> bool {
    diag::verbose()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn log_dir() -> Option<String> {
    diag::dir().map(|dir| dir.display().to_string())
}

pub(crate) fn known(profiles: &[ConnectionProfile]) -> Known {
    let mut known = Known::default();
    for profile in profiles {
        known.hosts.push(profile.name.clone());
        known.users.push(profile.user.clone());
        for host in std::iter::once(&profile.host).chain(profile.proxy.iter().map(|proxy| &proxy.host)) {
            if host.parse::<IpAddr>().is_ok() {
                known.addrs.push(host.clone());
            } else {
                known.hosts.push(host.clone());
            }
        }
        if let Some(proxy) = &profile.proxy {
            known.users.extend(proxy.user.iter().cloned());
        }
    }
    known
}

fn export_error(error: BackendError) -> AppError {
    log::error!(target: "ui.error", "key=log-export-failed");
    failed(&error)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl App {
    pub fn export_log(&self, out: String, redact: bool) -> Result<(), AppError> {
        let dir = diag::dir().ok_or_else(|| export_error(BackendError::Unavailable))?;
        self.export_from(&dir, Path::new(&out), redact)
    }
}

impl App {
    fn export_from(&self, dir: &Path, out: &Path, redact: bool) -> Result<(), AppError> {
        let known = redact.then(|| self.core.backend.log_known()).transpose().map_err(export_error)?;
        diag::export(dir, out, known.as_ref()).map_err(|e| export_error(BackendError::File(FileError::Local(e.kind()))))
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::mock::MockScenario;
    use crate::testing::{add_with_route, make};
    use rokan_core::connections::AuthRef;
    use rokan_core::diag::Writer;
    use std::fs;

    #[tokio::test]
    async fn export_uses_saved_names_hosts_users_and_jump_profiles_outside_fields() {
        let (app, mock, _) = make(MockScenario::FirstRun).await;
        let jump = add_with_route(&mock, "gateway", "jump.example", vec![AuthRef::Agent], vec![]).await;
        add_with_route(&mock, "web", "192.0.2.11", vec![AuthRef::Agent], vec![jump.id]).await;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        let text = "failed jump.example gateway web 192.0.2.11 root";
        let writer = Writer::open(dir.path(), text).unwrap();
        writer.flush();
        app.export_from(dir.path(), &out, true).unwrap();
        let log = fs::read_to_string(&out).unwrap();
        assert!(log.contains("failed host-1 host-2 host-3 addr-1 user-1"));
        app.export_from(dir.path(), &out, false).unwrap();
        assert!(fs::read_to_string(out).unwrap().contains(text));
    }

    #[tokio::test]
    async fn export_without_installation_fails_without_creating_a_file() {
        let (app, _, _) = make(MockScenario::FirstRun).await;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        assert!(app.export_log(out.display().to_string(), true).is_err());
        assert!(!out.exists());
    }
}
