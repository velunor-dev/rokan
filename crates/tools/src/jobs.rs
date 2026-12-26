//! Commands that run in the background. A job lives in memory: a task reads its output into a ring, and the calls of its
//! key read that. It goes on while Rokan is locked, like a terminal, but nobody can read it then. When its key is
//! revoked, changed or expired, the job is stopped and forgotten.
//!
//! Closing the channel does not end a command that has no terminal. So the script starts with a line that prints the
//! process group behind a random mark, and stopping ends that group over the control of the connection, which was there
//! before the job (rokan_core::ssh::Control). Without room for that nothing is started. sshd gives each command a
//! session of its own, whose leader is this shell or the login shell that started it. Any other group is not named,
//! since it could be that of sshd. `$$` and `$PPID` are those of the shell also in the subshell that prints the line.
//! `kill` gets the group without `--`, which dash and BusyBox refuse. On Windows it is the process and what it started.
//! taskkill exits with 128 when there is no such process, which counts as ended. A stop that was not confirmed says so.
//! `ps` tells what is left of a group also when it belongs to somebody else, and leaves out the dead that nobody
//! collected. Where it is missing, as in small containers, only `kill -0` can tell, to which a dead leader that nobody
//! collected looks alive. A job that nothing can stop any more, because its control is gone, is lost. `HEAD` is more
//! than a login shell prints before the first line of the script.
//!
//! A value of a secret can arrive in pieces. `Mask` keeps back as many bytes as could begin one, and what a found value
//! covers beyond them. The values come longest first, so that the rest of one that begins with another is covered too.
//! Its values are gone when the command has ended.
//! shortcut: standard output and error meet in the order they arrive here, use one channel with 2>&1 if their exact
//! order is required.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rokan_core::ssh::{ChannelError, CloseReason, ConnectionManager, Control, ExecSpec, ManagerError, Mode::Unattended, Route, StreamEvent, StreamHandle};
use rokan_core::vault::open::{Vault, random_uuid};
use rokan_tools_proto::{ErrorCode, ToolError};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::service::Undo;
use crate::{auth, error, run};

const RUNNING: usize = 8;
const KEPT: usize = 20;
const KEEP: Duration = Duration::from_secs(60 * 60);
const RING: usize = 1024 * 1024;
const PART: usize = 64 * 1024;
const HEAD: usize = 64 * 1024;
const GRACE: Duration = Duration::from_secs(2);
const KILL: Duration = Duration::from_secs(10);
const MAY_RUN: &str = "the command may still be running";

#[derive(Default)]
pub struct Jobs(Mutex<HashMap<Uuid, Vec<Arc<Job>>>>);

pub struct Job {
    id: String,
    pub host: Uuid,
    output: Mutex<Ring>,
    stop: watch::Sender<bool>,
    end: watch::Sender<Option<End>>,
}

#[derive(Default)]
struct Ring {
    bytes: VecDeque<u8>,
    dropped: u64,
}

#[derive(Clone, Copy)]
struct End {
    state: &'static str,
    exit_code: Option<u32>,
    note: Option<&'static str>,
}

const LOST: End = End {
    state: "lost",
    exit_code: None,
    note: Some(MAY_RUN),
};

impl Ring {
    fn append(&mut self, text: &str) {
        self.bytes.extend(text.as_bytes());
        let over = self.bytes.len().saturating_sub(RING);
        self.bytes.drain(..over);
        self.dropped += over as u64;
    }

    fn read(&self, after: u64) -> (String, u64, u64) {
        let inside = |at: usize| self.bytes.get(at).is_some_and(|byte| byte & 0xc0 == 0x80);
        let mut from = (after.saturating_sub(self.dropped) as usize).min(self.bytes.len());
        while inside(from) {
            from += 1;
        }
        let mut to = (from + PART).min(self.bytes.len());
        while inside(to) {
            to -= 1;
        }
        let part: Vec<u8> = self.bytes.range(from..to).copied().collect();
        let missed = (self.dropped + from as u64).saturating_sub(after);
        (String::from_utf8_lossy(&part).into_owned(), self.dropped + to as u64, missed)
    }

