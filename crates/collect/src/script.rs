//! Exec collection scripts and the section format shared with agent output and process.rs.
//! Quote proc paths as shell literals. Put each ==> name <== marker after an extra LF even if
//! the preceding text has none. Remove only that LF. Keep the first occurrence and require ==>
//! end <== as the last nonempty line to detect truncation.
//!
//! Retry df without -l only on empty output. GNU df can fail after returning useful rows and
//! retrying can touch network mounts. Buffer NVIDIA rows until success because a timed-out
//! probe may print partial results.
//!
//! COMMAND evaluates what sh_input makes of a script. The first line names a word that the script does not contain, and
//! the same word behind the script tells that all of it arrived: without it the connection broke on the way, and the
//! command exits with 1 before it runs anything.
//! Keep it on one line, single-quoted and free of embedded single quotes and `!`: the login shell may be fish or csh.
//! It unsets its variables before the script starts. The script is never an argument of a program, whose length has a
//! limit: a busybox can lack the builtin `[` and `printf`. The word is looked for before it is cut off, because bash 3.2
//! takes minutes to cut a missing suffix off a megabyte.
//!
//! FOLLOW reads one quoted command line and keeps the remaining stdin open as a cancellation
//! signal. The watcher owns an explicit stdin descriptor because background jobs default to
//! /dev/null. Replacing the child shell lets the watcher signal the actual Docker or sudo PID.

use zeroize::Zeroizing;

use crate::{PROC_FILES, Raw};

pub const COMMAND: &str = r#"/bin/sh -c 'IFS= read -r rokan_e || exit 1; rokan_s=$(cat); case $rokan_s in *"$rokan_e") eval "unset rokan_e rokan_s;${rokan_s%?"$rokan_e"}";; *) exit 1;; esac'"#;
pub const C_MESSAGES: &str = "LC_MESSAGES=C ";

pub const FOLLOW: &str = r#"/bin/sh -c 'IFS= read -r job || exit 1
exec 3<&0
eval "exec $job" </dev/null 3<&- &
pid=$!
(IFS= read -r _ || kill "$pid" 2>/dev/null) <&3 &
watcher=$!
wait "$pid"
rc=$?
kill "$watcher" 2>/dev/null
wait "$watcher" 2>/dev/null
exit "$rc"'"#;

macro_rules! system_fields {
    () => {
        r#"printf '\n==> kernel <==\n'; uname -r 2>/dev/null; printf '\n==> os-release <==\n'; cat /etc/os-release 2>/dev/null || cat /usr/lib/os-release 2>/dev/null;"#
    };
}

pub const SYSTEM_SCRIPT: &str = concat!(system_fields!(), r#" printf '\n==> end <==\n'"#);

macro_rules! gpu_rows {
    () => {
        r#"{
for d in /sys/class/drm/card*/device; do
    case "$d" in *-*) continue ;; esac
    vendor=$(cat "$d/vendor") || continue
    device=$(cat "$d/device")
    printf 'card\t%s\t%s\n' "$vendor" "$device"
    [ "$vendor" = 0x1002 ] || continue
    busy=$(cat "$d/gpu_busy_percent")
    used=$(cat "$d/mem_info_vram_used")
    total=$(cat "$d/mem_info_vram_total")
    [ -n "$busy$used$total" ] || continue
    printf 'amd\t%s\t%s\t%s\t%s\n' "$busy" "$used" "$total" "$(cat "$d/product_name")"
done
if rows=$(timeout -s KILL 2 nvidia-smi --query-gpu=name,utilization.gpu,memory.used,memory.total --format=csv,noheader,nounits); then
    printf '%s\n' "$rows" | while IFS= read -r row; do
        [ -z "$row" ] || printf 'nvidia\t%s\n' "$row"
    done
fi
} 2>/dev/null
"#
    };
}

pub const GPU_SCRIPT: &str = gpu_rows!();

pub const INFO_SCRIPT: &str = concat!(
    r#"{
for f in cpuinfo meminfo; do
    printf '\n==> %s <==\n' "$f"
    cat "/proc/$f"
done
printf '\n==> block <==\n'
for d in /sys/block/*; do
    size=$(cat "$d/size") || continue
    printf '%s\t%s\t%s\t%s\n' "${d##*/}" "$size" "$(cat "$d/queue/rotational")" "$(cat "$d/device/model")"
done
printf '\n==> dmi <==\n'
printf '%s\n' "$(cat /sys/class/dmi/id/sys_vendor)" "$(cat /sys/class/dmi/id/product_name)"
printf '\n==> cgroup <==\n'
cat /proc/1/cgroup
printf '\n==> markers <==\n'
for f in .dockerenv proc/vz proc/bc; do
    [ -e "/$f" ] && printf '%s\n' "$f"
