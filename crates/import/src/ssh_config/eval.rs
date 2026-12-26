//! Evaluate an alias in one OpenSSH pass without canonicalization or a final pass. Host
//! patterns are case-sensitive. Match host folds ASCII case and uses the alias if HostName
//! expansion fails. Bound expansion since repeated %h tokens multiply the input.
//!
//! Never execute unknown Match criteria. A false criterion dominates an unknown one, otherwise
//! unknown blocks do not apply and are reported. Malformed headers end the active block. Failed
//! includes apply no files. Restore the enclosing block after each include. Preserve option
//! order for options.rs.

use std::path::PathBuf;

use crate::{Incomplete, push_new};

use super::SshEnv;
use super::read::{Config, Entry};

const MAX_HOSTNAME: usize = 1024;

#[derive(Default)]
pub(crate) struct Preset {
    pub user: Option<String>,
    pub port: Option<u16>,
}

#[derive(Debug, Default)]
pub(crate) struct Evaluated {
    pub active: Vec<Setting>,
    pub incomplete: Vec<Incomplete>,
}

#[derive(Debug)]
pub(crate) struct Setting {
    pub keyword: String,
    pub args: Vec<String>,
    pub file: PathBuf,
    pub line: u32,
}

pub(crate) fn evaluate(config: &Config, env: &SshEnv, host: &str, preset: &Preset) -> Evaluated {
    let mut walk = Walk {
        env,
        host,
        user: preset.user.as_deref(),
        hostname: None,
        out: Evaluated::default(),
    };
    walk.file(config);
    walk.out
}

pub(crate) fn expand_hostname(raw: &str, alias: &str) -> Result<String, Incomplete> {
    let mut expanded = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            expanded.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => expanded.push('%'),
            Some('h') => expanded.push_str(alias),
            other => {
                return Err(Incomplete::UnresolvedToken {
                    option: "HostName".to_owned(),
                    token: ['%'].into_iter().chain(other).collect(),
                });
            }
        }
        if expanded.len() > MAX_HOSTNAME {
            return Err(Incomplete::InvalidValue { field: "HostName".to_owned() });
        }
    }
    Ok(expanded)
}

pub(super) fn wildcard(pattern: &str, text: &str, fold: bool) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star = None;
    while let Some(tc) = text[t..].chars().next() {
        match pattern[p..].chars().next() {
            Some('*') => {
                star = Some((p + 1, t));
                p += 1;
            }
            Some(pc) if pc == '?' || pc == tc || (fold && pc.eq_ignore_ascii_case(&tc)) => {
                p += pc.len_utf8();
                t += tc.len_utf8();
            }
            _ => match star {
                Some((after, from)) => {
                    let next = from + text[from..].chars().next().map_or(1, char::len_utf8);
                    star = Some((after, next));
                    p = after;
                    t = next;
                }
                None => return false,
            },
        }
    }
    pattern[p..].chars().all(|c| c == '*')
}

pub(super) fn matches_any<'p>(value: &str, patterns: impl Iterator<Item = &'p str>, fold: bool) -> bool {
    let mut positive = false;
    for pattern in patterns {
        let (negated, pattern) = pattern.strip_prefix('!').map_or((false, pattern), |rest| (true, rest));
        if wildcard(pattern, value, fold) {
            if negated {
                return false;
            }
            positive = true;
        }
    }
    positive
}

enum Verdict<'a> {
    True,
    False,
    Unknown(&'a str),
}

struct Walk<'a> {
    env: &'a SshEnv,
    host: &'a str,
    user: Option<&'a str>,
    hostname: Option<String>,
    out: Evaluated,
}

