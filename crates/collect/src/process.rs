//! Process snapshots, CPU usage and identity-checked signals. Times are truncated milliseconds.
//! Compare CPU counters only for matching boot, pid and start time over advancing uptime.
//!
//! Keep grep's per-line pid/file prefix and cut -s on passwd. Process names can contain
//! newlines and parentheses, and an unprefixed line could forge a section. Read stat before
//! cmdline and uid so pid reuse can mislabel a row but cannot give old text a new signal target
//! (except below).
//!
//! Use the shell's own read for self/status and $$ for the namespace link because readlink runs
//! in a child. Only interpolate validated Target fields and fixed signal names. Linux requires
//! a canonical boot UUID. Local macOS uses namespace zero and decimal boot seconds. Recheck
//! namespace, boot and start time on the server. Reject rates above 1000 Hz where distinct
//! ticks can collapse and bound ticks before shell multiplication. A failed kill with a
//! remaining pid directory only suggests denial. Trust only an exact final ROKAN-KILL line.
//!
//! shortcut: two windows stay open; closing them needs a pidfd, that is a program on the server.
//! (a) A process that dies and whose pid is reused within the same clock tick has the same start
//! time as the listed one and cannot be told apart at all. (b) Between the script's last check and
//! its `kill` there are microseconds in which the target can exit and its pid be reused (after a
//! full wrap of the pid counter); the signal then reaches the new process.

use std::collections::{HashMap, HashSet};

use crate::decimal;
use crate::script::{first, split};

pub const PROCESS_SCRIPT: &str = r#"exec 2>/dev/null
cd /proc || exit
printf '\n==> self <==\n'
m=
while read -r a c d; do [ "$a" = NSpid: ] && m="$c/$d"; done <self/status
printf '%s %s %s\n' "$$" "$m" "$(readlink "$$/ns/pid")"
printf '\n==> clock <==\n'
getconf CLK_TCK
getconf PAGESIZE
printf '\n==> boot <==\n'
cat sys/kernel/random/boot_id
printf '\n==> uptime <==\n'
cat uptime
printf '\n==> passwd <==\n'
cut -s -d: -f1,3 /etc/passwd | head -n 2000
printf '\n==> stat <==\n'
grep -a -H '' [0-9]*/stat
printf '\n==> cmdline <==\n'
grep -a -m 1 -H '' [0-9]*/cmdline | tr '\000' ' ' | LC_ALL=C cut -b 1-300
printf '\n==> uid <==\n'
grep -m 1 -H '^Uid:' [0-9]*/status
printf '\n==> end <==\n'
"#;