done
printf '\n==> arch <==\n'
uname -m
"#,
    system_fields!(),
    r#"
printf '\n==> gpu <==\n'
"#,
    gpu_rows!(),
    r#"printf '\n==> end <==\n'
} 2>/dev/null
"#
);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct System {
    pub distro_id: String,
    pub os: String,
    pub short: String,
    pub kernel: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sections<'a> {
    pub raw: Raw<'a>,
    pub gpu: Option<&'a str>,
    pub mounts: Option<&'a str>,
    pub df: Option<&'a str>,
}

pub fn script(proc: &str) -> String {
    let proc = quote(proc);
    let files = PROC_FILES.join(" ");
    format!(
        r#"for f in {files}; do printf '\n==> %s <==\n' "$f"; cat {proc}/"$f" 2>/dev/null; done; printf '\n==> gpu <==\n'; {GPU_SCRIPT}printf '\n==> end <==\n'"#
    )
}

pub fn disk_script(proc: &str) -> String {
    let proc = quote(proc);
    format!(
        r#"printf '\n==> mounts <==\n'; cat {proc}/mounts 2>/dev/null; printf '\n==> df <==\n'; d=$(LC_ALL=C df -P -k -l 2>/dev/null); if [ -n "$d" ]; then printf '%s\n' "$d"; else LC_ALL=C df -P -k 2>/dev/null; fi; printf '\n==> end <==\n'"#
    )
}

/// What to send to `COMMAND`. The parts are one script.
pub fn sh_input(parts: &[&[u8]]) -> Zeroizing<Vec<u8>> {
    let script = Zeroizing::new(parts.concat());
    let mut word = "rokan-end".to_owned();
    for n in 1.. {
        if !script.windows(word.len()).any(|found| found == word.as_bytes()) {
            break;
        }
        word = format!("rokan-end{n}");
    }
    Zeroizing::new([word.as_bytes(), b"\n", &script, b"\n", word.as_bytes(), b"\n"].concat())
}

pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

pub fn sections(output: &str) -> Option<Sections<'_>> {
    let found = split(output)?;
    let section = |name| first(&found, name);
    Some(Sections {
        raw: Raw::from(PROC_FILES.map(section)),
        gpu: section("gpu"),
        mounts: section("mounts"),
        df: section("df"),
    })
}

pub fn system(output: &str) -> System {
    system_from(&split(output).unwrap_or_default())
}

pub(super) fn system_from(found: &[(&str, &str)]) -> System {
    let kernel = first(found, "kernel").and_then(|text| text.lines().next()).unwrap_or_default();
    let release = first(found, "os-release").unwrap_or_default();
    let value = |key: &str| {
        let raw = release.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('=')).unwrap_or_default();
        let quoted = ['"', '\''].iter().find_map(|&quote| raw.strip_prefix(quote)?.strip_suffix(quote));
        quoted.unwrap_or(raw).trim()
    };
    let os = value("PRETTY_NAME");
    let short = match (value("NAME").split_whitespace().next(), value("VERSION_ID")) {
        (Some(name), version) if !version.is_empty() => format!("{name} {version}"),
        _ => os.to_owned(),
    };
    System {
        distro_id: value("ID").to_owned(),
        os: os.to_owned(),
        short,
        kernel: kernel.trim().to_owned(),
    }
}

pub fn join(sections: &[(&str, &[u8])]) -> Vec<u8> {
    let mut output = Vec::new();
    for (name, bytes) in sections {
        output.extend_from_slice(format!("\n==> {name} <==\n").as_bytes());
        output.extend_from_slice(bytes);
    }
    output.extend_from_slice(b"\n==> end <==\n");
    output
}

pub(crate) fn first<'a>(found: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    found.iter().find(|(found, _)| *found == name).map(|&(_, text)| text)
}