    fn end(&self) -> u64 {
        self.dropped + self.bytes.len() as u64
    }
}

impl Job {
    fn ended(&self) -> Option<End> {
        *self.end.borrow()
    }

    fn state(&self) -> Value {
        let end = self.ended();
        json!({"job": self.id, "state": end.map_or("running", |end| end.state), "exit_code": end.and_then(|end| end.exit_code)})
    }

    /// Waits as long as was asked, or for a stop as long as that can take.
    pub async fn read(&self, args: &Value) -> Value {
        let limit = if args["stop"] == true {
            self.stop.send_replace(true);
            KILL + 3 * GRACE
        } else {
            Duration::from_secs(args["wait_secs"].as_u64().unwrap_or(0))
        };
        let _ = timeout(limit, self.end.subscribe().wait_for(Option::is_some)).await;
        let mut value = self.state();
        if let Some(note) = self.ended().and_then(|end| end.note) {
            value["note"] = note.into();
        }
        let output = self.output.lock().unwrap();
        let (text, next, missed) = output.read(args["after"].as_u64().unwrap_or(0));
        value["output"] = text.into();
        value["next"] = next.into();
        value["missed"] = missed.into();
        value["more"] = (next < output.end()).into();
        value
    }
}

impl Jobs {
    fn add(&self, key: Uuid, host: Uuid) -> Result<Arc<Job>, ToolError> {
        let mut all = self.0.lock().unwrap();
        let jobs = all.entry(key).or_default();
        if jobs.iter().filter(|job| job.ended().is_none()).count() >= RUNNING {
            return Err(ToolError {
                message: format!("{RUNNING} background jobs are running. Wait for one to end, or stop one."),
                ..error(ErrorCode::Busy)
            });
        }
        let id = loop {
            let id = name(random_uuid().map_err(|_| error(ErrorCode::Internal))?);
            if jobs.iter().all(|job| job.id != id) {
                break id;
            }
        };
        let job = Arc::new(Job {
            id,
            host,
            output: Mutex::default(),
            stop: watch::Sender::new(false),
            end: watch::Sender::new(None),
        });
        jobs.push(job.clone());
        Ok(job)
    }

    fn trim(&self, key: Uuid) {
        let mut all = self.0.lock().unwrap();
        let Some(jobs) = all.get_mut(&key) else { return };
        while jobs.len() > KEPT
            && let Some(oldest) = jobs.iter().position(|job| job.ended().is_some())
        {
            jobs.remove(oldest);
        }
    }

    pub fn of(&self, key: Uuid) -> Vec<Arc<Job>> {
        self.0.lock().unwrap().get(&key).cloned().unwrap_or_default()
    }

    fn remove(&self, key: Uuid, id: &str) {
        self.keep(|of, job| of != key || job.id != id);
    }

    pub fn revoked(&self, key: Uuid) {
        self.keep(|of, _| of != key);
    }

    fn keep(&self, stays: impl Fn(Uuid, &Job) -> bool) {
        self.0.lock().unwrap().retain(|key, jobs| {
            jobs.retain(|job| {
                let stays = stays(*key, job);
                if !stays {
                    job.stop.send_replace(true);
                }
                stays
            });
            !jobs.is_empty()
        });
    }
}

fn name(random: Uuid) -> String {
    let mut rest = random.as_u128();
    let mut digit = || {
        let digit = (rest % 36) as u32;
        rest /= 36;
        char::from_digit(digit, 36).unwrap()
    };
    (0..6).map(|_| digit()).collect()
}

/// The list of jobs, or what the key asked of one of them.
pub fn listed(jobs: &[Arc<Job>]) -> Value {
    let row = |job: &Arc<Job>| {
        let mut row = job.state();
        row["connection"] = json!(job.host);
        row
    };
    jobs.iter().map(row).collect()
}