#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub uid: u32,
    pub user: Option<String>,
    pub state: char,
    pub threads: u32,
    pub resident: u64,
    pub cpu_ms: u64,
    pub started_ms: u64,
    pub name: String,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Listing {
    pub boot: String,
    pub uptime_ms: u64,
    pub space: Option<u64>,
    pub processes: Vec<Process>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pid: u32,
    started_ms: u64,
    boot: String,
    space: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Signal {
    Term,
    Kill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signalled {
    Sent,
    Gone,
    Denied,
    Changed,
    Foreign,
    Unknown,
}

impl Listing {
    pub fn target(&self, pid: u32) -> Option<Target> {
        let process = self.processes.iter().find(|process| process.pid == pid)?;
        Target::new(pid, process.started_ms, &self.boot, self.space?)
    }
}

impl Target {
    pub(crate) fn new(pid: u32, started_ms: u64, boot: &str, space: u64) -> Option<Self> {
        let local = space == 0 && decimal::<u64>(boot).is_some_and(|seconds| seconds > 0);
        if !(2..=4_194_304).contains(&pid) || !(local || canonical(boot)) {
            return None;
        }
        Some(Self {
            pid,
            started_ms,
            boot: boot.to_owned(),
            space,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn matches_local(&self, boot: &str, space: u64, started_ms: u64) -> bool {
        self.space == space && self.boot == boot && self.started_ms == started_ms
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SignalRequest<'a> {
    action: Signal,
    pid: u32,
    started_ms: u64,
    boot: &'a str,
    space: u64,
}

pub fn encode_signal_request(target: &Target, signal: Signal) -> String {
    serde_json::to_string(&SignalRequest {
        action: signal,
        pid: target.pid,
        started_ms: target.started_ms,
        boot: &target.boot,
        space: target.space,
    })
    .unwrap()
}

pub fn decode_signal_request(text: &str) -> Option<(Target, Signal)> {
    if text.len() > crate::agent::SIGNAL_LIMIT {
        return None;
    }
    let request: SignalRequest = crate::agent::object(text.as_bytes())?;
    Some((Target::new(request.pid, request.started_ms, request.boot, request.space)?, request.action))
}

pub fn kill_script(target: &Target, signal: Signal) -> String {
    let Target { pid, started_ms, boot, space } = target;
    let signal = match signal {
        Signal::Term => "TERM",
        Signal::Kill => "KILL",
    };
    format!(
        r#"exec 2>/dev/null
set -f
p={pid} t={started_ms} b={boot} n={space}
m=
while read -r a c d; do [ "$a" = NSpid: ] && m="$c/$d"; done </proc/self/status
[ "$m" = "$$/" ] && [ "$(readlink "/proc/$$/ns/pid")" = "pid:[$n]" ] || {{ echo 'ROKAN-KILL foreign'; exit; }}
read -r k </proc/sys/kernel/random/boot_id && [ "$k" = "$b" ] || {{ echo 'ROKAN-KILL changed'; exit; }}
[ -d "/proc/$p" ] || {{ echo 'ROKAN-KILL gone'; exit; }}
hz=$(getconf CLK_TCK) || {{ echo 'ROKAN-KILL unknown'; exit; }}
case $hz in [1-9]|[1-9][0-9]|[1-9][0-9][0-9]|1000) ;; *) echo 'ROKAN-KILL unknown'; exit ;; esac
r=$(cat "/proc/$p/stat") || {{ echo 'ROKAN-KILL unknown'; exit; }}
case $r in "$p ("*")"*) ;; *) echo 'ROKAN-KILL unknown'; exit ;; esac
x=${{r##*)}}
case $x in "  "*) echo 'ROKAN-KILL unknown'; exit ;; " "*) ;; *) echo 'ROKAN-KILL unknown'; exit ;; esac
set -- $x
[ $# -ge 20 ] || {{ echo 'ROKAN-KILL unknown'; exit; }}
case ${{20}} in ''|*[!0-9]*|0?*) echo 'ROKAN-KILL unknown'; exit ;; esac
[ "${{20}}" -le 9223372036854775 ] || {{ echo 'ROKAN-KILL unknown'; exit; }}
[ "$((${{20}} * 1000 / hz))" = "$t" ] || {{ echo 'ROKAN-KILL changed'; exit; }}
if kill -s {signal} "$p"; then echo 'ROKAN-KILL sent'
elif [ -d "/proc/$p" ]; then echo 'ROKAN-KILL denied'
else echo 'ROKAN-KILL gone'; fi
"#
    )
}

pub fn listing(output: &str) -> Option<Listing> {
    let found = split(output)?;
    let section = |name| first(&found, name);
    let mut clock = section("clock")?.split('\n');
    let hz = decimal::<u32>(clock.next()?).filter(|&hz| hz > 0)?;
    let page = decimal::<u64>(clock.next()?).filter(|&page| page > 0)?;
    let boot = section("boot")?.split('\n').next().filter(|boot| canonical(boot))?;
    let uptime_ms = uptime_ms(section("uptime")?)?;
    let users = users(section("passwd").unwrap_or_default());
    let commands = first_records(section("cmdline"), "cmdline");
    let uids = first_records(section("uid"), "status");
    let stats: Vec<(u32, &str)> = records(section("stat"), "stat").collect();
    let mut seen = HashSet::new();
    let mut processes: Vec<Process> = stats
        .chunk_by(|a, b| a.0 == b.0)
        .filter_map(|run| {
            let &(pid, _) = run.first()?;
            if !seen.insert(pid) {
                return None;
            }
            let text = run.iter().map(|&(_, text)| text).collect::<Vec<_>>().join("\n");
            let uid = effective(uids.get(&pid)?)?;
            Some(Process {
                uid,
                user: users.get(&uid).map(|&name| name.to_owned()),
                command: commands.get(&pid).map_or("", |command| command.trim_end()).to_owned(),
                ..stat(pid, &text, page, hz)?
            })
        })
        .collect();
    processes.sort_by_key(|process| process.pid);
    (!processes.is_empty()).then(|| Listing {
        boot: boot.to_owned(),
        uptime_ms,
        space: section("self").and_then(space),
        processes,
    })
}

fn records<'a>(text: Option<&'a str>, file: &'a str) -> impl Iterator<Item = (u32, &'a str)> {
    text.unwrap_or_default().split('\n').filter_map(move |line| {
        let (pid, rest) = line.split_once('/')?;
        Some((decimal(pid)?, rest.strip_prefix(file)?.strip_prefix(':')?))
    })
}

fn first_records<'a>(text: Option<&'a str>, file: &'a str) -> HashMap<u32, &'a str> {
    let mut first = HashMap::new();
    for (pid, rest) in records(text, file) {
        first.entry(pid).or_insert(rest);
    }
    first
}

fn stat(pid: u32, text: &str, page: u64, hz: u32) -> Option<Process> {
    let milliseconds = |ticks: u64| u64::try_from(u128::from(ticks) * 1000 / u128::from(hz)).ok();
    let (head, rest) = text.split_once('(')?;
    decimal::<u32>(head.strip_suffix(' ')?).filter(|&inner| inner == pid)?;
    let (name, fields) = rest.rsplit_once(')')?;
    let mut words = fields.split_ascii_whitespace();
    let mut state = words.next()?.chars();
    let (Some(state), None) = (state.next(), state.next()) else { return None };
    let parent = decimal(words.next()?)?;
    let utime: u64 = decimal(words.nth(9)?)?;
    let stime = decimal(words.next()?)?;
    let threads = decimal(words.nth(4)?)?;
    let start = decimal(words.nth(1)?)?;
    let rss: u64 = decimal(words.nth(1)?)?;
    Some(Process {
        pid,
        parent,
        uid: 0,
        user: None,
        state,
        threads,
        resident: rss.saturating_mul(page),
        cpu_ms: milliseconds(utime.checked_add(stime)?)?,
        started_ms: milliseconds(start)?,
        name: name.to_owned(),
        command: String::new(),
    })
}