impl<'a> Walk<'a> {
    fn file(&mut self, config: &'a Config) {
        let mut active = true;
        let mut index = 0;
        while let Some(line) = config.lines.get(index) {
            let file = || config.path.display().to_string();
            match &line.entry {
                Entry::Host(patterns) => {
                    let next = config.next_candidate(index, self.host);
                    if next != index {
                        active = false;
                        index = next;
                        continue;
                    }
                    active = matches_any(self.host, patterns.iter().map(String::as_str), false);
                }
                Entry::Match(criteria) => {
                    let verdict = self.criteria(criteria);
                    let entered = active;
                    active = matches!(verdict, Some(Verdict::True));
                    match verdict {
                        None if entered => self.flag(Incomplete::BadLine {
                            file: file(),
                            line: line.number,
                        }),
                        Some(Verdict::Unknown(criterion)) => self.flag(Incomplete::UnsupportedMatch {
                            criterion: criterion.to_owned(),
                            file: file(),
                            line: line.number,
                        }),
                        _ => {}
                    }
                }
                Entry::Bad { header } => {
                    if active {
                        self.flag(Incomplete::BadLine {
                            file: file(),
                            line: line.number,
                        });
                    }
                    active &= !header;
                }
                Entry::Include { files, failed } if active => {
                    if *failed {
                        self.flag(Incomplete::IncludeFailed {
                            file: file(),
                            line: line.number,
                        });
                    } else {
                        files.iter().for_each(|included| self.file(included));
                    }
                }
                Entry::Option { keyword, args } if active => {
                    if self.user.is_none()
                        && keyword.eq_ignore_ascii_case("user")
                        && let Some(user) = args.first()
                    {
                        self.user = Some(user);
                    }
                    if self.hostname.is_none()
                        && keyword.eq_ignore_ascii_case("hostname")
                        && let Some(raw) = args.first()
                    {
                        self.hostname = Some(expand_hostname(raw, self.host).unwrap_or_else(|_| self.host.to_owned()));
                    }
                    self.out.active.push(Setting {
                        keyword: keyword.clone(),
                        args: args.clone(),
                        file: config.path.clone(),
                        line: line.number,
                    });
                }
                Entry::Include { .. } | Entry::Option { .. } => {}
            }
            index += 1;
        }
    }

    fn criteria(&self, args: &'a [String]) -> Option<Verdict<'a>> {
        let mut verdict = Verdict::True;
        let mut seen = 0;
        let mut flags_only = true;
        let mut tokens = args.iter();
        while let Some(token) = tokens.next() {
            let (negated, name) = token.strip_prefix('!').map_or((false, token.as_str()), |rest| (true, rest));
            let lower = name.to_ascii_lowercase();
            let value = match lower.as_str() {
                "all" => {
                    if seen > 1 || !flags_only || tokens.next().is_some() {
                        return None;
                    }
                    Some(true)
                }
                "canonical" | "final" => None,
                _ => {
                    flags_only = false;
                    let arg = tokens.next().filter(|arg| !arg.is_empty())?;
                    let hosts = |value: &str| Some(matches_any(value, arg.split(','), true));
                    let users = |value: &str| Some(matches_any(value, arg.split(','), false));
                    match lower.as_str() {
                        "host" => hosts(self.hostname.as_deref().unwrap_or(self.host)),
                        "originalhost" => hosts(self.host),
                        "user" => users(self.user.unwrap_or(&self.env.local_user)),
                        "localuser" => users(&self.env.local_user),
                        _ => None,
                    }
                }
            };
            match value.map(|value| value != negated) {
                Some(false) => verdict = Verdict::False,
                None if matches!(verdict, Verdict::True) => verdict = Verdict::Unknown(name),
                _ => {}
            }
            if lower == "all" {
                return Some(verdict);
            }
            seen += 1;
        }
        (seen > 0).then_some(verdict)
    }

    fn flag(&mut self, reason: Incomplete) {
        push_new(&mut self.out.incomplete, reason);
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::ssh_config::read::load;
    use crate::ssh_config::{home, put};
    use crate::{ImportError, Origin};

    fn eval(env: &SshEnv, host: &str) -> Evaluated {
        evaluate(&load(env).unwrap(), env, host, &Preset::default())
    }

    fn lines(evaluated: &Evaluated) -> Vec<(&str, Vec<&str>, u32)> {
        evaluated
            .active
            .iter()
            .map(|s| (s.keyword.as_str(), s.args.iter().map(String::as_str).collect(), s.line))
            .collect()
    }

    fn values<'a>(evaluated: &'a Evaluated, keyword: &str) -> Vec<&'a str> {
        evaluated
            .active
            .iter()
            .filter(|s| s.keyword.eq_ignore_ascii_case(keyword))
            .map(|s| s.args[0].as_str())
            .collect()
    }