pub fn pick(jobs: &[Arc<Job>], id: &str) -> Result<Arc<Job>, ToolError> {
    jobs.iter().find(|job| job.id == id).cloned().ok_or_else(|| ToolError {
        message: "There is no such job. Finished jobs are kept for an hour, and only while Rokan runs.".into(),
        ..error(ErrorCode::InvalidArguments)
    })
}

/// A command for the background.
pub struct Launch<'a> {
    pub manager: &'a Arc<ConnectionManager>,
    pub vault: &'a Arc<Mutex<Vault>>,
    pub jobs: &'a Arc<Jobs>,
    pub key: Uuid,
    /// When the key expires.
    pub expiry: Option<Instant>,
    pub host: Uuid,
    pub route: Route,
}

impl Launch<'_> {
    /// Until the `Undo` is kept, dropping it ends the job. It can be stopped before its command was sent.
    pub async fn start(self, command: &str, vars: &[(String, Zeroizing<String>)], started: &mut bool) -> Result<(Value, Undo), ToolError> {
        let Self {
            manager,
            vault,
            jobs,
            key,
            expiry,
            host,
            route,
        } = self;
        let mark = random_uuid().map_err(|_| error(ErrorCode::Internal))?.simple().to_string();
        let job = jobs.add(key, host)?;
        let undo = Undo::new({
            let (jobs, id) = (jobs.clone(), job.id.clone());
            move || jobs.remove(key, &id)
        });
        let (sh, windows) = marked(&mark);
        let spec = ExecSpec {
            connection: host,
            route,
            mode: Unattended,
            script: sh + &Zeroizing::new(run::script(command, vars)),
            stdin_tail: None,
            timeout: None,
            stdout_limit: 0,
            stderr_limit: 0,
            follow: false,
            stopped: manager.lock_changes(),
        };
        let windows = Zeroizing::new(windows + &run::windows_script(command, vars));
        let mut stop = job.stop.subscribe();
        let watched = vault.clone();
        let mut leaves = Box::pin(async move {
            tokio::select! {
                () = async { sleep_until(expiry.unwrap()).await }, if expiry.is_some() => {}
                () = auth::out_of_reach(watched, key, host) => {}
            }
        });
        let opened = tokio::select! {
            biased;
            _ = stop.wait_for(|stop| *stop) => None,
            () = &mut leaves => None,
            background = manager.background(spec, windows, started) => Some(background),
        };
        let (stream, control) = match opened {
            Some(Ok(background)) => background,
            failed => {
                job.end.send_replace(Some(End {
                    state: "stopped",
                    exit_code: None,
                    note: started.then_some(MAY_RUN),
                }));
                return Err(match failed {
                    Some(Err(ManagerError::Channel(ChannelError::Refused(_)))) => ToolError {
                        message: "The server allows no more sessions on this connection. Wait for a job to end, or stop one.".into(),
                        ..error(ErrorCode::Busy)
                    },
                    Some(Err(fault)) => error(run::exec_error(fault, *started)),
                    _ if *started => error(ErrorCode::RemoteStateUnknown),
                    _ => error(ErrorCode::Cancelled),
                });
            }
        };
        jobs.trim(key);
        let value = json!({"job": job.id, "state": "running"});
        let values = run::maskable(vars).into_iter().map(|value| Zeroizing::new(value.to_owned())).collect();
        tokio::spawn(follow(jobs.clone(), key, leaves, job, control, Reader::new(stream, mark, values)));
        Ok((value, undo))
    }
}

fn marked(mark: &str) -> (String, String) {
    let sh = format!(
        r#"(IFS= read -r s </proc/$$/stat && set -- ${{s##*) }} || set -- - - $(ps -o pgid= -p $$); case $3 in $$|$PPID) ;; *) set -- ;; esac; echo "{mark} $3") 2>/dev/null
"#
    );
    (sh, format!("[Console]::WriteLine(\"{mark} $PID\")\n"))
}

