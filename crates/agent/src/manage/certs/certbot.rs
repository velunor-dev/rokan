use std::fs;
use std::path::PathBuf;

use rokan_collect::manage::{AutoRenew, Certbot, ManageError, RenewMode};

use super::{Manager, Sources, read_file};
use crate::exec::{self, Program};
use crate::manage::{cron, file_error};

pub(super) fn installed(manager: &Manager) -> bool {
    Program::Certbot.installed(&manager.limits)
}

pub(super) fn version(manager: &Manager) -> Option<String> {
    if !installed(manager) {
        return None;
    }
    let output = exec::run(Program::Certbot, &["--version".as_ref()], manager.limits.clone());
    let version = output
        .as_ref()
        .ok()
        .filter(|out| out.status.success() && !out.truncated)
        .and_then(|out| std::str::from_utf8(&out.stdout).ok())
        .and_then(|line| line.trim().strip_prefix("certbot "))
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()) && !v.contains(char::is_whitespace));
    Some(version.unwrap_or_default().to_owned())
}

fn scheduled(text: &str, file: bool) -> bool {
    text.lines().any(|line| {
        let cron::Line::Entry { command, paused: false, .. } = cron::parse(line, file) else {
            return false;
        };
        let mut words = command.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        words.clone().any(|w| w == "certbot") && words.any(|w| w == "renew")
    })
}

fn auto(manager: &Manager) -> AutoRenew {
    for timer in ["certbot.timer", "certbot-renew.timer", "snap.certbot.renew.timer"] {
        if exec::run(Program::Systemctl, &["is-enabled".as_ref(), timer.as_ref()], manager.limits.clone())
            .is_ok_and(|out| out.status.success() && out.stdout.trim_ascii() == b"enabled")
        {
            return AutoRenew::Enabled { by: timer.into() };
        }
    }
    if exec::crontab(None, manager.limits.clone()).is_ok_and(|data| scheduled(&String::from_utf8_lossy(&data), false)) {
        return AutoRenew::Enabled { by: "root crontab".into() };
    }
    if let Ok(files) = cron::cron_files(manager) {
        for name in files {
            let path = manager.cron_dir.join(name);
            if cron::file(&path).is_ok_and(|(text, _)| scheduled(&text, true)) {
                return AutoRenew::Enabled {
                    by: path.display().to_string(),
                };
            }
        }
    }
    AutoRenew::NotFound
}

fn lets_encrypt(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    if !matches!(scheme, "https" | "http") {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.split_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => host,
        Some(_) => return false,
        None => authority,
    };
    host.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.')) && host.to_ascii_lowercase().ends_with(".api.letsencrypt.org")
}

fn config(manager: &Manager, name: &str, auto: AutoRenew) -> Certbot {
    let path = manager.etc.join("letsencrypt/renewal").join(format!("{name}.conf"));
    let mut info = Certbot {
        name: name.into(),
        authenticator: String::new(),
        hooks: false,
        auto,
        test_available: false,
    };
    let Ok(data) = read_file(&path, rokan_collect::BODY_LIMIT) else {
        info.test_available = matches!(path.try_exists(), Ok(false));
        return info;
    };
    let Ok(text) = std::str::from_utf8(&data) else { return info };
    let mut auth_hook = false;
    info.test_available = true;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.split('#').next().unwrap_or_default().trim().trim_matches(['\'', '"']);
        match key.trim() {
            "authenticator" => info.authenticator = value.to_owned(),
            "server" => info.test_available &= lets_encrypt(value),
            "manual_auth_hook" | "manual_cleanup_hook" | "pre_hook" | "post_hook" | "renew_hook" | "deploy_hook" if !value.is_empty() => {
                info.hooks = true;
                auth_hook |= key.trim() == "manual_auth_hook";
            }
            _ => {}
        }
    }
    if info.authenticator == "manual" && !auth_hook {
        info.auto = AutoRenew::Impossible;
    }
    info
}

pub(super) fn validate(manager: &Manager, name: &str, mode: RenewMode) -> Result<PathBuf, ManageError> {
    if matches!(name, "" | "." | "..") || name.starts_with('-') || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) {
        return Err(ManageError::Invalid);
    }
    let dir = manager.etc.join("letsencrypt/live").join(name);
    if !dir.symlink_metadata().map_err(file_error)?.is_dir() {
        return Err(ManageError::NotFound);
    }
    if mode == RenewMode::Test && !config(manager, name, AutoRenew::NotFound).test_available {
        return Err(ManageError::Invalid);
    }
    Ok(dir.join("cert.pem"))
}

pub(super) fn collect(manager: &Manager, sources: &mut Sources) -> Result<(), ManageError> {
    let dir = match fs::read_dir(manager.etc.join("letsencrypt/live")) {
        Ok(dir) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(file_error(e)),
    };
    let mut scheduled = None;
    let mut remaining = rokan_collect::REPLY_LIMIT;
    for entry in dir {
        let entry = entry.map_err(file_error)?;
        if !entry.file_type().map_err(file_error)?.is_dir() {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        manager.limits.check()?;
        let path = entry.path().join("cert.pem");
        remaining = remaining.checked_sub(path.as_os_str().len()).ok_or(ManageError::Invalid)?;
        let auto = scheduled.get_or_insert_with(|| auto(manager));
        sources.entry(path).or_default().certbot = Some(config(manager, &name, auto.clone()));
    }
    Ok(())
}
