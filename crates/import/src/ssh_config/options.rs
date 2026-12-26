//! Map evaluated SSH settings to import records. Follow OpenSSH 10 precedence. Most options
//! keep the first value, identity and certificate paths accumulate, and ProxyJump none still
//! permits a later ProxyCommand. Even a failed or disabled IdentityFile suppresses default
//! keys.
//!
//! Rokan controls host trust independently of imported flags. Reject relative paths and
//! unsupported tokens without leaking trailing text. User expansion and service-name ports are
//! unsupported. An unsupported agent variable falls back to the default agent and host-bound
//! authentication cannot be enforced.
//!
//! Reject the entire route on a nested or invalid hop. Never retain malformed jump text since a
//! user field could contain a password.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::{AuthSpec, Batch, ImportError, Incomplete, Origin, Record, SkipReason, Skipped, Source, clean_name, clean_user, ignore, push_new, valid_host};

use super::SshEnv;
use super::eval::{Evaluated, Preset, Setting, evaluate, expand_hostname, matches_any};
use super::read::{self, Config, absolute_in, separator};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    HostName,
    Port,
    User,
    IdentityFile,
    CertificateFile,
    IdentitiesOnly,
    IdentityAgent,
    ProxyJump,
    ProxyCommand,
    Pubkey,
    Password,
    KbdInteractive,
    Preferred,
    KnownHosts,
    IgnoreUnknown,
    Feature,
    Canonicalize,
    Pkcs11,
    AddressFamily,
    Algorithms,
    Unsupported,
    Ignored,
}

const OPTIONS: [(&str, Kind); 41] = [
    ("HostName", Kind::HostName),
    ("Port", Kind::Port),
    ("User", Kind::User),
    ("IdentityFile", Kind::IdentityFile),
    ("CertificateFile", Kind::CertificateFile),
    ("IdentitiesOnly", Kind::IdentitiesOnly),
    ("IdentityAgent", Kind::IdentityAgent),
    ("ProxyJump", Kind::ProxyJump),
    ("ProxyCommand", Kind::ProxyCommand),
    ("PubkeyAuthentication", Kind::Pubkey),
    ("PasswordAuthentication", Kind::Password),
    ("KbdInteractiveAuthentication", Kind::KbdInteractive),
    ("ChallengeResponseAuthentication", Kind::KbdInteractive),
    ("PreferredAuthentications", Kind::Preferred),
    ("UserKnownHostsFile", Kind::KnownHosts),
    ("IgnoreUnknown", Kind::IgnoreUnknown),
    ("GSSAPIAuthentication", Kind::Feature),
    ("HostbasedAuthentication", Kind::Feature),
    ("ProxyUseFdpass", Kind::Feature),
    ("StrictHostKeyChecking", Kind::Ignored),
    ("CheckHostIP", Kind::Ignored),
    ("BatchMode", Kind::Ignored),
    ("CanonicalizeHostname", Kind::Canonicalize),
    ("PKCS11Provider", Kind::Pkcs11),
    ("AddressFamily", Kind::AddressFamily),
    ("HostKeyAlgorithms", Kind::Algorithms),
    ("KexAlgorithms", Kind::Algorithms),
    ("Ciphers", Kind::Algorithms),
    ("MACs", Kind::Algorithms),
    ("PubkeyAcceptedAlgorithms", Kind::Algorithms),
    ("PubkeyAcceptedKeyTypes", Kind::Algorithms),
    ("CASignatureAlgorithms", Kind::Algorithms),
    ("RequiredRSASize", Kind::Unsupported),
    ("RefuseConnection", Kind::Unsupported),
    ("BindAddress", Kind::Unsupported),
    ("BindInterface", Kind::Unsupported),
    ("GlobalKnownHostsFile", Kind::Unsupported),
    ("HostKeyAlias", Kind::Unsupported),
    ("KnownHostsCommand", Kind::Unsupported),
    ("RevokedHostKeys", Kind::Unsupported),
    ("SecurityKeyProvider", Kind::Unsupported),
];

const IGNORED: [&str; 61] = [
    "AddKeysToAgent",
    "CanonicalDomains",
    "CanonicalizeFallbackLocal",
    "CanonicalizeMaxDots",
    "CanonicalizePermittedCNAMEs",
    "ChannelTimeout",
    "ClearAllForwardings",
    "Compression",
    "ConnectionAttempts",
    "ConnectTimeout",
    "ControlMaster",
    "ControlPath",
    "ControlPersist",
    "DynamicForward",
    "EnableEscapeCommandline",
    "EnableSSHKeysign",
    "EscapeChar",
    "ExitOnForwardFailure",
    "FingerprintHash",
    "ForkAfterAuthentication",
    "ForwardAgent",
    "ForwardX11",
    "ForwardX11Timeout",
    "ForwardX11Trusted",
    "GatewayPorts",
    "GSSAPIDelegateCredentials",
    "HashKnownHosts",
    "HostbasedAcceptedAlgorithms",
    "IPQoS",
    "LocalCommand",
    "LocalForward",
    "LogLevel",
    "LogVerbose",
    "NoHostAuthenticationForLocalhost",
    "NumberOfPasswordPrompts",
    "ObscureKeystrokeTiming",
    "PermitLocalCommand",
    "PermitRemoteOpen",
    "RekeyLimit",
    "RemoteCommand",
    "RemoteForward",
    "RequestTTY",
    "SendEnv",
    "ServerAliveCountMax",
    "ServerAliveInterval",
    "SessionType",
    "SetEnv",
    "StdinNull",
    "StreamLocalBindMask",
    "StreamLocalBindUnlink",
    "SyslogFacility",
    "Tag",
    "TCPKeepAlive",
    "Tunnel",
    "TunnelDevice",
    "UpdateHostKeys",
    "UseKeychain",
    "VerifyHostKeyDNS",
    "VisualHostKey",
    "WarnWeakCrypto",
    "XAuthLocation",
];