    fn bad_line(env: &SshEnv, file: &str, line: u32) -> Incomplete {
        Incomplete::BadLine {
            file: env.home.join(file).display().to_string(),
            line,
        }
    }

    fn include_failed(env: &SshEnv, file: &str, line: u32) -> Incomplete {
        Incomplete::IncludeFailed {
            file: env.home.join(file).display().to_string(),
            line,
        }
    }

    fn unsupported_match(env: &SshEnv, criterion: &str, line: u32) -> Incomplete {
        Incomplete::UnsupportedMatch {
            criterion: criterion.to_owned(),
            file: env.config.display().to_string(),
            line,
        }
    }

    #[test]
    fn active_in_order() {
        let (_dir, env) = home(&[(".ssh/config", "Host *\n  User a\n\n# note\nHost web\n  User b\n")]);
        let web = eval(&env, "web");
        assert_eq!(lines(&web), [("User", vec!["a"], 2), ("User", vec!["b"], 6)]);
        assert!(web.active.iter().all(|s| s.file == env.config));
        assert!(web.incomplete.is_empty());
        assert_eq!(lines(&eval(&env, "other")), [("User", vec!["a"], 2)]);
    }

    #[test]
    fn host_negation_and_wildcards() {
        let (_dir, env) = home(&[(
            ".ssh/config",
            "Host *.prod !db.prod\n  Port 1\nHost WEB\n  Port 2\nHost w?b\n  Port 3\nHost ?\n  Port 4\n",
        )]);
        assert_eq!(values(&eval(&env, "web.prod"), "port"), ["1"]);
        assert!(eval(&env, "db.prod").active.is_empty());
        assert_eq!(values(&eval(&env, "WEB"), "port"), ["2"]);
        assert!(eval(&env, "Web").active.is_empty());
        assert_eq!(values(&eval(&env, "wxb"), "port"), ["3"]);
        assert_eq!(values(&eval(&env, "wéb"), "port"), ["3"]);
        assert!(eval(&env, "wxxb").active.is_empty());
        assert_eq!(values(&eval(&env, "é"), "port"), ["4"]);
    }

    #[test]
    fn literal_host_runs_skip_only_blocks_that_cannot_apply() {
        let (_dir, env) = home(&[(
            ".ssh/config",
            "Host a\n  Port 1\nHost b c\n  Port 2\n  User \"x\nHost a !a\n  Port 3\nHost b\n  Port 4\nHost *\n  User u\nHost c\n  Port 6\n",
        )]);
        let a = eval(&env, "a");
        assert_eq!(lines(&a), [("Port", vec!["1"], 2), ("User", vec!["u"], 11)]);
        assert!(a.incomplete.is_empty());
        let b = eval(&env, "b");
        assert_eq!(lines(&b), [("Port", vec!["2"], 4), ("Port", vec!["4"], 9), ("User", vec!["u"], 11)]);
        assert_eq!(b.incomplete, [bad_line(&env, ".ssh/config", 5)]);
        let c = eval(&env, "c");
        assert_eq!(lines(&c), [("Port", vec!["2"], 4), ("User", vec!["u"], 11), ("Port", vec!["6"], 13)]);
        assert_eq!(c.incomplete, [bad_line(&env, ".ssh/config", 5)]);
        assert_eq!(lines(&eval(&env, "z")), [("User", vec!["u"], 11)]);
    }

    #[test]
    fn match_tristate() {
        let (_dir, env) = home(&[(
            ".ssh/config",
            "Match host x exec \"false\"\n  User m\nMatch !originalhost web user root\n  Port 3\nMatch !exec a !exec b\n  Port 4\n",
        )]);
        let y = eval(&env, "y");
        assert!(y.active.is_empty());
        assert_eq!(y.incomplete, [unsupported_match(&env, "exec", 5)]);
        let x = eval(&env, "x");
        assert!(x.active.is_empty());
        assert_eq!(x.incomplete, [unsupported_match(&env, "exec", 1), unsupported_match(&env, "exec", 5)]);
        assert!(eval(&env, "web").active.is_empty());
    }