fn effective(line: &str) -> Option<u32> {
    let mut words = line.split_ascii_whitespace();
    words.next().filter(|&word| word == "Uid:")?;
    decimal(words.nth(1)?)
}

fn users(text: &str) -> HashMap<u32, &str> {
    let mut users = HashMap::new();
    for (name, uid) in text.split('\n').filter_map(|line| line.split_once(':')) {
        if let Some(uid) = decimal(uid)
            && !name.is_empty()
        {
            users.entry(uid).or_insert(name);
        }
    }
    users
}

fn space(text: &str) -> Option<u64> {
    let (shell, rest) = text.split('\n').next()?.split_once(' ')?;
    let (nspid, link) = rest.split_once(' ')?;
    decimal::<u32>(shell).filter(|_| nspid.strip_suffix('/') == Some(shell))?;
    decimal(link.strip_prefix("pid:[")?.strip_suffix(']')?)
}

fn uptime_ms(text: &str) -> Option<u64> {
    let (whole, fraction) = text.split([' ', '\n']).next()?.split_once('.')?;
    let fraction = decimal::<u64>(fraction).filter(|_| fraction.len() == 2)?;
    decimal::<u64>(whole)?.checked_mul(1000)?.checked_add(fraction * 10)
}

fn canonical(boot: &str) -> bool {
    boot.len() == 36
        && boot.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        })
}

pub fn signalled(output: &str) -> Signalled {
    match output.strip_suffix('\n').unwrap_or(output).rsplit('\n').next() {
        Some("ROKAN-KILL sent") => Signalled::Sent,
        Some("ROKAN-KILL gone") => Signalled::Gone,
        Some("ROKAN-KILL denied") => Signalled::Denied,
        Some("ROKAN-KILL changed") => Signalled::Changed,
        Some("ROKAN-KILL foreign") => Signalled::Foreign,
        _ => Signalled::Unknown,
    }
}