fn killer(group: u32) -> (String, String) {
    let sh = format!(
        r#"alive() {{ if all=$(ps -A -o pgid= -o stat=); then echo "$all" | grep -q '^ *{group}  *[^Z ]'; else kill -0 -{group}; fi; }}
kill -TERM -{group}
for i in 0 1 1; do sleep $i; alive || exit 0; done
kill -KILL -{group}
sleep 1
! alive"#
    );
    (sh, format!("taskkill /PID {group} /T /F"))
}

async fn kill(control: &Control, group: u32) -> bool {
    let (sh, windows) = killer(group);
    matches!(timeout(KILL, control.run(&sh, &windows)).await, Ok(Some(0 | 128)))
}

async fn follow(jobs: Arc<Jobs>, key: Uuid, leaves: impl Future<Output = ()>, job: Arc<Job>, control: Arc<Control>, mut reader: Reader) {
    let (group, mut named) = watch::channel(None);
    let mut stop = job.stop.subscribe();
    let end = {
        let reading = reader.read(&job.output, group);
        tokio::pin!(reading);
        let stopped = async {
            tokio::select! {
                _ = stop.wait_for(|stop| *stop) => {}
                () = leaves => jobs.remove(key, &job.id),
            }
        };
        tokio::select! {
            end = &mut reading => end,
            () = control.closed() => timeout(GRACE, &mut reading).await.unwrap_or(LOST),
            () = stopped => {
                let killing = async {
                    match timeout(GRACE, named.wait_for(Option::is_some)).await.map(|named| named.map(|group| *group)) {
                        Ok(Ok(Some(Some(group)))) => kill(&control, group).await,
                        _ => false,
                    }
                };
                stopping(&mut reading, killing).await
            }
        }
    };
    reader.finish(&job.output);
    job.end.send_replace(Some(end));
    let id = job.id.clone();
    drop((job, control, reader));
    sleep(KEEP).await;
    jobs.remove(key, &id);
}

async fn stopping(mut reading: impl Future<Output = End> + Unpin, killing: impl Future<Output = bool>) -> End {
    let mut end = None;
    tokio::pin!(killing);
    let killed = loop {
        tokio::select! {
            killed = &mut killing => break killed,
            read = &mut reading, if end.is_none() => end = Some(read),
        }
    };
    if killed && end.is_none() {
        end = timeout(GRACE, reading).await.ok();
    }
    End {
        state: "stopped",
        exit_code: end.and_then(|end| end.exit_code),
        note: (!killed || end.is_none_or(|end| end.note.is_some())).then_some(MAY_RUN),
    }
}

struct Reader {
    stream: StreamHandle,
    mark: String,
    head: Option<Vec<u8>>,
    stdout: Mask,
    stderr: Mask,
}

impl Reader {
    fn new(stream: StreamHandle, mark: String, values: Vec<Zeroizing<String>>) -> Self {
        let values: Arc<[_]> = values.into();
        Self {
            stream,
            mark,
            head: Some(Vec::new()),
            stdout: Mask::new(values.clone()),
            stderr: Mask::new(values),
        }
    }

    async fn read(&mut self, output: &Mutex<Ring>, group: watch::Sender<Option<Option<u32>>>) -> End {
        let mut exit_code = None;
        while let Some(event) = self.stream.events().recv().await {
            let text = match event {
                StreamEvent::Stdout(bytes) => match self.unmarked(&bytes, &group) {
                    Some(rest) => self.stdout.push(&rest, false),
                    None => continue,
                },
                StreamEvent::Stderr(bytes) => self.stderr.push(&bytes, false),
                StreamEvent::Exit(code) => {
                    exit_code = code;
                    continue;
                }
                StreamEvent::Closed(CloseReason::Remote) => {
                    return End {
                        state: "exited",
                        exit_code,
                        note: None,
                    };
                }
                StreamEvent::Closed(_) => return LOST,
            };
            output.lock().unwrap().append(&text);
        }
        LOST
    }