    #[test]
    fn match_host_sees_hostname() {
        let (_dir, env) = home(&[(
            ".ssh/config",
            "Host web\n  HostName 10.0.0.5\nHost db\n  HostName %h.example\n  HostName 10.0.0.9\nHost app\n  HostName %p\nHost long-*\n  HostName %h.%h\n\
             Match host 10.0.0.*\n  Port 2200\nMatch host db.example\n  Port 2201\nMatch host app\n  Port 2202\nMatch originalhost long-* host long-*\n  Port 2203\n",
        )]);
        assert_eq!(values(&eval(&env, "web"), "port"), ["2200"]);
        assert_eq!(values(&eval(&env, "db"), "port"), ["2201"]);
        assert_eq!(values(&eval(&env, "app"), "port"), ["2202"]);
        let long = format!("long-{}", "a".repeat(600));
        assert_eq!(values(&eval(&env, &long), "port"), ["2203"]);
    }

    #[test]
    fn expand_hostname_tokens() {
        assert_eq!(expand_hostname("%h.example", "web").unwrap(), "web.example");
        assert_eq!(expand_hostname("a%%h", "web").unwrap(), "a%h");
        let long = "a".repeat(1000);
        assert_eq!(expand_hostname("%h", &long).unwrap(), long);
        assert_eq!(expand_hostname("%h.%h", &long), Err(Incomplete::InvalidValue { field: "HostName".to_owned() }));
        for (raw, token) in [("%p.x", "%p"), ("x%", "%")] {
            assert_eq!(
                expand_hostname(raw, "web"),
                Err(Incomplete::UnresolvedToken {
                    option: "HostName".to_owned(),
                    token: token.to_owned(),
                })
            );
        }
    }