pub fn usage(previous: Option<&Listing>, next: &Listing) -> Vec<Option<u32>> {
    let paired = previous
        .filter(|previous| previous.boot == next.boot)
        .and_then(|previous| Some((previous, u128::from(next.uptime_ms.checked_sub(previous.uptime_ms)?))))
        .filter(|&(_, span)| span > 0);
    let Some((previous, span)) = paired else {
        return vec![None; next.processes.len()];
    };
    let before: HashMap<(u32, u64), u64> = previous
        .processes
        .iter()
        .map(|process| ((process.pid, process.started_ms), process.cpu_ms))
        .collect();
    next.processes
        .iter()
        .map(|process| {
            let delta = process.cpu_ms.checked_sub(*before.get(&(process.pid, process.started_ms))?)?;
            Some(u32::try_from((u128::from(delta) * 1000 + span / 2) / span).unwrap_or(u32::MAX))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOT: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
    const SELF: &str = "4321 4321/ pid:[4026531836]";
    const PASSWD: &str = "root:0\ndaemon:1\nwww-data:33\nalice:1000\n";
    const STAT: &str = "1/stat:1 (systemd) S 0 1 1 0 -1 4194560 52311 1893042 98 1532 412 977 3810 2290 20 0 1 0 15 172154880 3211 18446744073709551615 1 1 0 0 0 0 671173123 4096 1260 0 0 0 17 3 0 0 0 0 0 0 0 0 0 0 0 0 0
1500/stat:1500 (bash) R 1499 1500 1500 34816 1530 4194304 2210 15122 0 3 31 12 120 40 20 0 1 0 98765 8908800 1342 18446744073709551615 1 1 0 0 0 0 65536 3670020 1266777851 0 0 0 17 1 0 0 0 0 0 0 0 0 0 0 0 0 0
2/stat:2 (kthreadd) S 0 0 0 0 -1 2129984 0 0 0 0 0 7 0 0 20 0 1 0 15 0 0 18446744073709551615 0 0 0 0 0 0 0 2147483647 0 0 0 0 17 2 0 0 0 0 0 0 0 0 0 0 0 0 0
2048/stat:2048 (worker) S 731 731 731 0 -1 4194624 100 0 0 0 5000 1500 0 0 20 0 8 0 200000 524288000 25600 18446744073709551615 1 1 0 0 0 0 0 4096 0 0 0 0 17 0 0 0 0 0 0 0 0 0 0 0 0 0 0
731/stat:731 (nginx) S 1 731 731 0 -1 4194624 4511 0 3 0 2087 1024 0 0 20 0 4 0 3456 147456000 2048 18446744073709551615 1 1 0 0 0 0 0 1073745920 402745863 0 0 0 17 1 0 0 0 0 0 0 0 0 0 0 0 0 0
";
    const CMDLINE: &str = "1/cmdline:/sbin/init splash \n1500/cmdline:bash --login \n2048/cmdline:/usr/bin/worker --queue jobs \n731/cmdline:nginx: master process /usr/sbin/nginx -g daemon off; \n";
    const UID: &str = "1/status:Uid:\t0\t0\t0\t0\n1500/status:Uid:\t1000\t1000\t1000\t1000\n2/status:Uid:\t0\t0\t0\t0\n2048/status:Uid:\t1001\t1001\t1001\t1001\n731/status:Uid:\t0\t33\t33\t33\n";
    const FIELDS: &str = "S 1 1 1 0 -1 4194304 0 0 0 0 10 5 0 0 20 0 1 0 100 1000 25 0 0";

    fn output(stat: &str, cmdline: &str, uid: &str) -> String {
        format!(
            "\n==> self <==\n{SELF}\n\n==> clock <==\n100\n4096\n\n==> boot <==\n{BOOT}\n\n==> uptime <==\n12345.67 54321.00\n\n==> passwd <==\n{PASSWD}\n==> stat <==\n{stat}\n==> cmdline <==\n{cmdline}\n==> uid <==\n{uid}\n==> end <==\n"
        )
    }

    fn fixture() -> String {
        output(STAT, CMDLINE, UID)
    }

    fn stat(pid: u32, name: &str) -> String {
        format!("{pid}/stat:{pid} ({name}) {FIELDS}\n")
    }

    fn line(pid: &str, fields: &str) -> String {
        format!("{pid}/stat:{pid} (p) {fields}\n")
    }

    fn uid(pid: u32) -> String {
        format!("{pid}/status:Uid:\t0\t0\t0\t0\n")
    }

    fn uids(pids: impl IntoIterator<Item = u32>) -> String {
        pids.into_iter().map(uid).collect()
    }

    fn parsed(output: &str) -> Listing {
        listing(output).expect("a listing")
    }

    fn pids(output: &str) -> Vec<u32> {
        parsed(output).processes.iter().map(|process| process.pid).collect()
    }

    fn commands(listing: &Listing) -> Vec<(u32, &str)> {
        listing.processes.iter().map(|process| (process.pid, process.command.as_str())).collect()
    }

    fn sample(pid: u32, started_ms: u64, cpu_ms: u64) -> Process {
        Process {
            pid,
            parent: 1,
            uid: 0,
            user: None,
            state: 'S',
            threads: 1,
            resident: 0,
            cpu_ms,
            started_ms,
            name: "p".to_owned(),
            command: String::new(),
        }
    }

    fn built(uptime_ms: u64, processes: &[(u32, u64, u64)]) -> Listing {
        Listing {
            boot: BOOT.to_owned(),
            uptime_ms,
            space: Some(4026531836),
            processes: processes.iter().map(|&(pid, started_ms, cpu_ms)| sample(pid, started_ms, cpu_ms)).collect(),
        }
    }

    #[test]
    fn a_listing_parses() {
        let expected = Listing {
            boot: BOOT.to_owned(),
            uptime_ms: 12_345_670,
            space: Some(4026531836),
            processes: vec![
                Process {
                    pid: 1,
                    parent: 0,
                    uid: 0,
                    user: Some("root".to_owned()),
                    state: 'S',
                    threads: 1,
                    resident: 13152256,
                    cpu_ms: 13890,
                    started_ms: 150,
                    name: "systemd".to_owned(),
                    command: "/sbin/init splash".to_owned(),
                },
                Process {
                    pid: 2,
                    parent: 0,
                    uid: 0,
                    user: Some("root".to_owned()),
                    state: 'S',
                    threads: 1,
                    resident: 0,
                    cpu_ms: 70,
                    started_ms: 150,
                    name: "kthreadd".to_owned(),
                    command: String::new(),
                },
                Process {
                    pid: 731,
                    parent: 1,
                    uid: 33,
                    user: Some("www-data".to_owned()),
                    state: 'S',
                    threads: 4,
                    resident: 8388608,
                    cpu_ms: 31110,
                    started_ms: 34560,
                    name: "nginx".to_owned(),
                    command: "nginx: master process /usr/sbin/nginx -g daemon off;".to_owned(),
                },
                Process {
                    pid: 1500,
                    parent: 1499,
                    uid: 1000,
                    user: Some("alice".to_owned()),
                    state: 'R',
                    threads: 1,
                    resident: 5496832,
                    cpu_ms: 430,
                    started_ms: 987650,
                    name: "bash".to_owned(),
                    command: "bash --login".to_owned(),
                },
                Process {
                    pid: 2048,
                    parent: 731,
                    uid: 1001,
                    user: None,
                    state: 'S',
                    threads: 8,
                    resident: 104857600,
                    cpu_ms: 65000,
                    started_ms: 2000000,
                    name: "worker".to_owned(),
                    command: "/usr/bin/worker --queue jobs".to_owned(),
                },
            ],
        };
        assert_eq!(listing(&fixture()), Some(expected));
    }

    #[test]
    fn a_name_with_parentheses_and_a_newline_parses() {
        let stat = "77/stat:77 (a) (b\n77/stat:c) R 1 77 77 0 -1 4194304 0 0 0 0 10 5 0 0 20 0 3 0 100 1000 25 0 0\n";
        let listing = parsed(&output(stat, "", &uid(77)));
        let [process] = &listing.processes[..] else { panic!("one process") };
        assert_eq!(
            (
                process.name.as_str(),
                process.state,
                process.parent,
                process.threads,
                process.cpu_ms,
                process.started_ms,
                process.resident
            ),
            ("a) (b\nc", 'R', 1, 3, 150, 1000, 102400)
        );
    }

    #[test]
    fn a_command_line_cannot_forge_another_process() {
        let stat = stat(1, "init") + &stat(300, "evil");
        let honest = "1/cmdline:/sbin/init \n300/cmdline:sh -c x \n";
        let forged = format!(
            "{honest}300/cmdline:1/stat:1 (init) S 0 1 1 0 -1 4194304 0 0 0 0 99 99 0 0 20 0 1 0 100 1000 25\n300/cmdline:==> stat <==\n300/cmdline:9/stat:9 (fake) {FIELDS}\n"
        );
        let uid = uids([1, 300, 9]);
        let expected = parsed(&output(&stat, honest, &uid));
        assert_eq!(parsed(&output(&stat, &forged, &uid)), expected);
        assert_eq!(commands(&expected), [(1, "/sbin/init"), (300, "sh -c x")]);
    }

    #[test]
    fn a_stat_whose_inner_pid_differs_from_its_label_is_dropped() {
        let stat = stat(6, "x").replacen("6/stat:", "5/stat:", 1) + &stat(7, "y");
        assert_eq!(pids(&output(&stat, "", &uids([5, 6, 7]))), [7]);
    }

    #[test]
    fn lines_are_split_on_lf_only() {
        let stat = stat(1, "a") + " " + &stat(2, "b");
        let listing = parsed(&output(&stat, "1/cmdline:a\rb c \n", &uids([1, 2])));
        assert_eq!(commands(&listing), [(1, "a\rb c")]);
    }

    #[test]
    fn lines_without_a_pid_prefix_or_of_another_section_are_dropped() {
        let stat = [
            stat(1, "a"),
            stat(2, "b").replacen("2/stat:", "stat:", 1),
            stat(3, "c").replacen("3/stat:", "x3/stat:", 1),
            stat(4, "d").replacen("4/stat:", "4/cmdline:", 1),
            stat(5, "e").replacen("5/stat:", "/stat:", 1),
            stat(6, "f"),
            stat(7, "g"),
            stat(8, "h").replacen("8/stat:", "8/stats:", 1),
        ]
        .concat();
        let uid = uids([1, 2, 3, 4, 5, 6, 8]) + "7/stat:Uid:\t0\t0\t0\t0\n";
        let listing = parsed(&output(&stat, "6/status:evil \n6/cmdline:good \n", &uid));
        assert_eq!(commands(&listing), [(1, ""), (6, "good")]);
    }

    #[test]
    fn a_process_missing_a_field_or_its_uid_is_dropped() {
        let stat = [
            line("1", "S 1 1 1 0 -1 4194304 0 0 0 0 10 5 0 0 20 0 1 0 100 1000"),
            line("2", "S 1 1 1 0 -1 4194304 0 0 0 0 10 x 0 0 20 0 1 0 100 1000 25"),
            "3/stat:3 (c S 1 1 1 0 -1 4194304 0 0 0 0 10 5 0 0 20 0 1 0 100 1000 25\n".to_owned(),
            stat(4, "d"),
            stat(5, "e"),
            stat(6, "f"),
            line("7", "SS 1 1 1 0 -1 4194304 0 0 0 0 10 5 0 0 20 0 1 0 100 1000 25"),
            line("8", " 1 1 1 0 -1 4194304 0 0 0 0 10 5 0 0 20 0 1 0 100 1000 25"),
        ]
        .concat();
        let uid = uids([1, 2, 3, 6, 7, 8]) + "5/status:Uid:\t0\n";
        assert_eq!(pids(&output(&stat, "", &uid)), [6]);
    }

    #[test]
    fn numbers_that_overflow_or_a_negative_rss_drop_the_process() {
        let stat = [
            line("1", "S 1 1 1 0 -1 4194304 0 0 0 0 18446744073709551615 1 0 0 20 0 1 0 100 1000 25"),
            line("2", "S 4294967296 1 1 0 -1 4194304 0 0 0 0 10 5 0 0 20 0 1 0 100 1000 25"),
            line("3", "S 1 1 1 0 -1 4194304 0 0 0 0 10 5 0 0 20 0 1 0 100 1000 -1"),
            line("4", "S 1 1 1 0 -1 4194304 0 0 0 0 10 5 0 0 20 0 1 0 18446744073709551616 1000 25"),
            line("5", "S 1 1 1 0 -1 4194304 0 0 0 0 10 5 0 0 20 0 4294967296 0 100 1000 25"),
            line("4294967296", FIELDS),
            line("6", "S 1 1 1 0 -1 4194304 0 0 0 0 10 5 0 0 20 0 1 0 100 1000 18446744073709551615"),
        ]
        .concat();
        let listing = parsed(&output(&stat, "", &uids([1, 2, 3, 4, 5, 6])));
        assert_eq!(listing.processes.iter().map(|p| (p.pid, p.resident)).collect::<Vec<_>>(), [(6, u64::MAX)]);
    }

    #[test]
    fn the_first_of_duplicate_sections_and_records_wins() {
        let stats = stat(1, "a") + &stat(2, "b") + &stat(1, "again");
        let uid = uids([1, 2, 3]) + "1/status:Uid:\t0\t5\t5\t5\n";
        let text = output(&stats, "1/cmdline:first \n1/cmdline:second \n", &uid).replace(
            "\n==> end <==\n",
            &format!("\n==> stat <==\n{}\n==> clock <==\n0\n0\n\n==> end <==\n", stat(3, "c")),
        );
        let listing = parsed(&text);
        assert_eq!(listing.processes[0].cpu_ms, 150);
        assert_eq!(
            listing
                .processes
                .iter()
                .map(|p| (p.pid, p.uid, p.name.as_str(), p.command.as_str()))
                .collect::<Vec<_>>(),
            [(1, 0, "a", "first"), (2, 0, "b", "")]
        );
    }

    #[test]
    fn the_namespace_is_known_only_when_the_shell_is_native() {
        assert_eq!(parsed(&fixture()).space, Some(4026531836));
        for shell in [
            "4321 4321/1 pid:[4026531836]",
            "4321 4321/1 5 pid:[4026531836]",
            "4321 4322/ pid:[4026531836]",
            "4321  pid:[4026531836]",
            "4321 4321/ pid:[x]",
            "4321 4321/ pid:4026531836",
            "4321 4321/ mnt:[4026531836]",
            "4321 4321/ pid:[4026531836] ",
            "4321 4321/ pid:[18446744073709551616]",
            " 4321 4321/ pid:[4026531836]",
            "",
        ] {
            let listing = parsed(&fixture().replace(SELF, shell));
            assert_eq!((listing.space, listing.processes.len()), (None, 5), "{shell:?}");
        }
        let without = parsed(&fixture().replace(&format!("\n==> self <==\n{SELF}\n"), ""));
        assert_eq!((without.space, without.processes.len()), (None, 5));
    }

    #[test]
    fn passwd_lines_of_the_wrong_shape_are_skipped() {
        let passwd = "alice\nalice:x:1000\nalice:\n:33\nroot:0\nbob:1000\nalice:1000\nwww-data:33\n";
        let listing = parsed(&fixture().replace(PASSWD, passwd));
        assert_eq!(
            listing.processes.iter().map(|p| (p.pid, p.user.as_deref())).collect::<Vec<_>>(),
            [(1, Some("root")), (2, Some("root")), (731, Some("www-data")), (1500, Some("bob")), (2048, None)]
        );
    }

    #[test]
    fn a_cut_or_empty_listing_is_not_a_listing() {
        let whole = fixture();
        assert!(listing(&whole).is_some());
        for broken in [
            whole.replace("\n==> end <==\n", ""),
            whole.replace("\n==> clock <==\n100\n4096\n", ""),
            whole.replace("100\n4096\n", "100\n0\n"),
            whole.replace("100\n4096\n", "0\n4096\n"),
            whole.replace("100\n4096\n", "100\n"),
            whole.replace(&format!("\n==> boot <==\n{BOOT}\n"), ""),
            whole.replace(BOOT, &BOOT.to_uppercase()),
            whole.replace(BOOT, &BOOT[..35]),
            whole.replace(BOOT, &BOOT.replace('-', "0")),
            whole.replace(BOOT, &format!("{BOOT} ")),
            whole.replace("12345.67 54321.00", "soon"),
            whole.replace("\n==> uptime <==\n12345.67 54321.00\n", ""),
            output("", CMDLINE, UID),
            output(STAT, CMDLINE, ""),
        ] {
            assert_eq!(listing(&broken), None);
        }
    }

    #[test]
    fn hostile_text_never_panics() {
        let fffd = "\u{fffd}".repeat(1000);
        let inputs = [
            String::new(),
            "==> end <==\n".to_owned(),
            "\n==> stat <==\n\n==> end <==\n".to_owned(),
            "\n==> end <==\n\n==> end <==\n".to_owned(),
            output(&format!("1/stat:1 (x{}\n", ")".repeat(10_000)), "", &uid(1)),
            output(&format!("1/stat:{})(\n", ")".repeat(10_000)), "", &uid(1)),
            output("1/stat:(\n1/stat:)\n1/stat:1 )(\n1/stat:1 ()\n", "", &uid(1)),
            output(
                &format!("1/stat:{fffd}\n{fffd}/stat:{fffd}\n"),
                &format!("1/cmdline:{fffd}\n"),
                &format!("1/status:{fffd}\n"),
            ),
            output("1/stat:1 (\0) S\0 1\n", "1/cmdline:\0\0\0\n", "1/status:Uid:\0\n"),
            output(&stat(1, "a"), &format!("1/cmdline:{}\n", "a".repeat(2 << 20)), &uid(1)),
            output(&format!("1/stat:{}\n", "1 ".repeat(1 << 20)), "", &uid(1)),
            fixture().replace("12345.67", "1e400"),
            fixture().replace("12345.67", "-1"),
            fixture().replace(SELF, &fffd),
            fixture().replace(PASSWD, &format!("{fffd}:{fffd}\n:\n::\n")),
        ];
        for input in &inputs {
            if let Some(listing) = listing(input) {
                usage(Some(&listing), &listing);
                for process in &listing.processes {
                    let _ = listing.target(process.pid);
                }
            }
        }
    }

    #[test]
    fn linux_ticks_become_milliseconds() {
        let stat = line("10", "S 1 1 1 0 -1 4194304 0 0 0 0 200 50 0 0 20 0 1 0 5000 1000 25");
        let text = output(&stat, "", &uid(10));
        let first = parsed(&text);
        let process = &first.processes[0];
        assert_eq!((process.cpu_ms, process.started_ms, first.uptime_ms), (2500, 50000, 12345670));
        let faster = parsed(&text.replace("100\n4096", "250\n4096"));
        assert_eq!((faster.processes[0].cpu_ms, faster.processes[0].started_ms), (1000, 20000));
        assert_eq!(listing(&text.replace("200 50", "1844674407370955161 1")), None);
        assert_eq!(listing(&text.replace("5000 1000", "1844674407370955162 1000")), None);
        let wide = text.replace("100\n4096", "1000\n4096").replace("200 50", "18446744073709551614 1");
        assert_eq!(parsed(&wide).processes[0].cpu_ms, u64::MAX);
    }

    #[test]
    fn usage_is_unchanged_by_the_new_units() {
        let snapshot = |uptime: &str, rows: &[(u32, u64, u64)]| {
            let mut stats = String::new();
            for (pid, start, ticks) in rows {
                stats.push_str(&line(
                    &pid.to_string(),
                    &format!("S 1 1 1 0 -1 4194304 0 0 0 0 {ticks} 0 0 0 20 0 1 0 {start} 1000 25"),
                ));
            }
            parsed(&output(&stats, "", &uids(rows.iter().map(|row| row.0))).replace("12345.67", uptime))
        };
        let before = snapshot("10.00", &[(10, 100, 1000), (11, 100, 50), (12, 100, 0)]);
        let after = snapshot("15.00", &[(10, 100, 1100), (11, 200, 60), (13, 100, 5)]);
        assert_eq!(usage(Some(&before), &after), [Some(200), None, None]);
        let after = snapshot("15.00", &[(10, 100, 900), (11, 100, 100), (12, 100, 2000)]);
        assert_eq!(usage(Some(&before), &after), [None, Some(100), Some(4000)]);
    }

    #[test]
    fn usage_pairs_by_pid_and_start() {
        let before = built(1000, &[(10, 100, 1000), (11, 100, 50), (12, 100, 0)]);
        let after = built(1500, &[(10, 100, 1100), (11, 200, 60), (13, 100, 5)]);
        assert_eq!(usage(Some(&before), &after), [Some(200), None, None]);
        assert_eq!(usage(None, &after), [None, None, None]);
        let rebooted = Listing {
            boot: "1f8fad5b-d9cb-469f-a165-70867728950e".to_owned(),
            ..after.clone()
        };
        assert_eq!(usage(Some(&before), &rebooted), [None, None, None]);
        let mut local = before.clone();
        local.boot = "1765000000".into();
        let next = Listing {
            boot: local.boot.clone(),
            ..after
        };
        assert_eq!(usage(Some(&local), &next), [Some(200), None, None]);
        assert_eq!(usage(Some(&built(1000, &[(10, 100, 0)])), &built(1200, &[(10, 100, 800)])), [Some(4000)]);
    }

    #[test]
    fn usage_survives_zero_and_backward_clocks() {
        let before = built(1000, &[(10, 100, 1000), (11, 100, 50)]);
        assert_eq!(usage(Some(&before), &built(1000, &[(10, 100, 1100), (11, 100, 60)])), [None, None]);
        assert_eq!(usage(Some(&before), &built(900, &[(10, 100, 1100), (11, 100, 60)])), [None, None]);
        assert_eq!(usage(Some(&before), &built(1500, &[(10, 100, 900), (11, 100, 100)])), [None, Some(100)]);
        assert_eq!(usage(Some(&built(0, &[(10, 0, 0)])), &built(1, &[(10, 0, u64::MAX)])), [Some(u32::MAX)]);
        assert_eq!(usage(Some(&built(0, &[(10, 0, 0)])), &built(16, &[(10, 0, 1)])), [Some(63)]);
    }

    #[test]
    fn the_kill_script_is_fixed_text_around_five_validated_values() {
        let target = parsed(&fixture()).target(1500).expect("a target");
        let term = kill_script(&target, Signal::Term);
        assert_eq!(
            term,
            r#"exec 2>/dev/null
set -f
p=1500 t=987650 b=0f8fad5b-d9cb-469f-a165-70867728950e n=4026531836
m=
while read -r a c d; do [ "$a" = NSpid: ] && m="$c/$d"; done </proc/self/status
[ "$m" = "$$/" ] && [ "$(readlink "/proc/$$/ns/pid")" = "pid:[$n]" ] || { echo 'ROKAN-KILL foreign'; exit; }
read -r k </proc/sys/kernel/random/boot_id && [ "$k" = "$b" ] || { echo 'ROKAN-KILL changed'; exit; }
[ -d "/proc/$p" ] || { echo 'ROKAN-KILL gone'; exit; }
hz=$(getconf CLK_TCK) || { echo 'ROKAN-KILL unknown'; exit; }
case $hz in [1-9]|[1-9][0-9]|[1-9][0-9][0-9]|1000) ;; *) echo 'ROKAN-KILL unknown'; exit ;; esac
r=$(cat "/proc/$p/stat") || { echo 'ROKAN-KILL unknown'; exit; }
case $r in "$p ("*")"*) ;; *) echo 'ROKAN-KILL unknown'; exit ;; esac
x=${r##*)}
case $x in "  "*) echo 'ROKAN-KILL unknown'; exit ;; " "*) ;; *) echo 'ROKAN-KILL unknown'; exit ;; esac
set -- $x
[ $# -ge 20 ] || { echo 'ROKAN-KILL unknown'; exit; }
case ${20} in ''|*[!0-9]*|0?*) echo 'ROKAN-KILL unknown'; exit ;; esac
[ "${20}" -le 9223372036854775 ] || { echo 'ROKAN-KILL unknown'; exit; }
[ "$((${20} * 1000 / hz))" = "$t" ] || { echo 'ROKAN-KILL changed'; exit; }
if kill -s TERM "$p"; then echo 'ROKAN-KILL sent'
elif [ -d "/proc/$p" ]; then echo 'ROKAN-KILL denied'
else echo 'ROKAN-KILL gone'; fi
"#
        );
        assert_eq!(kill_script(&target, Signal::Kill), term.replace("kill -s TERM", "kill -s KILL"));
        assert_eq!(term.matches("TERM").count(), 1);
    }

    #[test]
    fn the_scripts_keep_their_shape() {
        let at = |marker: &str| PROCESS_SCRIPT.find(marker).expect(marker);
        assert!(at("==> stat <==") < at("==> cmdline <==") && at("==> stat <==") < at("==> uid <=="));
        assert!(PROCESS_SCRIPT.ends_with("printf '\\n==> end <==\\n'\n"));
        assert_eq!(PROCESS_SCRIPT.matches("==> end <==").count(), 1);
        assert!(PROCESS_SCRIPT.contains("\ncut -s -d: -f1,3 /etc/passwd | head -n 2000\n"));
        let kill = kill_script(&built(1000, &[(4321, 987654, 0)]).target(4321).expect("a target"), Signal::Term);
        for script in [PROCESS_SCRIPT, &kill] {
            assert!(script.contains("$$/ns/pid") && !script.contains("self/ns/pid"), "{script}");
        }
    }

    #[test]
    fn a_passwd_line_that_is_a_separator_would_open_the_first_stat_section() {
        let forged = format!("root:0\n==> stat <==\n{}", stat(1, "forged"));
        let listing = parsed(&fixture().replace(PASSWD, &forged));
        assert_eq!(
            listing
                .processes
                .iter()
                .map(|p| (p.pid, p.name.as_str(), p.user.as_deref()))
                .collect::<Vec<_>>(),
            [(1, "forged", Some("root"))]
        );
    }

    #[test]
    fn the_uptime_is_checked_decimal_milliseconds() {
        let uptime = |word: &str| listing(&fixture().replace("12345.67", word)).map(|listing| listing.uptime_ms);
        assert_eq!(uptime("12345.67"), Some(12_345_670));
        assert_eq!(uptime("0.05"), Some(50));
        assert_eq!(uptime("18446744073709551.61"), Some(u64::MAX - 5));
        for word in [
            "1e3",
            "+1.00",
            "-1.00",
            "12",
            "12.",
            ".50",
            "12.5",
            "12.345",
            "1.0e",
            " 12.34",
            "12.34\r",
            "18446744073709551.62",
            "184467440737095516.16",
            "18446744073709551616.00",
        ] {
            assert_eq!(uptime(word), None, "{word:?}");
        }
    }

    #[test]
    fn a_target_comes_only_from_a_sound_listing() {
        let mut listing = parsed(&fixture());
        listing.processes.extend([sample(0, 1, 0), sample(4_194_304, 1, 0), sample(4_194_305, 1, 0)]);
        for pid in [0, 1, 4_194_305, 3] {
            assert_eq!(listing.target(pid), None, "{pid}");
        }
        assert_eq!(listing.target(2).map(|target| target.pid()), Some(2));
        assert_eq!(listing.target(4_194_304).map(|target| target.pid()), Some(4_194_304));
        for boot in ["; rm -rf ~", &BOOT.to_uppercase(), ""] {
            let unsound = Listing {
                boot: boot.to_owned(),
                ..listing.clone()
            };
            assert_eq!(unsound.target(2), None, "{boot:?}");
        }
        let foreign = Listing { space: None, ..listing };
        assert_eq!(foreign.target(2), None);
    }

    #[test]
    fn signalled_reads_only_the_last_line() {
        for (line, answer) in [
            ("sent", Signalled::Sent),
            ("gone", Signalled::Gone),
            ("denied", Signalled::Denied),
            ("changed", Signalled::Changed),
            ("foreign", Signalled::Foreign),
            ("unknown", Signalled::Unknown),
        ] {
            assert_eq!(signalled(&format!("ROKAN-KILL {line}\n")), answer);
            assert_eq!(signalled(&format!("noise\nROKAN-KILL sent\nmore noise\nROKAN-KILL {line}\n")), answer);
            assert_eq!(signalled(&format!("ROKAN-KILL {line}\n\n")), Signalled::Unknown);
        }
        for other in [
            "ROKAN-KILL sent\nanother line\n",
            "ROKAN-KILL sent please\n",
            "ROKAN-KILL sent\r\n",
            "ROKAN-KILL sent\n\n",
            "ROKAN-KILL sent\n \n",
            " ROKAN-KILL sent\n",
            "ROKAN-KILL SENT\n",
            "",
            "\n\n",
        ] {
            assert_eq!(signalled(other), Signalled::Unknown, "{other:?}");
        }
    }
}