    fn unmarked(&mut self, bytes: &[u8], group: &watch::Sender<Option<Option<u32>>>) -> Option<Vec<u8>> {
        let Some(head) = &mut self.head else { return Some(bytes.to_vec()) };
        head.extend_from_slice(bytes);
        let mark = self.mark.as_bytes();
        if let Some(at) = head.windows(mark.len()).position(|part| part == mark) {
            let length = head[at..].iter().position(|byte| *byte == b'\n')?;
            let line: Vec<u8> = head.drain(at..=at + length).collect();
            let named = String::from_utf8_lossy(&line[mark.len()..]).trim().parse().ok().filter(|group| *group > 1);
            group.send_replace(Some(named));
            return self.head.take();
        }
        if head.len() > HEAD { self.head.take() } else { None }
    }

    fn finish(&mut self, output: &Mutex<Ring>) {
        let rest = self.head.take().unwrap_or_default();
        let text = self.stdout.push(&rest, true) + &self.stderr.push(&[], true);
        output.lock().unwrap().append(&text);
    }
}

struct Mask {
    values: Arc<[Zeroizing<String>]>,
    held: Zeroizing<Vec<u8>>,
    covered: usize,
    cut: Vec<u8>,
}

impl Mask {
    fn new(values: Arc<[Zeroizing<String>]>) -> Self {
        Self {
            values,
            held: Zeroizing::default(),
            covered: 0,
            cut: Vec::new(),
        }
    }

    fn push(&mut self, bytes: &[u8], last: bool) -> String {
        self.held.extend_from_slice(bytes);
        let length = self.held.len();
        let longest = self.values.first().map_or(1, |value| value.len());
        let begins = |at: &usize| self.values.iter().any(|value| value.as_bytes().starts_with(&self.held[*at..]));
        let end = if last {
            None
        } else {
            ((length + 1).saturating_sub(longest)..length).find(begins)
        }
        .unwrap_or(length);
        for at in 0..end {
            let value = self.values.iter().find(|value| self.held[at..].starts_with(value.as_bytes()));
            match value {
                Some(value) => {
                    if at >= self.covered {
                        self.cut.extend_from_slice(b"***");
                    }
                    self.covered = self.covered.max(at + value.len());
                }
                None if at >= self.covered => self.cut.push(self.held[at]),
                None => {}
            }
        }
        self.covered = self.covered.saturating_sub(end);
        self.held.drain(..end);
        self.text(last)
    }