    #[test]
    fn include_scoping() {
        let (_dir, env) = home(&[
            (".ssh/config", "Host web\n  Include conf.d/*\n  User main\n"),
            (".ssh/conf.d/a", "Port 2200\nHost other\n  User x\n"),
            (".ssh/conf.d/b", "Host third\n"),
            (".ssh/conf.d/.hidden", "Host hidden\n"),
        ]);
        let web = eval(&env, "web");
        assert_eq!(lines(&web), [("Port", vec!["2200"], 1), ("User", vec!["main"], 3)]);
        assert_eq!(web.active[0].file, env.home.join(".ssh/conf.d/a"));
        assert_eq!(values(&eval(&env, "other"), "user"), Vec::<&str>::new());
        let aliases = load(&env).unwrap().aliases();
        let names: Vec<_> = aliases.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["web", "other", "third"]);
    }

    #[test]
    fn include_inactive_outer() {
        let (_dir, env) = home(&[(".ssh/config", "Host db\n  Include ~/.ssh/extra\n"), (".ssh/extra", "Host web\n  Port 2200\n")]);
        assert!(eval(&env, "web").active.is_empty());
        assert_eq!(values(&eval(&env, "db"), "port"), Vec::<&str>::new());
        let aliases = load(&env).unwrap().aliases();
        assert_eq!(
            aliases,
            [
                (
                    "db".to_owned(),
                    Origin {
                        file: env.config.clone(),
                        line: Some(1)
                    }
                ),
                (
                    "web".to_owned(),
                    Origin {
                        file: env.home.join(".ssh/extra"),
                        line: Some(1)
                    }
                ),
            ]
        );
    }

    fn chain(levels: u32) -> (TempDir, SshEnv) {
        let (dir, env) = home(&[(".ssh/config", "Include f1\n")]);
        for level in 1..levels {
            put(dir.path(), &format!(".ssh/f{level}"), format!("Include f{}\n", level + 1).as_bytes());
        }
        put(dir.path(), &format!(".ssh/f{levels}"), b"Port 2200\n");
        (dir, env)
    }

    #[test]
    fn include_depth_and_failures() {
        let (_dir, env) = chain(16);
        let deep = eval(&env, "x");
        assert_eq!(values(&deep, "port"), ["2200"]);
        assert!(deep.incomplete.is_empty());

        let (_dir, env) = chain(17);
        let too_deep = eval(&env, "x");
        assert!(too_deep.active.is_empty());
        assert_eq!(too_deep.incomplete, [include_failed(&env, ".ssh/f16", 1)]);

        let (_dir, env) = home(&[(".ssh/config", "Include config\nPort 1\n")]);
        let selfish = eval(&env, "x");
        assert_eq!(values(&selfish, "port").len(), 17);
        assert_eq!(selfish.incomplete, [include_failed(&env, ".ssh/config", 1)]);

        let (dir, env) = home(&[
            (
                ".ssh/config",
                "Include nothing/*\nInclude missing\nInclude big\nInclude conf.d/[ab]\nInclude ~other/x\n",
            ),
            (".ssh/conf.d/a", "Port 1\n"),
        ]);
        put(dir.path(), ".ssh/big", &vec![b'#'; (4 << 20) + 1]);
        assert_eq!(
            eval(&env, "x").incomplete,
            [
                include_failed(&env, ".ssh/config", 3),
                include_failed(&env, ".ssh/config", 4),
                include_failed(&env, ".ssh/config", 5),
            ]
        );

        let (dir, env) = home(&[
            (
                ".ssh/config",
                "Include good big
Include conf.d/?
",
            ),
            (
                ".ssh/good",
                "Port 1
Host kept
",
            ),
            (
                ".ssh/conf.d/é",
                "Port 2
",
            ),
        ]);
        put(dir.path(), ".ssh/big", &vec![b'#'; (4 << 20) + 1]);
        let partial = eval(&env, "x");
        assert_eq!(lines(&partial), [("Port", vec!["2"], 1)]);
        assert_eq!(partial.incomplete, [include_failed(&env, ".ssh/config", 1)]);
        let aliases = load(&env).unwrap().aliases();
        assert_eq!(aliases.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["kept"]);
    }

    #[test]
    fn include_totals() {
        let alias_count = |env: &SshEnv| load(env).unwrap().aliases().len();
        let (dir, env) = home(&[(".ssh/config", "Include many/*\n")]);
        for index in 0..1023 {
            put(dir.path(), &format!(".ssh/many/{index:04}"), format!("Port 1\nHost h{index}\n").as_bytes());
        }
        let fits = eval(&env, "x");
        assert_eq!(values(&fits, "port").len(), 1023);
        assert!(fits.incomplete.is_empty());
        put(dir.path(), ".ssh/many/1023", b"Host h1023\n");
        let many = eval(&env, "x");
        assert!(many.active.is_empty());
        assert_eq!(many.incomplete, [include_failed(&env, ".ssh/config", 1)]);
        assert_eq!(alias_count(&env), 1023);

        let (dir, env) = home(&[(".ssh/config", "Include big/*\n")]);
        for index in 0..4 {
            let mut bytes = vec![b'#'; 4 << 20];
            bytes[..8].copy_from_slice(format!("Host b{index}\n").as_bytes());
            put(dir.path(), &format!(".ssh/big/{index}"), &bytes);
        }
        let big = eval(&env, "x");
        assert_eq!(big.incomplete, [include_failed(&env, ".ssh/config", 1)]);
        assert_eq!(alias_count(&env), 3);
    }

    #[test]
    fn quoting_and_equals() {
        let (_dir, env) = home(&[(
            ".ssh/config",
            "Host web\r\n  IdentityFile \"~/.ssh/my key\"\r\n  IdentityFile ~/.ssh/a\\ b\r\n  IdentityFile '~/.ssh/c\"d'\r\n\
             \x20 Port=2222\r\n  User = bob\r\n  Port 22 # comment\r\n  SendEnv a#b \"#c\" x\\y \"p\\ q\" #d\r\n\
             \x20 User \"unterminated\r\n  ProxyJump a\\ \r\n  LocalForward b\\ \nHost other\r\n  User 'x\r\n",
        )]);
        let web = eval(&env, "web");
        assert_eq!(
            lines(&web),
            [
                ("IdentityFile", vec!["~/.ssh/my key"], 2),
                ("IdentityFile", vec!["~/.ssh/a b"], 3),
                ("IdentityFile", vec!["~/.ssh/c\"d"], 4),
                ("Port", vec!["2222"], 5),
                ("User", vec!["bob"], 6),
                ("Port", vec!["22"], 7),
                ("SendEnv", vec!["a#b", "#c", "x\\y", "p\\ q"], 8),
                ("ProxyJump", vec!["a "], 10),
                ("LocalForward", vec!["b "], 11),
            ]
        );
        assert_eq!(web.incomplete, [bad_line(&env, ".ssh/config", 9)]);
        assert!(eval(&env, "db").incomplete.is_empty());
    }

    #[test]
    fn match_user_case_and_preset() {
        let (_dir, env) = home(&[(
            ".ssh/config",
            "User root\nMatch user Root\n  Port 1\nMatch user root,!admin\n  Port 2\nMatch localuser Me\n  Port 3\nMatch localuser me\n  Port 4\n",
        )]);
        assert_eq!(values(&eval(&env, "x"), "port"), ["2", "4"]);

        let (_dir, env) = home(&[(".ssh/config", "User #ops\nUser \"#ops\"\nMatch user \"#ops\"\n  Port 1\n")]);
        let ops = eval(&env, "x");
        assert_eq!(values(&ops, "port"), ["1"]);
        assert_eq!(ops.incomplete, [bad_line(&env, ".ssh/config", 1)]);

        let (_dir, env) = home(&[(".ssh/config", "Match user admin\n  Port 1\n  User other\nMatch user admin\n  Port 2\n")]);
        let preset = Preset {
            user: Some("admin".to_owned()),
            port: None,
        };
        let admin = evaluate(&load(&env).unwrap(), &env, "x", &preset);
        assert_eq!(values(&admin, "port"), ["1", "2"]);
        assert!(eval(&env, "x").active.is_empty());
    }

    #[test]
    fn match_all_position() {
        for (text, port, reason) in [
            ("Match all host x\n  Port 1\n", false, Some("bad")),
            ("Match canonical all\n  Port 1\n", false, Some("canonical")),
            ("Match all # trailing\n  Port 1\n", true, None),
            ("Match canonical final all\n  Port 1\n", false, Some("bad")),
            ("Match all \"#extra\"\n  Port 1\n", false, Some("bad")),
            ("Match host\n  Port 1\n", false, Some("bad")),
            ("Match \"#x\"\n  Port 1\n", false, Some("bad")),
            ("Match \"#x\" y\n  Port 1\n", false, Some("#x")),
        ] {
            let (_dir, env) = home(&[(".ssh/config", text)]);
            let x = eval(&env, "x");
            assert_eq!(!x.active.is_empty(), port, "{text}");
            let expected: Vec<_> = reason
                .map(|reason| match reason {
                    "bad" => bad_line(&env, ".ssh/config", 1),
                    criterion => unsupported_match(&env, criterion, 1),
                })
                .into_iter()
                .collect();
            assert_eq!(x.incomplete, expected, "{text}");
        }
    }

    #[test]
    fn bad_header_follows_block_state() {
        let (_dir, env) = home(&[(".ssh/config", "Host x\nMatch host\n  Port 1\nHost y\nHost \"y\n  Port 2\nHost x\n  Port 3\n")]);
        let x = eval(&env, "x");
        assert_eq!(lines(&x), [("Port", vec!["3"], 8)]);
        assert_eq!(x.incomplete, [bad_line(&env, ".ssh/config", 2)]);
        let y = eval(&env, "y");
        assert!(y.active.is_empty());
        assert_eq!(y.incomplete, [bad_line(&env, ".ssh/config", 5)]);
        let z = eval(&env, "z");
        assert!(z.active.is_empty());
        assert!(z.incomplete.is_empty());
    }

    #[test]
    fn aliases_in_order() {
        let (_dir, env) = home(&[(".ssh/config", "Host a b*\n  Port 1\nHost c a !d\nMatch host e\n")]);
        let aliases = load(&env).unwrap().aliases();
        let found: Vec<_> = aliases.iter().map(|(name, origin)| (name.as_str(), origin.line)).collect();
        assert_eq!(found, [("a", Some(1)), ("c", Some(3))]);
    }

    #[test]
    fn top_level_errors() {
        let (dir, env) = home(&[]);
        assert_eq!(load(&env).err(), Some(ImportError::NotFound(env.config.clone())));
        put(dir.path(), ".ssh/config", b"Host \xff\n");
        assert_eq!(load(&env).err(), Some(ImportError::NotUtf8(env.config.clone())));
    }
}
