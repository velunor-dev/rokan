//! Certbot alone owns the renewal timeout and termination grace. Reload under
//! the nginx write lock only if the live certificate changed and is referenced.

use crate::manage::{
    job::{Job, View},
    sites::apply,
};
use rokan_collect::manage::{ManageError, ManageReply, NginxRead, Reload, RenewChunk, RenewMode, RenewOutcome};
use std::process::Command;
use std::time::Duration;

use super::{Manager, Sources, certbot, nginx_sources, x509};
use crate::exec::{self, Program};
use crate::manage::Reply;
use crate::serve::{Operation, lock};

pub(crate) struct Renewal {
    job: Job<RenewChunk>,
    pub(crate) timeout: Duration,
    pub(crate) grace: Duration,
}

impl Default for Renewal {
    fn default() -> Self {
        Self {
            job: Job::default(),
            timeout: Duration::from_secs(600),
            grace: Duration::from_secs(30),
        }
    }
}

impl Renewal {
    pub(crate) fn running(&self) -> bool {
        self.job.running()
    }
    pub(crate) fn stop(&self) {
        self.job.finish(true)
    }
    pub(crate) fn view(&self, op: &mut Operation<'_>) -> Reply {
        self.job.view(op, |view| {
            let (data, truncated) = match view {
                View::Idle => (RenewChunk::Idle, false),
                View::State(chunk) => (chunk.clone(), false),
                View::Output { text, truncated } => (RenewChunk::Output { text }, truncated),
                View::Slow => return Vec::new(),
            };
            ManageReply::Data { data, truncated }.encode().unwrap_or_default()
        })
    }

    pub(crate) fn start(&self, name: String, mode: RenewMode, manager: &Manager) -> Result<(), ManageError> {
        if self.running() {
            return Err(ManageError::Busy);
        }
        manager.limits.check()?;
        let path = certbot::validate(manager, &name, mode)?;
        if !certbot::installed(manager) {
            return Err(ManageError::UNAVAILABLE);
        }
        let limits = &manager.limits;
        let manager = manager.clone();
        let (timeout, grace) = (self.timeout, self.grace);
        self.job.start(limits, RenewChunk::Started { name: name.clone(), mode }, move |output| {
            use RenewOutcome::*;
            let mut command = Command::new(Program::Certbot.name());
            command.env_clear().env("PATH", &manager.limits.path).env("LC_ALL", "C").args([
                "renew",
                "--cert-name",
                &name,
                "--non-interactive",
                "--no-random-sleep-on-renew",
            ]);
            match mode {
                RenewMode::Normal => {}
                RenewMode::Test => {
                    command.arg("--dry-run");
                }
                RenewMode::Force => {
                    command.arg("--force-renewal");
                }
            }
            let before = x509::read(&path).ok().map(|c| c.fingerprint);
            let mut reload = None;
            let mut code = None;
            let outcome = match output.execute(command, Some((&manager, timeout, grace))) {
                Err(error) => {
                    output.append(error.to_string().as_bytes());
                    Failed
                }
                Ok((status, timed_out)) => {
                    code = status.code();
                    if timed_out {
                        TimedOut
                    } else if !status.success() {
                        Failed
                    } else if mode == RenewMode::Test {
                        Passed
                    } else if let (Some(before), Ok(after)) = (before, x509::read(&path)) {
                        if before != after.fingerprint {
                            reload = reload_nginx(&manager, &after.fingerprint);
                            Renewed
                        } else {
                            NotDue
                        }
                    } else {
                        Failed
                    }
                }
            };
            RenewChunk::Done {
                name,
                mode,
                outcome,
                code,
                reload,
            }
        })
    }
}

fn reload_nginx(manager: &Manager, fingerprint: &str) -> Option<Reload> {
    let _guard = lock(&manager.nginx_write);
    let reservation = apply::reservation(manager);
    if reservation.is_err() || apply::pending(manager) {
        return Some(Reload::Failed {
            message: ManageError::Busy.word().into(),
        });
    }
    let mut sources = Sources::new();
    if nginx_sources(crate::manage::nginx::scan(manager), &mut sources) != NginxRead::Read
        || !sources.keys().any(|path| x509::read(path).is_ok_and(|c| c.fingerprint == fingerprint))
    {
        return None;
    }
    let systemctl = |action: &str| exec::run(Program::Systemctl, &[action.as_ref(), "nginx".as_ref()], manager.limits.clone());
    let result = systemctl("is-active").and_then(|status| {
        if status.status.code() == Some(3) {
            return Ok(Reload::NotRunning);
        }
        if exec::checked(status)?.stdout.trim_ascii() != b"active" {
            return Ok(Reload::NotRunning);
        }
        exec::checked(systemctl("reload")?)?;
        Ok(Reload::Done)
    });
    Some(result.unwrap_or_else(|error| Reload::Failed {
        message: match error {
            ManageError::Failed { message } if !message.is_empty() => message,
            _ => error.word().into(),
        },
    }))
}