const DEFAULT_KEYS: [&str; 5] = ["id_rsa", "id_ecdsa", "id_ecdsa_sk", "id_ed25519", "id_ed25519_sk"];

struct Chosen<'s> {
    name: &'static str,
    kind: Kind,
    setting: &'s Setting,
}

struct Mapped {
    record: Record,
    jump: Option<String>,
    routed: bool,
}

struct Tokens<'a> {
    os: &'a str,
    home: &'a Path,
    host: &'a str,
    alias: &'a str,
    port: u16,
    user: &'a str,
    local_user: &'a str,
}

enum Hop {
    Existing(usize),
    New(Box<Record>),
}

pub fn import(env: &SshEnv) -> Result<Batch, ImportError> {
    let config = read::load(env)?;
    let mut batch = Batch {
        source: Source::SshConfig,
        records: Vec::new(),
        skipped: Vec::new(),
    };
    let mut aliases = HashMap::new();
    let mut jumps = Vec::new();
    let mut routed = Vec::new();
    for (alias, origin) in config.aliases() {
        match map(&config, env, &alias, &Preset::default(), &alias, &origin) {
            Ok(mapped) => {
                aliases.insert(alias, batch.records.len());
                jumps.push(mapped.jump);
                routed.push(mapped.routed);
                batch.records.push(mapped.record);
            }
            Err(skipped) => batch.skipped.push(skipped),
        }
    }
    for (target, jump) in jumps.into_iter().enumerate() {
        let Some(jump) = jump else { continue };
        let origin = batch.records[target].origin.clone();
        match hops(&config, env, &jump, &origin, &aliases, &routed) {
            Ok(hops) => {
                let mut indices = Vec::with_capacity(hops.len());
                for hop in hops {
                    indices.push(match hop {
                        Hop::Existing(index) => index,
                        Hop::New(record) => match (0..batch.records.len()).find(|&index| !routed[index] && batch.records[index].same_connection(&record)) {
                            Some(index) => index,
                            None => {
                                routed.push(false);
                                batch.records.push(*record);
                                batch.records.len() - 1
                            }
                        },
                    });
                }
                batch.records[target].jump = indices;
            }
            Err(reasons) => reasons.into_iter().for_each(|reason| push_new(&mut batch.records[target].incomplete, reason)),
        }
    }
    log::debug!(target: "import", "parsed source={:?} records={} skipped={}", batch.source, batch.records.len(), batch.skipped.len());
    Ok(batch)
}

fn hops(config: &Config, env: &SshEnv, jump: &str, origin: &Origin, aliases: &HashMap<String, usize>, routed: &[bool]) -> Result<Vec<Hop>, Vec<Incomplete>> {
    let invalid = || vec![Incomplete::InvalidValue { field: "ProxyJump".to_owned() }];
    let parsed = jump.split(',').map(parse_hop).collect::<Option<Vec<_>>>().ok_or_else(invalid)?;
    let mut found = Vec::new();
    let mut nested = Vec::new();
    for (text, (user, host, port)) in jump.split(',').zip(parsed) {
        let (hop, hop_routed) = match aliases.get(text) {
            Some(&index) if user.is_none() && port.is_none() => (Hop::Existing(index), routed[index]),
            _ => {
                let preset = Preset {
                    user: user.map(str::to_owned),
                    port,
                };
                let mapped = map(config, env, host, &preset, text, origin).map_err(|_| invalid())?;
                (Hop::New(Box::new(mapped.record)), mapped.routed)
            }
        };
        if hop_routed {
            nested.push(Incomplete::NestedJump { hop: text.to_owned() });
        } else {
            found.push(hop);
        }
    }
    if nested.is_empty() { Ok(found) } else { Err(nested) }
}

fn parse_hop(text: &str) -> Option<(Option<&str>, &str, Option<u16>)> {
    let (uri, rest) = text.strip_prefix("ssh://").map_or((false, text), |rest| (true, rest));
    let (user, address) = rest.rsplit_once('@').map_or((None, rest), |(user, address)| (Some(user), address));
    let (host, port) = match address.strip_prefix('[') {
        Some(inner) => inner.split_once(']')?,
        None => address.split_at(address.find(':').unwrap_or(address.len())),
    };
    let port = match port {
        "" => None,
        port => Some(port.strip_prefix(':')?.parse().ok().filter(|&port| port != 0)?),
    };
    let domain = !host.starts_with(['.', '-']) && !host.contains("..") && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    let user_ok = user.is_none_or(|user| !user.is_empty() && !user.contains(':'));
    (user_ok && !host.is_empty() && valid_host(host) && (!uri || domain)).then_some((user, host, port))
}

