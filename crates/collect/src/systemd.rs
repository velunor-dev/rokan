//! Parse only the complete services section. Reject oversized fields rather than shortening
//! a unit name. The description occupies the rest of the row and can contain spaces.

use crate::script::{first, quote, split};

const FIELD_LIMIT: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    pub unit: String,
    pub load: String,
    pub active: String,
    pub sub: String,
    pub description: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct UnitError;

pub fn services_script() -> String {
    r#"printf '\n==> services <==\n'
systemctl list-units --type=service --all --no-legend --no-pager --plain || exit $?
printf '\n==> version <==\n'
systemctl --version
printf '\n==> end <==\n'"#
        .to_owned()
}

pub fn services(output: &str) -> Vec<Service> {
    let sections = split(output).unwrap_or_default();
    first(&sections, "services").unwrap_or_default().lines().filter_map(service).collect()
}

pub fn service(line: &str) -> Option<Service> {
    let mut rest = line.trim_ascii();
    let mut column = || {
        let (field, tail) = rest.split_once([' ', '\t'])?;
        rest = tail.trim_ascii_start();
        Some(field)
    };
    let (unit, load, active, sub) = (column()?, column()?, column()?, column()?);
    if !valid_unit(unit, ".service")
        || [load, active, sub]
            .iter()
            .any(|field| field.len() > FIELD_LIMIT || !field.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'))
        || rest.is_empty()
        || rest.len() > FIELD_LIMIT
        || rest.contains(char::is_control)
    {
        return None;
    }
    Some(Service {
        unit: unit.into(),
        load: load.into(),
        active: active.into(),
        sub: sub.into(),
        description: rest.into(),
    })
}

pub fn valid_unit(unit: &str, suffix: &str) -> bool {
    unit.len() <= FIELD_LIMIT
        && !unit.starts_with('-')
        && unit.strip_suffix(suffix).is_some_and(|name| !name.is_empty())
        && unit.bytes().all(|b| b.is_ascii_alphanumeric() || b":_.@-".contains(&b))
}

pub fn template(unit: &str) -> bool {
    unit.rsplit_once('.').is_some_and(|(name, _)| name.ends_with('@'))
}

pub fn journal_script(unit: &str, lines: u32) -> Result<String, UnitError> {
    if !valid_unit(unit, ".service") {
        return Err(UnitError);
    }
    Ok(format!(
        "journalctl -u {} -n {} --no-pager -o short-iso",
        quote(unit),
        quote(&lines.to_string())
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_parse_and_skip_bad_lines() {
        let debian = r#"==> services <==
  cron.service                 loaded    active   running Regular background program processing daemon
  getty@tty1.service           loaded    active   running Getty on tty1
  systemd-modules-load.service loaded    active   exited  Load Kernel Modules
  syslog.service               not-found inactive dead    syslog.service

==> version <==
systemd 252 (252.38-1~deb12u1)
+PAM +AUDIT +SELINUX +APPARMOR +IMA +SMACK +SECCOMP
==> end <==
"#;
        let rows = services(debian);
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows[1],
            Service {
                unit: "getty@tty1.service".into(),
                load: "loaded".into(),
                active: "active".into(),
                sub: "running".into(),
                description: "Getty on tty1".into(),
            }
        );
        assert_eq!(rows[3].load, "not-found");
        let centos = format!(
            r#"==> services <==
  auditd.service                        loaded active   running Security Auditing Service
  bad.service loaded active
  no.socket loaded active running Wrong type
  --all.service loaded active running Option
  bad.service loaded active running {}
  long.service {} active running Oversized
  sshd.service                          loaded active   running OpenSSH  server daemon
  network.service                       loaded failed   failed  LSB: Bring up/down networking
==> version <==
systemd 219
+PAM +AUDIT +SELINUX +IMA -APPARMOR +SMACK
==> end <==
"#,
            "x".repeat(4097),
            "x".repeat(4097)
        );
        let rows = services(&centos);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].description, "OpenSSH  server daemon");
        assert_eq!(rows[2].active, "failed");
        assert!(services(debian.split_once("==> end <==").unwrap().0).is_empty());
    }

    #[test]
    fn unit_names_reject_globs_and_options() {
        for unit in [
            "*",
            "*.service",
            "--all",
            "--all.service",
            "-u.service",
            "a b.service",
            "a\nb.service",
            "a'.service",
            "a/b.service",
            ".service",
            "a.socket",
        ] {
            assert_eq!(journal_script(unit, 50), Err(UnitError), "{unit:?}");
        }
        assert_eq!(
            journal_script("app_2@node:3-a.service", 50).unwrap(),
            "journalctl -u 'app_2@node:3-a.service' -n '50' --no-pager -o short-iso"
        );
    }

    #[test]
    fn templates_have_no_instance() {
        assert!(template("getty@.service") && template("chrony-dnssrv@.timer"));
        assert!(!template("getty@tty1.service") && !template("a@b.timer") && !template("cron.service"));
    }
}