pub(crate) fn split(output: &str) -> Option<Vec<(&str, &str)>> {
    if output.split('\n').rev().find(|line| !line.is_empty())? != "==> end <==" {
        return None;
    }
    let mut found: Vec<(&str, &str)> = Vec::new();
    let mut open: Option<(&str, usize)> = None;
    let mut offset = 0;
    for line in output.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let Some(name) = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .strip_prefix("==> ")
            .and_then(|rest| rest.strip_suffix(" <=="))
        else {
            continue;
        };
        if let Some((previous, from)) = open {
            let text = &output[from..start];
            found.push((previous, text.strip_suffix('\n').unwrap_or(text)));
        }
        open = Some((name, offset));
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::path::Path;
    use std::process::{Command, Output, Stdio};

    use super::*;

    fn fed(program: &str, args: &[&str], input: &[u8]) -> Output {
        let mut child = Command::new(program)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    }

    fn shells() -> impl Iterator<Item = (&'static str, &'static [&'static str])> {
        let known: [(_, &[_]); 6] = [
            ("/bin/sh", &[]),
            ("/bin/dash", &[]),
            ("/bin/bash", &["--posix"]),
            ("/bin/zsh", &["--emulate", "sh"]),
            ("/bin/ksh", &[]),
            ("/bin/busybox", &["sh"]),
        ];
        known.into_iter().filter(|(program, _)| Path::new(program).exists())
    }

    fn sh((program, args): (&str, &[&str]), command: &str, input: &[u8]) -> Output {
        let inner = command.strip_prefix("/bin/sh -c '").and_then(|rest| rest.strip_suffix('\'')).unwrap();
        fed(program, &[args, &["-c", inner]].concat(), input)
    }

    #[test]
    fn a_whole_script_runs_as_if_it_was_read_directly() {
        let long = format!("{}printf long", "# comment\n".repeat(20_000));
        let scripts: [&[u8]; 25] = [
            b"",
            b"\n\n",
            b"printf hi",
            b"exit 7\n",
            b"false",
            b"set -e\nfalse\necho no",
            b"trap 'echo bye' EXIT\nexit 3",
            b"kill -9 $$",
            b"cat <<E\nbody $HOME\nE",
            b"cat <<'E'\nbody $HOME\nE\n\n",
            b"cat <<E\nno end",
            b"cat; echo end",
            b"read x; echo \"[$x]$?\"",
            b"echo \"$#,$1,$?,$rokan_s,$rokan_e\"",
            b"#!/bin/sh\necho x # comment",
            b"echo 'a\\b%d' \"\\\\\" a\\",
            b"echo a\r\n",
            "echo 中文".as_bytes(),
            b"echo \xff\xfe\xc4",
            b"echo x\nrokan-end\necho y",
            b"# rokan-end\n\n\n\necho y",
            b"echo rokan-end; echo rokan-end1",
            b"echo ok\necho (",
            b"echo '",
            long.as_bytes(),
        ];
        for script in scripts {
            for shell in shells() {
                let direct = sh(shell, r#"/bin/sh -c 'eval "$(cat)"'"#, script);
                assert_eq!(
                    sh(shell, COMMAND, &sh_input(&[script])),
                    direct,
                    "{shell:?} {}",
                    String::from_utf8_lossy(script)
                );
            }
        }
    }

    #[test]
    fn a_script_that_was_cut_off_does_nothing() {
        let script = sh_input(&[b"echo a\n# rokan-", b"end\n\n\necho b >&2\n# rokan-end1\n\nexit 0"]);
        let job = b"echo ran\n".as_slice();
        for (command, input, needed) in [(COMMAND, script.as_slice(), script.len() - 1), (FOLLOW, job, job.len())] {
            for cut in 0..needed {
                for shell in shells() {
                    let output = sh(shell, command, &input[..cut]);
                    assert_eq!(
                        (output.status.code(), output.stdout, output.stderr),
                        (Some(1), vec![], vec![]),
                        "{shell:?} {cut}"
                    );
                }
            }
        }
    }

    #[test]
    fn any_login_shell_passes_the_command_on() {
        for shell in [
            "/bin/sh",
            "/bin/bash",
            "/bin/zsh",
            "/bin/csh",
            "/bin/tcsh",
            "/usr/bin/fish",
            "/opt/homebrew/bin/fish",
        ] {
            if Path::new(shell).exists() {
                let input = sh_input(&[b"printf ran; exit 5"]);
                let output = fed(shell, &["-c", COMMAND], &input);
                assert_eq!((output.status.code(), output.stdout), (Some(5), b"ran".to_vec()), "{shell}");
                assert_eq!(fed(shell, &["-c", COMMAND], &input[..10]).status.code(), Some(1), "{shell}");
            }
        }
    }

    #[test]
    fn the_scripts_and_their_sections_round_trip() {
        assert!(script("/tmp/it's").contains(r#" cat '/tmp/it'\''s'/"$f" "#));

        let output = "Last login: Fri Dec  5 10:00:00 2026\ncpu 9 9 9 9\n
==> stat <==\ncpu 1 2 3 4\n
==> meminfo <==\nMemTotal: 1 kB\n
==> loadavg <==\n0.1 0.2 0.3 1/2 3
==> uptime <==\n5.00 1.00\n
==> net/dev <==
\n==> diskstats <==\n   8 0 sda 1 2 3 4 5 6 7\n
==> bogus <==\nzzz\n
==> stat <==\ncpu 9 9 9 9\n
==> end <==\n";
        let expected = Sections {
            raw: Raw {
                stat: Some("cpu 1 2 3 4\n"),
                meminfo: Some("MemTotal: 1 kB\n"),
                loadavg: Some("0.1 0.2 0.3 1/2 3"),
                uptime: Some("5.00 1.00\n"),
                net_dev: Some(""),
                diskstats: Some("   8 0 sda 1 2 3 4 5 6 7\n"),
            },
            gpu: None,
            mounts: None,
            df: None,
        };
        assert_eq!(sections(output), Some(expected));
        assert_eq!(sections(&format!("{output}cpu 5 5 5 5\n")), None);
        assert_eq!(sections(output.trim_end_matches("==> end <==\n")), None);

        let disks = "\n==> mounts <==\n/dev/sda1 / ext4 rw 0 0\n\n==> df <==\nFilesystem 1024-blocks Used Available Capacity Mounted on\n\n==> end <==\n\n\n";
        let none = Raw {
            stat: None,
            meminfo: None,
            loadavg: None,
            uptime: None,
            net_dev: None,
            diskstats: None,
        };
        assert_eq!(
            sections(disks),
            Some(Sections {
                raw: none,
                gpu: None,
                mounts: Some("/dev/sda1 / ext4 rw 0 0\n"),
                df: Some("Filesystem 1024-blocks Used Available Capacity Mounted on\n")
            })
        );
    }

    #[test]
    fn the_system_script_gives_the_release_name_and_the_kernel() {
        let found = |os: &str, short: &str, kernel: &str| System {
            distro_id: String::new(),
            os: os.into(),
            short: short.into(),
            kernel: kernel.into(),
        };
        let release = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nPRETTY_NAME=\"Second\"\nID=ubuntu\n";
        let output = format!("motd\n\n==> kernel <==\n6.8.0-48-generic\n\n==> os-release <==\n{release}\n==> end <==\n");
        assert_eq!(
            system(&output),
            System {
                distro_id: "ubuntu".into(),
                ..found("Ubuntu 24.04.1 LTS", "Ubuntu 24.04", "6.8.0-48-generic")
            }
        );
        let debian = "\n==> kernel <==\n6.1.0\n\n==> os-release <==\nPRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=12\n\n==> end <==\n";
        assert_eq!(system(debian), found("Debian GNU/Linux 12 (bookworm)", "Debian 12", "6.1.0"));
        let bare = "\n==> kernel <==\n 5.10.0 \n\n==> os-release <==\nNAME='Alpine Linux'\nPRETTY_NAME='Alpine Linux v3.20'\n\n==> end <==\n";
        assert_eq!(system(bare), found("Alpine Linux v3.20", "Alpine Linux v3.20", "5.10.0"));
        let unquoted = "\n==> kernel <==\n\n==> os-release <==\nPRETTY_NAME=Debian\"\nVERSION_ID=12\n\n==> end <==\n";
        assert_eq!(system(unquoted), found("Debian\"", "Debian\"", ""));
        assert_eq!(system("\n==> kernel <==\n6.1\n\n==> os-release <==\n"), System::default());
        assert_eq!(system(""), System::default());
    }

    #[test]
    fn join_is_what_sections_reads() {
        let net_dev = "Inter-|   Receive\n face |bytes\n  eth0: 1 0 0 0 0 0 0 0 2 0 0 0 0 0 0 0\n";
        let joined = join(&[
            ("stat", &b"cpu 1 2 3 4\n"[..]),
            ("meminfo", b"MemTotal: 1 kB"),
            ("loadavg", b"0.1 0.2 0.3 1/2 3\n\n"),
            ("uptime", b""),
            ("net/dev", net_dev.as_bytes()),
            ("diskstats", b"\n"),
        ]);
        let expected = format!(
            "\n==> stat <==\ncpu 1 2 3 4\n\
             \n==> meminfo <==\nMemTotal: 1 kB\
             \n==> loadavg <==\n0.1 0.2 0.3 1/2 3\n\n\
             \n==> uptime <==\n\
             \n==> net/dev <==\n{net_dev}\
             \n==> diskstats <==\n\n\
             \n==> end <==\n"
        );
        assert_eq!(joined, expected.as_bytes());
        assert_eq!(
            sections(std::str::from_utf8(&joined).unwrap()),
            Some(Sections {
                raw: Raw {
                    stat: Some("cpu 1 2 3 4\n"),
                    meminfo: Some("MemTotal: 1 kB"),
                    loadavg: Some("0.1 0.2 0.3 1/2 3\n\n"),
                    uptime: Some(""),
                    net_dev: Some(net_dev),
                    diskstats: Some("\n"),
                },
                gpu: None,
                mounts: None,
                df: None,
            })
        );
        assert_eq!(join(&[("stat", b"\xff\n")]), b"\n==> stat <==\n\xff\n\n==> end <==\n");
    }
}