fn map(config: &Config, env: &SshEnv, alias: &str, preset: &Preset, name: &str, origin: &Origin) -> Result<Mapped, Skipped> {
    let Evaluated { active, mut incomplete } = evaluate(config, env, alias, preset);
    let mut ignored = Vec::new();
    let chosen = choose(&active, &mut incomplete, &mut ignored);
    let first = |kind| chosen.iter().find(|chosen| chosen.kind == kind).map(|chosen| chosen.setting.args[0].as_str());

    let host = match first(Kind::HostName) {
        Some(raw) => expand_hostname(raw, alias).unwrap_or_else(|reason| {
            push_new(&mut incomplete, reason);
            alias.to_owned()
        }),
        None => alias.to_owned(),
    };
    if host.is_empty() || !valid_host(&host) {
        return Err(Skipped {
            name: clean_name(name),
            origin: origin.clone(),
            reason: SkipReason::InvalidHost,
        });
    }
    let port = match (preset.port, first(Kind::Port)) {
        (Some(port), _) => port,
        (None, Some(raw)) => raw.parse().ok().filter(|&port| port != 0).unwrap_or_else(|| {
            push_new(&mut incomplete, Incomplete::InvalidValue { field: "Port".to_owned() });
            22
        }),
        (None, None) => 22,
    };
    let user = match (&preset.user, first(Kind::User)) {
        (Some(user), _) => user.as_str(),
        (None, Some(raw)) => match raw.char_indices().find(|&(at, c)| c == '%' || raw[at..].starts_with("${")) {
            Some((at, _)) => {
                push_new(&mut incomplete, unresolved("User", &raw[at..]));
                &env.local_user
            }
            None => raw,
        },
        (None, None) => &env.local_user,
    };
    let user = clean_user(user, &mut incomplete);
    let tokens = Tokens {
        os: std::env::consts::OS,
        home: &env.home,
        host: &host,
        alias,
        port,
        user: &user,
        local_user: &env.local_user,
    };

    let (mut pubkey, mut keyboard, mut password, mut identities_only) = (true, true, true, false);
    let mut agent = Some(AuthSpec::Agent);
    let mut identity_written = false;
    let mut keys = Vec::new();
    let mut seen_keys = HashSet::new();
    let mut certificates = HashSet::new();
    let mut known_hosts = None;
    let mut preferred = None;
    let mut jump = None;
    let mut command = false;
    for chosen in &chosen {
        let setting = chosen.setting;
        let value = setting.args[0].as_str();
        let unsupported = || Incomplete::UnsupportedOption {
            option: setting.keyword.clone(),
            file: setting.file.display().to_string(),
            line: setting.line,
        };
        match chosen.kind {
            Kind::IdentityFile => {
                identity_written = true;
                if !none(value)
                    && let Some(path) = expand_path(value, chosen.name, &tokens, &mut incomplete)
                    && seen_keys.insert(path.clone())
                {
                    keys.push(path);
                }
            }
            Kind::CertificateFile => {
                let path = expand_path(value, chosen.name, &tokens, &mut Vec::new()).unwrap_or_else(|| PathBuf::from(value));
                if certificates.insert(path) {
                    incomplete.push(unsupported());
                }
            }
            Kind::IdentitiesOnly => identities_only = yes(value),
            Kind::IdentityAgent => {
                agent = match value {
                    value if none(value) => None,
                    "SSH_AUTH_SOCK" | "$SSH_AUTH_SOCK" => Some(AuthSpec::Agent),
                    value if value.strip_prefix('$').is_some_and(env_name) => {
                        push_new(&mut incomplete, unsupported());
                        Some(AuthSpec::Agent)
                    }
                    value => Some(expand_path(value, chosen.name, &tokens, &mut incomplete).map_or(AuthSpec::Agent, AuthSpec::AgentPath)),
                }
            }
            Kind::ProxyJump if !none(value) => jump = Some(value.to_owned()),
            Kind::ProxyCommand if !(setting.args.len() == 1 && none(value)) => {
                command = true;
                push_new(&mut incomplete, unsupported());
            }
            Kind::Pubkey => {
                pubkey = !no(value);
                if value.eq_ignore_ascii_case("host-bound") {
                    push_new(&mut incomplete, unsupported());
                }
            }
            Kind::Password => password = !no(value),
            Kind::KbdInteractive => keyboard = !no(value),
            Kind::Preferred => preferred = Some(value),
            Kind::KnownHosts => {
                let paths: Vec<_> = setting
                    .args
                    .iter()
                    .filter(|arg| !none(arg))
                    .filter_map(|arg| expand_path(arg, chosen.name, &tokens, &mut incomplete))
                    .collect();
                known_hosts = (!paths.is_empty() || setting.args.iter().all(|arg| none(arg))).then_some(paths);
            }
            Kind::Feature if yes(value) => push_new(&mut incomplete, unsupported()),
            Kind::Canonicalize if !no(value) => push_new(&mut incomplete, unsupported()),
            Kind::Pkcs11 if !none(value) => push_new(&mut incomplete, unsupported()),
            Kind::AddressFamily if value.eq_ignore_ascii_case("inet") || value.eq_ignore_ascii_case("inet6") => push_new(&mut incomplete, unsupported()),
            Kind::Algorithms if !value.starts_with(['+', '^']) => push_new(&mut incomplete, unsupported()),
            Kind::Unsupported => push_new(&mut incomplete, unsupported()),
            Kind::AddressFamily | Kind::Algorithms | Kind::Ignored => ignore(chosen.name, &mut ignored),
            Kind::HostName
            | Kind::Port
            | Kind::User
            | Kind::ProxyJump
            | Kind::ProxyCommand
            | Kind::IgnoreUnknown
            | Kind::Feature
            | Kind::Canonicalize
            | Kind::Pkcs11 => {}
        }
    }

    let mut public = Vec::new();
    if pubkey {
        public.extend(agent.filter(|_| !identities_only));
        public.extend(keys.into_iter().map(|path| AuthSpec::KeyFile { path, explicit: true }));
        if !identity_written {
            public.extend(DEFAULT_KEYS.iter().map(|file| AuthSpec::KeyFile {
                path: env.home.join(".ssh").join(file),
                explicit: false,
            }));
        }
    }
    let mut methods = [
        ("publickey", public),
        ("keyboard-interactive", keyboard.then_some(AuthSpec::KeyboardInteractive).into_iter().collect()),
        ("password", password.then_some(AuthSpec::Password).into_iter().collect()),
    ];
    let mut auth = Vec::new();
    for method in preferred.unwrap_or("publickey,keyboard-interactive,password").split(',') {
        if let Some((_, specs)) = methods.iter_mut().find(|(name, _)| *name == method) {
            auth.append(specs);
        }
    }
    if auth.is_empty() {
        push_new(&mut incomplete, Incomplete::NoAuthMethod);
    }

    Ok(Mapped {
        routed: jump.is_some() || command,
        jump,
        record: Record {
            name: clean_name(name),
            host,
            port,
            user,
            group: Vec::new(),
            notes: String::new(),
            auth,
            jump: Vec::new(),
            proxy: None,
            known_hosts,
            password: None,
            proxy_password: None,
            incomplete,
            ignored,
            origin: origin.clone(),
        },
    })
}

