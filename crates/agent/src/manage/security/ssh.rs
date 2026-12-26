//! Keep the original and intended contents together in the private restore
//! directory. Each firewall operation owns a separate undo journal. The
//! connected port must survive this step, including when closing an old port.
//! Only global values are verified; Match blocks are reported separately.
use super::{firewall::Reader, *};
use std::fmt::Write;
use std::path::PathBuf;

const MAIN: &str = "ssh/sshd_config";
const DIR: &str = "ssh/sshd_config.d";
const OWN: &str = "ssh/sshd_config.d/00-rokan.conf";
const SOCKET: &str = "systemd/system/ssh.socket.d/rokan.conf";
const BEGIN: &str = "# BEGIN Rokan SSH\n";
const END: &str = "# END Rokan SSH\n";
type Edit = (PathBuf, Option<String>, String);
type Backup = (SocketMode, Vec<Edit>, Vec<u16>);

fn configs(m: &Manager) -> Result<Vec<PathBuf>, ManageError> {
    let mut result = vec![];
    let dir = m.etc.join(DIR);
    if dir.try_exists().map_err(file_error)? {
        files::trusted(&dir).map_err(file_error)?;
        for e in fs::read_dir(dir).map_err(file_error)? {
            let e = e.map_err(file_error)?;
            if e.path().extension().is_some_and(|s| s == "conf") {
                result.push(Path::new(DIR).join(e.file_name()));
            }
        }
    }
    result.sort();
    Ok(result)
}
fn text(m: &Manager, path: &Path) -> Result<Option<String>, ManageError> {
    super::read(&m.etc.join(path))?
        .map(|b| String::from_utf8(b).map_err(|_| ManageError::Invalid))
        .transpose()
}
fn directive(line: &str, key: &str) -> bool {
    line.trim_start().split([' ', '\t', '=']).next().is_some_and(|s| s.eq_ignore_ascii_case(key))
}
fn active(reader: &Reader<'_>, unit: &str) -> Result<bool, ManageError> {
    match reader.text(Program::Systemctl, &["is-active", unit]) {
        Ok(s) => Ok(s.trim() == "active"),
        Err(ManageError::Failed { .. } | ManageError::Unavailable { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}
fn sorted(mut ports: Vec<u16>) -> Vec<u16> {
    ports.sort_unstable();
    ports.dedup();
    ports
}
pub(in crate::manage) fn read(m: &Manager) -> Result<SshState, ManageError> {
    effective(&Reader {
        manager: m,
        deadline: std::time::Instant::now() + m.limits.timeout,
    })
}
fn effective(reader: &Reader<'_>) -> Result<SshState, ManageError> {
    let m = reader.manager;
    let output = reader.text(Program::Sshd, &["-T"])?;
    let values = |key: &'static str| {
        output.lines().filter_map(move |line| {
            let (k, v) = line.split_once(' ')?;
            (k == key).then_some(v.trim())
        })
    };
    let flag = |k| match values(k).next() {
        Some("yes") => Ok(true),
        Some("no") => Ok(false),
        _ => Err(ManageError::Invalid),
    };
    let root = match values("permitrootlogin").next() {
        Some("yes") => RootLogin::Yes,
        Some("no") => RootLogin::No,
        Some("prohibit-password" | "without-password") => RootLogin::ProhibitPassword,
        _ => return Err(ManageError::Invalid),
    };
    let mut ports = values("port")
        .map(str::parse::<u16>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| ManageError::Invalid)?;
    let socket = if active(reader, "ssh.socket")? {
        let listen = reader.text(Program::Systemctl, &["show", "ssh.socket", "--property=Listen", "--value"])?;
        ports = listen
            .split_ascii_whitespace()
            .filter_map(|v| v.rsplit(':').next()?.parse::<u16>().ok())
            .collect();
        if ["usr/lib", "lib"]
            .iter()
            .any(|base| m.etc.with_file_name(base).join("systemd/system-generators/sshd-socket-generator").is_file())
        {
            SocketMode::Generator
        } else {
            SocketMode::Override
        }
    } else {
        SocketMode::None
    };
    if ports.is_empty() || ports.contains(&0) {
        return Err(ManageError::Invalid);
    }
    let mut matches = false;
    for path in std::iter::once(PathBuf::from(MAIN)).chain(configs(m)?) {
        if text(m, &path)?.is_some_and(|v| v.lines().any(|l| directive(l, "Match"))) {
            matches = true;
            break;
        }
    }
    Ok(SshState {
        effective: SshSettings {
            ports: sorted(ports),
            password: flag("passwordauthentication")?,
            pubkey: flag("pubkeyauthentication")?,
            root,
        },
        kbd_interactive: flag("kbdinteractiveauthentication").or_else(|_| flag("challengeresponseauthentication"))?,
        matches,
        socket,
        selinux: fs::read_to_string(m.selinux.join("enforce")).is_ok_and(|s| s.trim() == "1"),
        semanage: Program::Semanage.installed(&m.limits),
    })
}

fn edits(m: &Manager, settings: &SshSettings, ports_changed: bool, socket: SocketMode) -> Result<Vec<Edit>, ManageError> {
    files::trusted(&m.etc.join("ssh")).map_err(file_error)?;
    let original = text(m, Path::new(MAIN))?.ok_or(ManageError::NotFound)?;
    let (old_block, body) = if let Some(rest) = original.strip_prefix(BEGIN) {
        rest.split_once(END).ok_or(ManageError::Invalid)?
    } else {
        ("", original.as_str())
    };
    let include = body
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .is_some_and(|l| directive(l, "Include") && l.split_ascii_whitespace().nth(1) == Some("/etc/ssh/sshd_config.d/*.conf"));
    let mut changes = vec![];
    let mut generated = String::new();
    if include {
        files::trusted(&m.etc.join(DIR)).map_err(file_error)?;
    }
    let own = text(m, Path::new(OWN))?;
    if ports_changed {
        for p in &settings.ports {
            writeln!(generated, "Port {p}").unwrap();
        }
    } else {
        for line in old_block
            .lines()
            .chain(own.as_deref().unwrap_or_default().lines())
            .filter(|l| directive(l, "Port"))
        {
            writeln!(generated, "{line}").unwrap();
        }
    }
    let yes = |v| if v { "yes" } else { "no" };
    let root = match settings.root {
        RootLogin::Yes => "yes",
        RootLogin::No => "no",
        RootLogin::ProhibitPassword => "prohibit-password",
    };
    writeln!(
        generated,
        "PasswordAuthentication {0}\nKbdInteractiveAuthentication {0}\nPubkeyAuthentication {1}\nPermitRootLogin {root}",
        yes(settings.password),
        yes(settings.pubkey)
    )
    .unwrap();
    let comment = |s: &str| {
        let mut out = String::new();
        for line in s.split_inclusive('\n') {
            if ports_changed && directive(line, "Port") {
                out.push_str("# Rokan: ");
            }
            out.push_str(line);
        }
        out
    };
    let mut main = comment(body);
    if include {
        changes.push((OWN.into(), own, generated));
    } else {
        main = format!("{BEGIN}{generated}{END}{main}");
    }
    if main != original {
        changes.push((MAIN.into(), Some(original), main));
    }
    if ports_changed {
        for path in configs(m)? {
            if include && path == Path::new(OWN) {
                continue;
            }
            let old = text(m, &path)?.ok_or(ManageError::Conflict)?;
            let new = comment(&old);
            if new != old {
                changes.push((path, Some(old), new));
            }
        }
        if socket == SocketMode::Override {
            let mut out = String::from("[Socket]\nListenStream=\n");
            for p in &settings.ports {
                writeln!(out, "ListenStream={p}").unwrap();
            }
            changes.push((SOCKET.into(), text(m, Path::new(SOCKET))?, out));
        }
    }
    Ok(changes)
}

fn changes(change: &SshChange) -> impl DoubleEndedIterator<Item = FirewallChange> + '_ {
    change
        .open
        .iter()
        .map(|&port| FirewallChange::Add {
            rule: Rule {
                direction: Direction::In,
                ports: vec![PortRange { from: port, to: port }],
                protocol: Some(RuleProtocol::Tcp),
                source: None,
                action: RuleAction::Allow,
                label: None,
                comment: None,
            },
            first: true,
        })
        .chain(change.close.iter().cloned().map(|rule| FirewallChange::Delete { rule }))
}
fn check(settings: &SshSettings, link: &SshLink) -> Result<(), ManageError> {
    use LoginMethod::*;
    let password = matches!(link.method, Password | KeyboardInteractive);
    let reason = if password && !settings.password {
        SettingLockout::Password
    } else if link.method == Publickey && !settings.pubkey {
        SettingLockout::Pubkey
    } else if link.user == "root" && (settings.root == RootLogin::No || password && settings.root == RootLogin::ProhibitPassword) {
        SettingLockout::Root
    } else {
        return Ok(());
    };
    Err(ManageError::SshSettingLockout { reason })
}
pub(in crate::manage) fn backup(m: &Manager, dir: &Path, change: &mut SshChange, link: &SshLink) -> Result<Option<FirewallKind>, ManageError> {
    let s = &mut change.settings;
    check(s, link)?;
    s.ports = sorted(std::mem::take(&mut s.ports));
    if link.user.is_empty() || s.ports.contains(&0) || !s.ports.contains(&link.port) {
        return Err(ManageError::Invalid);
    }
    let state = read(m)?;
    let old = &state.effective.ports;
    let changed = &s.ports != old;
    let added: Vec<_> = s.ports.iter().copied().filter(|p| !old.contains(p)).collect();
    if changed && state.selinux && !state.semanage {
        return Err(ManageError::Failed {
            message: "Install policycoreutils-python-utils (semanage) before changing SSH ports.".into(),
        });
    }
    if change.open.iter().any(|p| !added.contains(p))
        || change.close.iter().any(|r| {
            r.direction != Direction::In
                || !matches!(r.action, RuleAction::Allow | RuleAction::Limit)
                || r.protocol == Some(RuleProtocol::Udp)
                || !matches!(r.ports.as_slice(),[p] if p.from==p.to&&old.contains(&p.from)&&!s.ports.contains(&p.from))
        })
    {
        return Err(ManageError::Invalid);
    }
    let edits = edits(m, s, changed, state.socket)?;
    files::private_dir(dir)?;
    let mut kind = None;
    if changed {
        let fw = firewall::snapshot(m, Some(link))?;
        if fw.enabled {
            change.open = added
                .iter()
                .copied()
                .filter(|&p| {
                    !fw.entries
                        .iter()
                        .any(|e| matches!(e,FirewallEntry::Rule{rule,..} if firewall::allows(rule,&SshLink{port:p,..link.clone()})))
                })
                .collect();
            for (i, mut op) in changes(change).enumerate() {
                kind = Some(firewall::backup(m, &dir.join(i.to_string()), &mut op, Some(link), false)?);
            }
        } else {
            change.open.clear();
            if !change.close.is_empty() {
                return Err(ManageError::Conflict);
            }
        }
    }
    let se = if state.selinux { added } else { vec![] };
    let record: Backup = (state.socket, edits, se);
    files::atomic_write(&dir.join("ssh.json"), &serde_json::to_vec(&record).map_err(|_| ManageError::Invalid)?, None).map_err(file_error)?;
    Ok(kind)
}
fn record(dir: &Path) -> Result<Backup, ManageError> {
    let data = fs::read(dir.join("ssh.json")).map_err(file_error)?;
    serde_json::from_slice(&data).map_err(|_| ManageError::Invalid)
}
fn reload(reader: &Reader<'_>, socket: SocketMode) -> Result<(), ManageError> {
    reader.text(Program::Sshd, &["-t"])?;
    if socket != SocketMode::None {
        reader.text(Program::Systemctl, &["daemon-reload"])?;
        reader.text(Program::Systemctl, &["restart", "ssh.socket"])?;
        reader.text(Program::Systemctl, &["restart", "ssh.service"])?;
    } else {
        let unit = if active(reader, "ssh.service")? { "ssh.service" } else { "sshd.service" };
        reader.text(Program::Systemctl, &["reload", unit])?;
    }
    Ok(())
}
fn semanage(reader: &Reader<'_>, op: &str, p: u16) -> Result<(), ManageError> {
    reader
        .text(Program::Semanage, &["port", op, "-t", "ssh_port_t", "-p", "tcp", &p.to_string()])
        .map(drop)
}
pub(in crate::manage) fn apply(reader: &Reader<'_>, dir: &Path, kind: Option<FirewallKind>, change: &SshChange, permanent: bool) -> Result<(), ManageError> {
    let m = reader.manager;
    let (socket, edits, ports) = record(dir)?;
    if !permanent {
        for (path, old, new) in edits {
            reader.limits()?;
            let dest = m.etc.join(&path);
            if path == Path::new(SOCKET) && !dest.parent().unwrap().exists() {
                files::dir_mode(dest.parent().unwrap(), 0o755, None).map_err(file_error)?;
            }
            if text(m, &path)? != old {
                return Err(ManageError::Conflict);
            }
            files::under_parent(&dest, |p| files::atomic_write(p, new.as_bytes(), p.metadata().ok().as_ref())).map_err(file_error)?;
        }
        for port in ports {
            let marker = dir.join(format!("se-{port}"));
            files::atomic_write(&marker, b"", None).map_err(file_error)?;
            if let Err(e) = semanage(reader, "-a", port) {
                replace(&marker, None)?;
                return Err(e);
            }
        }
    }
    for (i, op) in changes(change).enumerate() {
        firewall::apply(reader, &dir.join(i.to_string()), kind, &op, None, permanent)?;
    }
    if !permanent {
        reload(reader, socket)?;
        let state = effective(reader)?;
        if state.effective != change.settings || state.kbd_interactive != change.settings.password {
            let setting = if state.effective.ports != change.settings.ports {
                "port"
            } else if state.effective.password != change.settings.password || state.kbd_interactive != change.settings.password {
                "password"
            } else if state.effective.pubkey != change.settings.pubkey {
                "pubkey"
            } else {
                "root"
            };
            return Err(ManageError::SshOverridden {
                setting: setting.into(),
                files: configs(m)?
                    .iter()
                    .filter(|p| p.as_path() != Path::new(OWN))
                    .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                    .collect(),
            });
        }
    }
    Ok(())
}
pub(in crate::manage) fn restore(reader: &Reader<'_>, dir: &Path, kind: Option<FirewallKind>, change: &SshChange) -> Result<bool, ManageError> {
    let m = reader.manager;
    let (socket, edits, ports) = record(dir)?;
    let mut result = Ok(());
    for (path, old, new) in edits {
        let restore = || {
            let current = text(m, &path)?;
            if current == old {
                return Ok(());
            }
            if current.as_deref() != Some(&new) {
                return Err(ManageError::Conflict);
            }
            replace(&m.etc.join(path), old.as_deref().map(str::as_bytes))
        };
        result = result.and(restore());
    }
    let mut other = false;
    for (i, op) in changes(change).enumerate() {
        result = result.and(firewall::restore(reader, &dir.join(i.to_string()), kind, &op).map(|changed| other |= changed));
    }
    result = result.and(reload(reader, socket));
    for port in ports {
        let marker = dir.join(format!("se-{port}"));
        if marker.try_exists().map_err(file_error)? {
            result = result.and(semanage(reader, "-d", port).and_then(|()| replace(&marker, None)));
        }
    }
    result.map(|()| other)
}