    fn text(&mut self, last: bool) -> String {
        let bytes = std::mem::take(&mut self.cut);
        let mut text = String::with_capacity(bytes.len());
        let mut rest = bytes.len();
        for chunk in bytes.utf8_chunks() {
            let invalid = chunk.invalid();
            rest -= chunk.valid().len() + invalid.len();
            text.push_str(chunk.valid());
            if rest == 0 && !last && std::str::from_utf8(invalid).is_err_and(|fault| fault.error_len().is_none()) {
                self.cut = invalid.to_vec();
            } else if !invalid.is_empty() {
                text.push(char::REPLACEMENT_CHARACTER);
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masked(values: &[&str], parts: &[&[u8]]) -> String {
        let mut values: Vec<_> = values.iter().map(|value| Zeroizing::new((*value).to_owned())).collect();
        values.sort_by_key(|value| std::cmp::Reverse(value.len()));
        let mut mask = Mask::new(values.into());
        let mut text: String = parts.iter().map(|part| mask.push(part, false)).collect();
        text.push_str(&mask.push(&[], true));
        text
    }

    #[test]
    fn secrets_are_masked_across_chunks() {
        for (values, text, expected) in [
            (&["密钥value", "value-longer"][..], "a 密钥value b value-longer c\u{e9}", "a *** b *** c\u{e9}"),
            (&["abcd", "abcdefgh"], "abcdefgh abcd abcdef", "*** *** ***ef"),
            (&["abcdef", "defghi"], "xabcdefghix", "x***x"),
            (&["same"], "samesame", "******"),
            (&[], "中文", "中文"),
        ] {
            let bytes = text.as_bytes();
            for at in 0..=bytes.len() {
                for to in at..=bytes.len() {
                    assert_eq!(masked(values, &[&bytes[..at], &bytes[at..to], &bytes[to..]]), expected, "{at} {to}");
                }
            }
        }
        let mut mask = Mask::new([Zeroizing::new("private-value".to_owned())].into());
        assert_eq!((mask.push(b"ready pri", false), mask.push(b"ce", false)), ("ready ".into(), "price".into()));
        assert_eq!(masked(&[], &[b"a\xff", b"\xe4\xb8", b"b", b"\xe4"]), "a\u{fffd}\u{fffd}b\u{fffd}");
    }

    #[cfg(unix)]
    #[test]
    fn only_a_group_of_this_session_is_named() {
        use std::os::unix::process::CommandExt;
        use std::process::Command;
        let (script, _) = marked("mark");
        let shown = |command: &str| {
            let mut shell = Command::new("/bin/sh");
            let shell = shell
                .args(["-c", command])
                .env("SCRIPT", &script)
                .process_group(0)
                .stdout(std::process::Stdio::piped());
            let child = shell.spawn().unwrap();
            let id = child.id();
            (String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap(), id)
        };
        let (own, id) = shown("eval \"$SCRIPT\"");
        assert_eq!(own, format!("mark {id}\n"));
        let (login, id) = shown("/bin/sh -c 'eval \"$SCRIPT\"'; :");
        assert_eq!(login, format!("mark {id}\n"));
        let (other, _) = shown("/bin/sh -c '/bin/sh -c \"eval \\\"\\$SCRIPT\\\"\"; :'; :");
        assert_eq!(other, "mark \n");
    }

    #[cfg(unix)]
    #[test]
    fn a_stop_tells_whether_the_group_ended() {
        use std::os::unix::process::CommandExt;
        use std::process::Command;
        for (given, collected, ended) in [
            ("", false, true),
            ("ps() { return 127; }", true, true),
            ("ps() { echo '  GROUP9 S'; }", false, true),
            ("kill() { :; }", false, false),
        ] {
            let mut stubborn = Command::new("/bin/sh");
            let stubborn = stubborn.args(["-c", "trap '' TERM; echo; while :; do sleep 1; done"]).process_group(0);
            let mut child = stubborn.stdout(std::process::Stdio::piped()).spawn().unwrap();
            std::io::Read::read_exact(child.stdout.as_mut().unwrap(), &mut [0]).unwrap();
            let (sh, _) = killer(child.id());
            let given = given.replace("GROUP", &child.id().to_string());
            let mut stop = Command::new("/bin/sh").args(["-c", &format!("{given}\n{sh}")]).spawn().unwrap();
            if collected {
                child.wait().unwrap();
            }
            assert_eq!(stop.wait().unwrap().success(), ended, "{given}");
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }

    #[test]
    fn at_most_twenty_jobs_are_kept() {
        let jobs = Jobs::default();
        let (key, host) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let first = jobs.add(key, host).unwrap();
        for _ in 0..KEPT {
            let job = jobs.add(key, host).unwrap();
            job.end.send_replace(Some(End {
                state: "exited",
                exit_code: Some(0),
                note: None,
            }));
            jobs.trim(key);
        }
        let kept = jobs.of(key);
        assert_eq!((kept.len(), &kept[0].id), (KEPT, &first.id));
        let failed = jobs.add(key, host).unwrap();
        jobs.remove(key, &failed.id);
        assert_eq!(jobs.of(key).len(), KEPT);
        jobs.remove(key, &first.id);
        assert!(*first.stop.borrow() && jobs.of(key).len() == KEPT - 1);
        jobs.revoked(key);
        assert!(jobs.of(key).is_empty());
    }
}