fn choose<'s>(active: &'s [Setting], incomplete: &mut Vec<Incomplete>, ignored: &mut Vec<String>) -> Vec<Chosen<'s>> {
    let mut chosen: Vec<Chosen> = Vec::new();
    let mut seen = HashSet::new();
    let mut unknown = HashSet::new();
    let mut ignore_unknown: Option<&str> = None;
    for setting in active {
        let keyword = setting.keyword.as_str();
        let known = OPTIONS.iter().copied().find(|(name, _)| name.eq_ignore_ascii_case(keyword)).or_else(|| {
            IGNORED
                .iter()
                .find(|name| name.eq_ignore_ascii_case(keyword))
                .map(|&name| (name, Kind::Ignored))
        });
        let Some((name, kind)) = known else {
            if ignore_unknown.is_some_and(|patterns| matches_any(keyword, patterns.split(','), true)) {
                ignore(keyword, ignored);
            } else if unknown.insert(keyword.to_ascii_lowercase()) {
                incomplete.push(Incomplete::UnknownOption {
                    option: keyword.to_owned(),
                    file: setting.file.display().to_string(),
                    line: setting.line,
                });
            }
            continue;
        };
        let take = match kind {
            Kind::IdentityFile | Kind::CertificateFile => true,
            Kind::ProxyJump => !seen.contains("ProxyCommand") && seen.insert(name),
            Kind::ProxyCommand => !chosen.iter().any(|c| c.kind == Kind::ProxyJump && !none(&c.setting.args[0])) && seen.insert(name),
            _ => seen.insert(match name {
                "ChallengeResponseAuthentication" => "KbdInteractiveAuthentication",
                "PubkeyAcceptedKeyTypes" => "PubkeyAcceptedAlgorithms",
                name => name,
            }),
        };
        if take {
            if kind == Kind::IgnoreUnknown {
                ignore_unknown = Some(&setting.args[0]);
            }
            chosen.push(Chosen { name, kind, setting });
        }
    }
    chosen
}

fn expand_path(raw: &str, option: &str, tokens: &Tokens, incomplete: &mut Vec<Incomplete>) -> Option<PathBuf> {
    let sep = |c| separator(tokens.os, c);
    let (home, rest) = match raw.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(sep) => (true, rest),
        Some(_) => {
            push_new(incomplete, unresolved(option, raw.split(sep).next().unwrap_or(raw)));
            return None;
        }
        None => (false, raw),
    };
    let mut expanded = String::with_capacity(rest.len());
    let mut chars = rest.char_indices();
    while let Some((at, c)) = chars.next() {
        let text = match c {
            '%' => match chars.next().map(|(_, c)| c) {
                Some('%') => "%",
                Some('h') => tokens.host,
                Some('n') => tokens.alias,
                Some('p') => &tokens.port.to_string(),
                Some('r') => tokens.user,
                Some('u') => tokens.local_user,
                Some('d') => &tokens.home.display().to_string(),
                _ => {
                    push_new(incomplete, unresolved(option, &rest[at..]));
                    return None;
                }
            },
            '$' if rest[at..].starts_with("${") => {
                push_new(incomplete, unresolved(option, &rest[at..]));
                return None;
            }
            c => {
                expanded.push(c);
                continue;
            }
        };
        expanded.push_str(text);
    }
    if !home && !absolute_in(tokens.os, &expanded) {
        push_new(incomplete, Incomplete::InvalidValue { field: option.to_owned() });
        return None;
    }
    let mut path = if home { tokens.home.as_os_str().to_owned() } else { OsString::new() };
    path.push(expanded);
    Some(PathBuf::from(path))
}

fn unresolved(option: &str, text: &str) -> Incomplete {
    let token = match text.strip_prefix("${") {
        Some(_) => text.find('}').map_or("${", |end| &text[..=end]),
        None if text.starts_with('%') => &text[..text.chars().nth(1).map_or(1, |c| 1 + c.len_utf8())],
        None => text,
    };
    Incomplete::UnresolvedToken {
        option: option.to_owned(),
        token: token.to_owned(),
    }
}

fn none(value: &str) -> bool {
    value.eq_ignore_ascii_case("none")
}

fn yes(value: &str) -> bool {
    value.eq_ignore_ascii_case("yes") || value.eq_ignore_ascii_case("true")
}

fn no(value: &str) -> bool {
    value.eq_ignore_ascii_case("no") || value.eq_ignore_ascii_case("false")
}

fn env_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use tempfile::TempDir;

    use super::*;
    use crate::ssh_config::{home, put};
    use crate::{AuthSpec, Incomplete, Origin, Record, SkipReason, Source};

    #[test]
    fn absolute_paths_per_platform() {
        for (path, windows, macos) in [
            (r"C:\k", true, false),
            ("C:/k", true, false),
            (r"\\.\pipe\x", true, false),
            ("/k", false, true),
            ("C:k", false, false),
        ] {
            assert_eq!(absolute_in("windows", path), windows);
            assert_eq!(absolute_in("macos", path), macos);
        }
    }

    #[test]
    fn windows_identity_paths_are_not_invalid() {
        let tokens = Tokens {
            os: "windows",
            home: Path::new(r"C:\Users\me"),
            host: "host",
            alias: "alias",
            port: 22,
            user: "user",
            local_user: "me",
        };
        for path in [r"C:\Users\me\.ssh\id", r"~\.ssh\id"] {
            let mut incomplete = Vec::new();
            let expanded = expand_path(path, "IdentityFile", &tokens, &mut incomplete);
            assert!(incomplete.is_empty());
            assert_eq!(expanded.as_deref(), Some(Path::new(r"C:\Users\me\.ssh\id")));
        }
    }

    fn batch(config: &str) -> (TempDir, SshEnv, Batch) {
        let (dir, env) = home(&[(".ssh/config", config)]);
        let batch = import(&env).unwrap();
        (dir, env, batch)
    }

    fn index(batch: &Batch, name: &str) -> usize {
        batch.records.iter().position(|record| record.name == name).unwrap()
    }

    fn record<'a>(batch: &'a Batch, name: &str) -> &'a Record {
        &batch.records[index(batch, name)]
    }

    fn key(env: &SshEnv, file: &str) -> AuthSpec {
        AuthSpec::KeyFile {
            path: env.home.join(".ssh").join(file),
            explicit: true,
        }
    }

    fn defaults(env: &SshEnv) -> Vec<AuthSpec> {
        DEFAULT_KEYS
            .iter()
            .map(|file| AuthSpec::KeyFile {
                path: env.home.join(".ssh").join(file),
                explicit: false,
            })
            .collect()
    }

    fn auth(head: Vec<AuthSpec>, tail: &[AuthSpec]) -> Vec<AuthSpec> {
        head.into_iter().chain(tail.iter().cloned()).collect()
    }

    const REST: [AuthSpec; 2] = [AuthSpec::KeyboardInteractive, AuthSpec::Password];

    fn unsupported_in(file: &Path, option: &str, line: u32) -> Incomplete {
        Incomplete::UnsupportedOption {
            option: option.to_owned(),
            file: file.display().to_string(),
            line,
        }
    }

    fn unsupported(env: &SshEnv, option: &str, line: u32) -> Incomplete {
        unsupported_in(&env.config, option, line)
    }

    fn unknown(env: &SshEnv, option: &str, line: u32) -> Incomplete {
        Incomplete::UnknownOption {
            option: option.to_owned(),
            file: env.config.display().to_string(),
            line,
        }
    }

    fn token(option: &str, token: &str) -> Incomplete {
        Incomplete::UnresolvedToken {
            option: option.to_owned(),
            token: token.to_owned(),
        }
    }

    fn invalid(field: &str) -> Incomplete {
        Incomplete::InvalidValue { field: field.to_owned() }
    }

    fn endpoint(record: &Record) -> (&str, u16, &str) {
        (record.host.as_str(), record.port, record.user.as_str())
    }

    #[test]
    fn first_value_wins_and_identity_accumulates() {
        let (_dir, env, batch) = batch("Host *\n  User a\n  Port 2200\n  IdentityFile ~/.ssh/k1\nHost web\n  User b\n  Port 22\n  IdentityFile ~/.ssh/k2\n");
        assert_eq!(batch.records.len(), 1);
        let web = record(&batch, "web");
        assert_eq!(endpoint(web), ("web", 2200, "a"));
        assert_eq!(web.auth, auth(vec![AuthSpec::Agent, key(&env, "k1"), key(&env, "k2")], &REST));
        assert!(web.incomplete.is_empty());
    }

    #[test]
    fn ignore_unknown() {
        let (_dir, env, batch) = batch("FooBar yes\nIgnoreUnknown UseKeychain,Foo*\nIgnoreUnknown Other\nFooBar yes\nfoobaz 1\nOther 1\nFOOBAR x\nHost web\n");
        let web = record(&batch, "web");
        assert_eq!(web.incomplete, [unknown(&env, "FooBar", 1), unknown(&env, "Other", 6),]);
        assert_eq!(web.ignored, ["FooBar", "foobaz", "FOOBAR"]);
    }

    #[test]
    fn basic_mapping() {
        let (_dir, env, batch) =
            batch("Host web\n  HostName 10.0.0.5\n  Port 2222\n  User deploy\nHost db\nHost wide\n  HostName \"a b\"\nHost port\n  Port 70000\n");
        assert_eq!(batch.source, Source::SshConfig);
        let web = record(&batch, "web");
        assert_eq!(
            (web.name.as_str(), web.host.as_str(), web.port, web.user.as_str()),
            ("web", "10.0.0.5", 2222, "deploy")
        );
        assert_eq!(
            web.origin,
            Origin {
                file: env.config.clone(),
                line: Some(1)
            }
        );
        assert!(web.group.is_empty() && web.notes.is_empty() && web.jump.is_empty());
        assert_eq!((&web.proxy, &web.known_hosts, &web.password), (&None, &None, &None));
        assert!(web.incomplete.is_empty() && web.ignored.is_empty());
        assert_eq!(endpoint(record(&batch, "db")), ("db", 22, "me"));
        let port = record(&batch, "port");
        assert_eq!(port.port, 22);
        assert_eq!(port.incomplete, [invalid("Port")]);
        assert_eq!(batch.records.len(), 3);
        assert_eq!(batch.skipped.len(), 1);
        assert_eq!((batch.skipped[0].name.as_str(), batch.skipped[0].reason), ("wide", SkipReason::InvalidHost));
    }

    #[test]
    fn tokens() {
        let (_dir, env, batch) = batch(
            "Host web\n  HostName %h.example.com\nHost box\n  HostName 10.0.0.5\n  User deploy\n  IdentityFile ~/.ssh/%r@%h\n\
             Host cfg\n  IdentityFile ~/.ssh/%C\nHost u\n  User %u\nHost rel\n  IdentityFile keys/a\n\
             Host all\n  Port 2201\n  IdentityFile %d/.ssh/%n-%p-%u%%\nHost tilde\n  IdentityFile ~other/x\n  IdentityFile ${HOME}/x\n",
        );
        assert_eq!(record(&batch, "web").host, "web.example.com");
        assert_eq!(record(&batch, "box").auth, auth(vec![AuthSpec::Agent, key(&env, "deploy@10.0.0.5")], &REST));
        let cfg = record(&batch, "cfg");
        assert_eq!(cfg.incomplete, [token("IdentityFile", "%C")]);
        assert_eq!(cfg.auth, auth(vec![AuthSpec::Agent], &REST));
        let user = record(&batch, "u");
        assert_eq!(user.incomplete, [token("User", "%u")]);
        assert_eq!(user.user, "me");
        let rel = record(&batch, "rel");
        assert_eq!(rel.incomplete, [invalid("IdentityFile")]);
        assert_eq!(rel.auth, auth(vec![AuthSpec::Agent], &REST));
        assert_eq!(record(&batch, "all").auth, auth(vec![AuthSpec::Agent, key(&env, "all-2201-me%")], &REST));
        let tilde = record(&batch, "tilde");
        assert_eq!(tilde.incomplete, [token("IdentityFile", "~other"), token("IdentityFile", "${HOME}")]);
        assert_eq!(tilde.auth, auth(vec![AuthSpec::Agent], &REST));
    }

    #[test]
    fn tilde_keeps_home_and_unclosed_dollar_is_masked() {
        let (_dir, env, batch) = batch("Host nested\n  IdentityFile ~/%d/key\nHost open\n  IdentityFile ~/.ssh/${hunter2/key\n");
        let nested = PathBuf::from(format!("{}/{}/key", env.home.display(), env.home.display()));
        let key = AuthSpec::KeyFile { path: nested, explicit: true };
        assert_eq!(record(&batch, "nested").auth, auth(vec![AuthSpec::Agent, key], &REST));
        assert_eq!(record(&batch, "open").incomplete, [token("IdentityFile", "${")]);
        assert!(!format!("{batch:?}").contains("hunter2"));
    }

    #[test]
    fn identity_file_none_and_dedupe() {
        let (_dir, env, batch) = batch(
            "Host a\n  IdentityFile none\n  IdentityFile ~/.ssh/a\nHost b\n  IdentityFile ~/.ssh/x\n  IdentityFile ~/.ssh/x\n  IdentityFile %d/.ssh/x\n\
             Host c\n  IdentityFile none\n",
        );
        assert_eq!(record(&batch, "a").auth, auth(vec![AuthSpec::Agent, key(&env, "a")], &REST));
        assert_eq!(record(&batch, "b").auth, auth(vec![AuthSpec::Agent, key(&env, "x")], &REST));
        assert_eq!(record(&batch, "c").auth, auth(vec![AuthSpec::Agent], &REST));
    }

    #[test]
    fn auth_defaults_and_order() {
        let (_dir, env, batch) = batch(
            "Host plain\nHost work\n  IdentityFile ~/.ssh/work\n  IdentitiesOnly yes\n\
             Host pref\n  PreferredAuthentications password,gssapi-with-mic,publickey,password\n  IdentityFile ~/.ssh/p\n\
             Host cr\n  ChallengeResponseAuthentication no\n  KbdInteractiveAuthentication yes\n\
             Host off\n  PubkeyAuthentication no\n  KbdInteractiveAuthentication no\n  PasswordAuthentication no\n",
        );
        let mut plain = vec![AuthSpec::Agent];
        plain.extend(defaults(&env));
        assert_eq!(record(&batch, "plain").auth, auth(plain.clone(), &REST));
        assert!(record(&batch, "plain").incomplete.is_empty());
        assert_eq!(record(&batch, "work").auth, auth(vec![key(&env, "work")], &REST));
        assert_eq!(record(&batch, "pref").auth, [AuthSpec::Password, AuthSpec::Agent, key(&env, "p")]);
        assert_eq!(record(&batch, "cr").auth, auth(plain, &[AuthSpec::Password]));
        let off = record(&batch, "off");
        assert!(off.auth.is_empty());
        assert_eq!(off.incomplete, [Incomplete::NoAuthMethod]);
    }

    #[test]
    fn pubkey_host_bound_unsupported() {
        let (_dir, env, batch) = batch(
            "Host bound\n  PubkeyAuthentication host-bound\nHost unbound\n  PubkeyAuthentication unbound\n\
             Host yes\n  PubkeyAuthentication yes\n",
        );
        let mut public = vec![AuthSpec::Agent];
        public.extend(defaults(&env));
        let bound = record(&batch, "bound");
        assert_eq!(bound.incomplete, [unsupported(&env, "PubkeyAuthentication", 2)]);
        assert_eq!(bound.auth, auth(public.clone(), &REST));
        for name in ["unbound", "yes"] {
            let host = record(&batch, name);
            assert!(host.incomplete.is_empty(), "{name}");
            assert_eq!(host.auth, auth(public.clone(), &REST), "{name}");
        }
    }

    #[test]
    fn identity_agent() {
        let (_dir, env, batch) = batch(
            "Host path\n  IdentityAgent \"~/Library/Group Containers/x/agent.sock\"\n  IdentityFile none\n\
             Host none\n  IdentityAgent none\n  IdentityFile none\nHost other\n  IdentityAgent $OTHER\n  IdentityFile none\n\
             Host sock\n  IdentityAgent $SSH_AUTH_SOCK\n  IdentityFile none\n",
        );
        let socket = env.home.join("Library/Group Containers/x/agent.sock");
        assert_eq!(record(&batch, "path").auth, auth(vec![AuthSpec::AgentPath(socket)], &REST));
        assert_eq!(record(&batch, "none").auth, REST);
        assert_eq!(record(&batch, "other").incomplete, [unsupported(&env, "IdentityAgent", 8)]);
        assert_eq!(record(&batch, "sock").auth, auth(vec![AuthSpec::Agent], &REST));
    }

    #[test]
    fn proxy_jump_alias_and_inline() {
        let (_dir, _env, batch) = batch(
            "Host bastion\n  HostName 10.9.9.9\n  IdentityFile ~/.ssh/b\nHost app\n  ProxyJump bastion\n\
             Host inline\n  ProxyJump admin@10.1.1.1:2200\nHost inline2\n  ProxyJump admin@10.1.1.1:2200\n\
             Host uri\n  ProxyJump ssh://admin@10.1.1.1:2200\nHost v6\n  ProxyJump admin@[::1]:2200\n\
             Host uri6\n  ProxyJump ssh://admin@[::1]:2200\nHost chain\n  ProxyJump a,b\nHost a\nHost b\n\
             Host gwuser\n  ProxyJump admin@gw\nHost same\n  ProxyJump 10.9.9.9\nHost bad\n  ProxyJump @gw\n\
             Match user admin\n  Port 2300\n",
        );
        assert_eq!(record(&batch, "app").jump, [index(&batch, "bastion")]);

        let hop = index(&batch, "admin@10.1.1.1:2200");
        assert_eq!(endpoint(&batch.records[hop]), ("10.1.1.1", 2200, "admin"));
        assert_eq!(batch.records[hop].origin, record(&batch, "inline").origin);
        assert!(batch.records[hop].jump.is_empty() && batch.records[hop].incomplete.is_empty());
        for target in ["inline", "inline2", "uri"] {
            assert_eq!(record(&batch, target).jump, [hop]);
        }
        assert_eq!(batch.records.iter().filter(|record| record.host == "10.1.1.1").count(), 1);

        let v6 = index(&batch, "admin@[::1]:2200");
        assert_eq!(endpoint(&batch.records[v6]), ("::1", 2200, "admin"));
        assert_eq!(record(&batch, "v6").jump, [v6]);
        let uri6 = record(&batch, "uri6");
        assert!(uri6.jump.is_empty());
        assert_eq!(uri6.incomplete, [invalid("ProxyJump")]);

        assert_eq!(record(&batch, "chain").jump, [index(&batch, "a"), index(&batch, "b")]);
        let gw = index(&batch, "admin@gw");
        assert_eq!(endpoint(&batch.records[gw]), ("gw", 2300, "admin"));
        assert_eq!(record(&batch, "gwuser").jump, [gw]);

        let same = index(&batch, "10.9.9.9");
        assert_ne!(same, index(&batch, "bastion"));
        assert_eq!(record(&batch, "same").jump, [same]);

        let bad = record(&batch, "bad");
        assert!(bad.jump.is_empty());
        assert_eq!(bad.incomplete, [invalid("ProxyJump")]);
    }

    #[test]
    fn proxy_jump_password_rejected() {
        let (_dir, _env, batch) = batch("Host uri\n  ProxyJump ssh://u:hunter2@gw\nHost plain\n  ProxyJump u:hunter2@gw:2200\n");
        assert_eq!(batch.records.len(), 2);
        for name in ["uri", "plain"] {
            let record = record(&batch, name);
            assert!(record.jump.is_empty());
            assert_eq!(record.incomplete, [invalid("ProxyJump")]);
        }
        assert!(!format!("{batch:?}").contains("hunter2"));
    }

    #[test]
    fn proxy_jump_command_first_value() {
        let (_dir, env, batch) = batch(
            "Host cmd\n  ProxyCommand nc %h %p\n  ProxyJump bastion\nHost nonefirst\n  ProxyJump none\n  ProxyCommand nc %h %p\n\
             Host cmdnone\n  ProxyCommand none\n  ProxyJump bastion\nHost jumpfirst\n  ProxyJump bastion\n  ProxyCommand nc %h %p\n\
             Host jumpnone\n  ProxyJump none\n  ProxyJump bastion\nHost bastion\n",
        );
        let cmd = record(&batch, "cmd");
        assert!(cmd.jump.is_empty());
        assert_eq!(cmd.incomplete, [unsupported(&env, "ProxyCommand", 2)]);
        let none_first = record(&batch, "nonefirst");
        assert!(none_first.jump.is_empty());
        assert_eq!(none_first.incomplete, [unsupported(&env, "ProxyCommand", 6)]);
        for name in ["cmdnone", "jumpnone"] {
            let record = record(&batch, name);
            assert!(record.jump.is_empty() && record.incomplete.is_empty());
        }
        let jump_first = record(&batch, "jumpfirst");
        assert_eq!(jump_first.jump, [index(&batch, "bastion")]);
        assert!(jump_first.incomplete.is_empty());
    }

    #[test]
    fn nested_jump_incomplete() {
        let (_dir, _env, batch) = batch(
            "Host app\n  ProxyJump bastion\nHost bastion\n  ProxyJump edge\nHost edge\n\
             Host direct\n  ProxyJump gw.internal,edge\nHost gw.*\n  ProxyCommand nc %h %p\n",
        );
        let app = record(&batch, "app");
        assert!(app.jump.is_empty());
        assert_eq!(app.incomplete, [Incomplete::NestedJump { hop: "bastion".to_owned() }]);
        assert_eq!(record(&batch, "bastion").jump, [index(&batch, "edge")]);
        let direct = record(&batch, "direct");
        assert!(direct.jump.is_empty());
        assert_eq!(direct.incomplete, [Incomplete::NestedJump { hop: "gw.internal".to_owned() }]);
        assert_eq!(batch.records.len(), 4);
    }

    #[test]
    fn proxy_command_incomplete() {
        let (_dir, env) = home(&[(".ssh/config", "Include ~/.orbstack/ssh/config\n")]);
        let helper = env.home.join("Applications/OrbStack.app/Contents/MacOS/OrbStack Helper");
        let orb = format!(
            "Host orb\n  Hostname 127.0.0.1\n  Port 32222\n  User default\n  IdentityFile ~/.orbstack/ssh/id_ed25519\n  \
             ProxyCommand '{}' ssh-proxy-fdpass 501\n  ProxyUseFdpass yes\n",
            helper.display()
        );
        put(&env.home, ".orbstack/ssh/config", orb.as_bytes());
        let batch = import(&env).unwrap();
        assert!(!helper.exists());
        let orb = record(&batch, "orb");
        let included = env.home.join(".orbstack/ssh/config");
        assert_eq!(endpoint(orb), ("127.0.0.1", 32222, "default"));
        assert_eq!(
            orb.incomplete,
            [unsupported_in(&included, "ProxyCommand", 6), unsupported_in(&included, "ProxyUseFdpass", 7),]
        );
        assert_eq!(
            orb.auth,
            auth(
                vec![
                    AuthSpec::Agent,
                    AuthSpec::KeyFile {
                        path: env.home.join(".orbstack/ssh/id_ed25519"),
                        explicit: true
                    }
                ],
                &REST
            )
        );
    }

    #[test]
    fn unsupported_and_ignored() {
        let (_dir, env, batch) = batch(
            "Host web\n  CertificateFile ~/.ssh/c\n  CertificateFile %d/.ssh/c\n  HostKeyAlias x\n  ServerAliveInterval 30\n  UseKeychain yes\n  \
             StrictHostKeyChecking no\n  Prot 22\n  prot 23\n",
        );
        let web = record(&batch, "web");
        assert_eq!(
            web.incomplete,
            [
                unknown(&env, "Prot", 8),
                unsupported(&env, "CertificateFile", 2),
                unsupported(&env, "HostKeyAlias", 4),
            ]
        );
        assert_eq!(web.ignored, ["ServerAliveInterval", "UseKeychain", "StrictHostKeyChecking"]);
    }

    #[test]
    fn trust_options() {
        let restricting = [
            "AddressFamily inet6",
            "HostKeyAlgorithms ssh-ed25519",
            "KexAlgorithms -diffie-hellman-group14-sha256",
            "RefuseConnection \"maintenance\"",
        ];
        let ignored = [
            "HostKeyAlgorithms +ssh-rsa",
            "HostKeyAlgorithms ^ssh-ed25519",
            "StrictHostKeyChecking yes",
            "StrictHostKeyChecking accept-new",
            "CheckHostIP yes",
            "BatchMode yes",
            "BatchMode no",
        ];
        let config: String = restricting
            .iter()
            .chain(&ignored)
            .enumerate()
            .map(|(index, line)| format!("Host h{index}\n  {line}\n"))
            .collect();
        let (_dir, env, batch) = batch(&config);
        for (index, line) in restricting.iter().chain(&ignored).enumerate() {
            let keyword = line.split(' ').next().unwrap();
            let host = record(&batch, &format!("h{index}"));
            if index < restricting.len() {
                assert_eq!(host.incomplete, [unsupported(&env, keyword, index as u32 * 2 + 2)], "{line}");
                assert!(host.ignored.is_empty(), "{line}");
            } else {
                assert!(host.incomplete.is_empty(), "{line}");
                assert_eq!(host.ignored, [keyword], "{line}");
            }
        }
    }

    #[test]
    fn known_hosts_option() {
        let (_dir, env, batch) = batch("Host a\n  UserKnownHostsFile ~/.ssh/kh1 ~/.ssh/kh2\nHost b\n  UserKnownHostsFile none\n");
        let paths: Vec<PathBuf> = ["kh1", "kh2"].iter().map(|file| env.home.join(".ssh").join(file)).collect();
        assert_eq!(record(&batch, "a").known_hosts, Some(paths));
        assert_eq!(record(&batch, "b").known_hosts, Some(Vec::new()));
    }

    #[test]
    fn wildcard_only_config_has_no_records() {
        let (_dir, _env, batch) = batch("Host *\n  User a\n");
        assert!(batch.records.is_empty() && batch.skipped.is_empty());
    }
}
