//! SHA-256 checks for resumed transfers on the original transport.
//!
//! Keep the remote /bin/sh command single-quoted and free of embedded quotes and
//! history expansion for fish and csh. Send length or all, then path, as separate
//! stdin lines. Reject newline and NUL in paths. Trust only exit zero with a lowercase
//! digest line followed by ROKAN-SUM ok. Distinguish transport loss from unavailable
//! checksums. Recheck lock admission after opening and before handing over the path.
//! Signal stop explicitly: dropping the local hashing future cannot stop a blocking read.
//!
//! Windows gets a PowerShell script that says the same, after a line with its process number behind a mark. What a
//! profile printed before that line does not count. A run that has to end before that line came still waits for it, as
//! long as PowerShell may take to start (NAMED). Closing the channel ends nothing there, and a write to it does not
//! fail either. So the run has a task of its own, which ends the process over the control of the connection once nobody
//! waits any more. The script also watches the deadline, for when the connection is gone. SHA256Cng is the system's
//! own, faster than SHA256Managed and allowed under FIPS. Only paths on a drive are known to mean the same file as over
//! SFTP.

use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner, CloseReason, SessionChannel};
use sha2::{Digest as _, Sha256};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use tokio::time::timeout;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::control::Control;
use super::manager::{ConnectionManager, Entry};
use super::windows::{login_shell, powershell, ps_input, ps_quote};
use super::{FileError, SftpError, shown_path};

pub(super) const COMMAND: &str = r#"/bin/sh -c 'IFS= read -r n && IFS= read -r p || exit 64; [ -f "$p" ] && [ -r "$p" ] || { echo ROKAN-SUM unreadable; exit 0; }; if command -v sha256sum >/dev/null 2>&1; then h=sha256sum; elif command -v shasum >/dev/null 2>&1; then h="shasum -a 256"; else echo ROKAN-SUM none; exit 0; fi; if [ "$n" = all ]; then $h <"$p" || exit 65; else s=$(($(wc -c <"$p") + 0)) || exit 65; [ "$s" -ge "$n" ] || { echo ROKAN-SUM short; exit 0; }; head -c 1 <"$p" >/dev/null 2>&1 || { echo ROKAN-SUM none; exit 0; }; head -c "$n" <"$p" | $h || exit 65; fi; echo ROKAN-SUM ok'"#;

const SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
[Console]::Write("ROKAN-PID $PID`n")
$clock = [Diagnostics.Stopwatch]::StartNew()
$left = [long]@LENGTH@
try { $file = [IO.File]::Open(@FILE@, 'Open', 'Read', 'ReadWrite, Delete') } catch { [Console]::Write("ROKAN-SUM unreadable`n"); exit 0 }
if ($left -gt $file.Length) { [Console]::Write("ROKAN-SUM short`n"); exit 0 }
$hash = New-Object Security.Cryptography.SHA256Cng
$block = New-Object byte[] 1048576
while ($left -ne 0) {
    if ($clock.Elapsed.TotalSeconds -gt @SECONDS@) { exit 65 }
    $want = if ($left -lt 0) { $block.Length } else { [Math]::Min($left, $block.Length) }
    $read = $file.Read($block, 0, $want)
    if ($read -eq 0) { if ($left -gt 0) { exit 65 }; break }
    [void]$hash.TransformBlock($block, 0, $read, $null, 0)
    if ($left -gt 0) { $left -= $read }
}
[void]$hash.TransformFinalBlock($block, 0, 0)
[Console]::Write([BitConverter]::ToString($hash.Hash).Replace('-', '').ToLowerInvariant() + "`nROKAN-SUM ok`n")
"#;

pub(super) type Digest = [u8; 32];

const OUTPUT_LIMIT: usize = 4 * 1024;
const BLOCK: usize = 1024 * 1024;
const NAMED: Duration = Duration::from_secs(60);
const KILL: Duration = Duration::from_secs(10);

pub(super) fn parse(stdout: &str, exit: Option<u32>) -> Option<Digest> {
    let (first, second) = stdout.strip_suffix('\n')?.split_once('\n')?;
    let (hex, tail) = first.split_at_checked(64)?;
    if exit != Some(0) || second != "ROKAN-SUM ok" || !(tail.is_empty() || tail.starts_with(' ')) {
        return None;
    }
    let mut digest = [0; 32];
    for (byte, pair) in digest.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *byte = nibble(pair[0])? << 4 | nibble(pair[1])?;
    }
    Some(digest)
}

fn nibble(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

pub(super) async fn remote(
    manager: &ConnectionManager,
    entry: &Entry,
    id: Uuid,
    path: &str,
    len: Option<u64>,
    bytes: u64,
) -> Result<Option<Digest>, FileError> {
    if path.contains(['\n', '\0']) {
        return Ok(None);
    }
    let input = if entry.transport.windows() {
        let file = shown_path(path);
        if file == path {
            return Ok(None);
        }
        ps_input(&script(&file, len, deadline(bytes)))
    } else {
        let len = len.map_or_else(|| "all".to_owned(), |len| len.to_string());
        Zeroizing::new(format!("{len}\n{path}\n").into_bytes())
    };
    let mut lock = manager.lock_changes();
    loop {
        let _ = lock.wait_for(|locked| !*locked).await;
        manager.ensure_active()?;
        match timeout(deadline(bytes), attempt(manager, entry, id, &input)).await {
            Ok(Some(ran)) => return ran.map_err(|_| FileError::Remote(SftpError::Closed)),
            Ok(None) => {}
            Err(_) => return Ok(None),
        }
    }
}

fn script(file: &str, len: Option<u64>, limit: Duration) -> String {
    SCRIPT
        .replace("@LENGTH@", &len.map_or_else(|| "-1".to_owned(), |len| len.to_string()))
        .replace("@SECONDS@", &limit.as_secs().to_string())
        .replace("@FILE@", &ps_quote(file))
}

async fn attempt(manager: &ConnectionManager, entry: &Entry, id: Uuid, input: &[u8]) -> Option<Result<Option<Digest>, ChannelError>> {
    let (events, received) = unbounded_channel();
    let opening = async {
        let (command, control) = if entry.transport.windows() {
            let control = Control::of(entry).await?;
            (powershell(login_shell(entry).await?), Some(control))
        } else {
            (COMMAND.to_owned(), None)
        };
        let owner = ChannelOwner::Command(id);
        let channel = entry.transport.open_session(owner, None, Some(command), limited(events)).await?;
        Ok((channel, control))
    };
    let (channel, control) = match opening.await {
        Ok(opened) => opened,
        Err(ChannelError::TransportLost) => return Some(Err(ChannelError::TransportLost)),
        Err(_) => return Some(Ok(None)),
    };
    if manager.commit(|| ()).is_err() {
        channel.close().await;
        return None;
    }
    let (_waiting, left) = oneshot::channel();
    let running = manager.runtime.spawn(run(channel, control, input.to_vec(), received, left));
    Some(running.await.unwrap_or(Err(ChannelError::Closed)))
}

async fn run(
    channel: SessionChannel,
    control: Option<Arc<Control>>,
    input: Vec<u8>,
    mut received: UnboundedReceiver<Option<ChannelEvent>>,
    left: oneshot::Receiver<()>,
) -> Result<Option<Digest>, ChannelError> {
    let mut stdout = Vec::new();
    let work = async {
        if channel.write(&input).await == Err(ChannelError::TransportLost) {
            return Err(ChannelError::TransportLost);
        }
        channel.eof().await;
        collect(&mut received, &mut stdout).await
    };
    let ran = tokio::select! {
        ran = work => Some(ran?),
        _ = left => None,
    };
    let Some(ended) = ran else {
        if let Some(control) = control
            && let Ok(Some(process)) = timeout(NAMED, started(&mut received, &mut stdout)).await
        {
            let _ = timeout(KILL, control.run("", &format!("taskkill /PID {process} /T /F"))).await;
        }
        return Ok(None);
    };
    let stdout = String::from_utf8_lossy(&stdout);
    let said = if control.is_some() {
        named(&stdout).map(|(_, rest)| rest)
    } else {
        Some(&*stdout)
    };
    Ok(said.zip(ended).and_then(|(said, exit)| parse(said, exit)))
}

fn named(stdout: &str) -> Option<(u32, &str)> {
    let (process, rest) = stdout.split_once("ROKAN-PID ")?.1.split_once('\n')?;
    Some((process.parse().ok()?, rest))
}

async fn started(received: &mut UnboundedReceiver<Option<ChannelEvent>>, stdout: &mut Vec<u8>) -> Option<u32> {
    loop {
        if let Some((process, _)) = named(&String::from_utf8_lossy(stdout)) {
            return Some(process);
        }
        match received.recv().await.flatten()? {
            ChannelEvent::Data(bytes) => stdout.extend_from_slice(&bytes),
            ChannelEvent::Closed(_) => return None,
            _ => {}
        }
    }
}

#[cfg(not(test))]
fn deadline(bytes: u64) -> Duration {
    Duration::from_secs(30 + bytes / (16 * 1024 * 1024))
}

#[cfg(test)]
fn deadline(_: u64) -> Duration {
    Duration::from_secs(2)
}

fn limited(events: UnboundedSender<Option<ChannelEvent>>) -> Box<dyn FnMut(ChannelEvent) + Send> {
    let mut seen = 0;
    Box::new(move |event| {
        if let ChannelEvent::Data(bytes) = &event {
            seen += bytes.len();
        }
        let _ = events.send((seen <= OUTPUT_LIMIT).then_some(event));
    })
}

async fn collect(received: &mut UnboundedReceiver<Option<ChannelEvent>>, stdout: &mut Vec<u8>) -> Result<Option<Option<u32>>, ChannelError> {
    let mut exit = None;
    loop {
        match received.recv().await.flatten() {
            None => return Ok(None),
            Some(ChannelEvent::Data(bytes)) => stdout.extend_from_slice(&bytes),
            Some(ChannelEvent::ExitStatus(code)) => exit = Some(code),
            Some(ChannelEvent::Closed(CloseReason::Remote)) => return Ok(Some(exit)),
            Some(ChannelEvent::Closed(CloseReason::TransportLost)) => return Err(ChannelError::TransportLost),
            Some(ChannelEvent::Closed(_)) => return Ok(None),
            Some(_) => {}
        }
    }
}

pub(super) async fn local(path: PathBuf, len: Option<u64>, stop: Arc<AtomicBool>) -> io::Result<Digest> {
    tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::open(path)?;
        let (mut hasher, mut block, mut left) = (Sha256::new(), vec![0; BLOCK], len);
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let want = left.map_or(BLOCK, |left| left.min(BLOCK as u64) as usize);
            let read = file.read(&mut block[..want])?;
            if read == 0 {
                break;
            }
            hasher.update(&block[..read]);
            left = left.map(|left| left - read as u64);
        }
        match left {
            Some(1..) => Err(io::ErrorKind::UnexpectedEof.into()),
            _ => Ok(hasher.finalize().into()),
        }
    })
    .await?
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::Write;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use rokan_ssh_testkit::{ExecAnswers, Output, ServerConfig, SftpConfig};
    use tokio::sync::watch;

    use super::*;
    use crate::ssh::Mode;
    use crate::ssh::forward::tests::{pattern, until};
    use crate::ssh::manager_tests::pooled;
    use crate::ssh::sftp::tests::{served, served_with};
    use crate::ssh::windows::LoginShell;
    use crate::testing::{Fixture, WAIT, fast, windows};

    const HEX: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn sha(data: &[u8]) -> Digest {
        Sha256::digest(data).into()
    }

    fn sh(path: &str, input: &str) -> (String, Option<u32>) {
        let (home, tmp) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut child = Command::new("/usr/bin/env")
            .arg("-i")
            .arg(format!("HOME={}", home.path().display()))
            .arg(format!("PATH={path}"))
            .arg("TERM=xterm-256color")
            .arg(format!("TMPDIR={}", tmp.path().display()))
            .arg("LC_ALL=en_US.UTF-8")
            .args(["/bin/sh", "-c", COMMAND])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        (String::from_utf8(output.stdout).unwrap(), output.status.code().map(|code| code as u32))
    }

    fn hashed(path: &str, input: &str) -> Option<Digest> {
        let (stdout, exit) = sh(path, input);
        parse(&stdout, exit)
    }

    fn execs(env: &Fixture) -> usize {
        env.server.requests().iter().flatten().filter(|name| *name == "exec").count()
    }

    #[test]
    fn the_command_hashes_a_prefix_and_a_whole_file_under_posix_sh() {
        let dir = tempfile::tempdir().unwrap();
        let data = pattern(100_000);
        let file = dir.path().join("f");
        std::fs::write(&file, &data).unwrap();
        let file = file.display();
        assert_eq!(hashed("/usr/bin:/bin", &format!("5\n{file}\n")), Some(sha(&data[..5])));
        assert_eq!(hashed("/usr/bin:/bin", &format!("100000\n{file}\n")), Some(sha(&data)));
        assert_eq!(hashed("/usr/bin:/bin", &format!("all\n{file}\n")), Some(sha(&data)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn awkward_paths_are_hashed_and_a_newline_is_refused() {
        let (env, root, base) = served(SftpConfig::new).await;
        let name = " a b'c\"$(x);*\\é.txt ";
        let data = pattern(10_000);
        std::fs::write(root.path().join(name), &data).unwrap();
        let before = std::fs::read_dir(root.path()).unwrap().count();
        let entry = env.manager.sftp_attached(env.id, None, Mode::Interactive).await.unwrap().entry;
        let path = format!("{base}/{name}");
        let digest = remote(&env.manager, &entry, Uuid::nil(), &path, Some(5000), 5000).await.unwrap();
        assert_eq!(digest, Some(sha(&data[..5000])));
        let digest = remote(&env.manager, &entry, Uuid::nil(), &path, None, 10_000).await.unwrap();
        assert_eq!(digest, Some(sha(&data)));
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), before);
        let ran = execs(&env);
        let newline = format!("{base}/a\nb");
        assert_eq!(remote(&env.manager, &entry, Uuid::nil(), &newline, None, 0).await.unwrap(), None);
        assert_eq!(execs(&env), ran);
    }

    #[test]
    fn missing_tools_and_short_files_are_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, b"abc").unwrap();
        let file = file.display();
        let input = format!("2\n{file}\n");

        let (stdout, exit) = sh("/nonexistent", &input);
        assert_eq!((stdout.as_str(), exit), ("ROKAN-SUM none\n", Some(0)));
        assert_eq!(parse(&stdout, exit), None);

        let tools = tempfile::tempdir().unwrap();
        let (name, hasher) = [
            ("sha256sum", "/sbin/sha256sum"),
            ("sha256sum", "/usr/bin/sha256sum"),
            ("shasum", "/usr/bin/shasum"),
        ]
        .into_iter()
        .find(|(_, at)| Path::new(at).exists())
        .unwrap();
        std::os::unix::fs::symlink(hasher, tools.path().join(name)).unwrap();
        std::os::unix::fs::symlink("/usr/bin/wc", tools.path().join("wc")).unwrap();
        let only = tools.path().to_str().unwrap();
        let (stdout, exit) = sh(only, &input);
        assert_eq!((stdout.as_str(), exit), ("ROKAN-SUM none\n", Some(0)));
        assert_eq!(parse(&stdout, exit), None);
        assert_eq!(hashed(only, &format!("all\n{file}\n")), Some(sha(b"abc")));

        let (stdout, exit) = sh("/usr/bin:/bin", &format!("5\n{file}\n"));
        assert_eq!((stdout.as_str(), exit), ("ROKAN-SUM short\n", Some(0)));
        assert_eq!(parse(&stdout, exit), None);

        let missing = dir.path().join("missing");
        let (stdout, exit) = sh("/usr/bin:/bin", &format!("all\n{}\n", missing.display()));
        assert_eq!((stdout.as_str(), exit), ("ROKAN-SUM unreadable\n", Some(0)));
        assert_eq!(parse(&stdout, exit), None);
    }

    #[test]
    fn parse_accepts_only_the_exact_shape() {
        let digest = sha(b"abc");
        assert_eq!(parse(&format!("{HEX}  -\nROKAN-SUM ok\n"), Some(0)), Some(digest));
        assert_eq!(parse(&format!("{HEX}\nROKAN-SUM ok\n"), Some(0)), Some(digest));
        assert_eq!(parse(&format!("{HEX}  -\nROKAN-SUM ok\n"), Some(1)), None);
        assert_eq!(parse(&format!("{HEX}  -\nROKAN-SUM ok\n"), None), None);
        assert_eq!(parse(&format!("{HEX}  -\n"), Some(0)), None);
        assert_eq!(parse(&format!("{HEX}  -\nROKAN-SUM ok\nmore\n"), Some(0)), None);
        assert_eq!(parse(&format!("{}  -\nROKAN-SUM ok\n", &HEX[1..]), Some(0)), None);
        assert_eq!(parse(&format!("{}  -\nROKAN-SUM ok\n", HEX.to_uppercase()), Some(0)), None);
        assert_eq!(parse(&format!("{HEX}  -\nROKAN-SUM short\n"), Some(0)), None);
    }

    #[test]
    fn the_command_survives_other_login_shells() {
        let script = COMMAND.strip_prefix("/bin/sh -c '").and_then(|rest| rest.strip_suffix('\'')).unwrap();
        assert!(!script.contains(['\'', '!']), "{script}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_checksum_past_its_deadline_is_unavailable() {
        let (_gate, request_gate) = watch::channel(false);
        let config = ServerConfig {
            request_gate: Some(request_gate),
            ..ServerConfig::default()
        };
        let (env, _root, base) = served_with(config, false, fast(), SftpConfig::new).await;
        let entry = env.manager.sftp_attached(env.id, None, Mode::Interactive).await.unwrap().entry;
        let started = Instant::now();
        let digest = timeout(WAIT, remote(&env.manager, &entry, Uuid::nil(), &format!("{base}/a"), None, 5))
            .await
            .unwrap();
        assert!(matches!(digest, Ok(None)));
        assert!(started.elapsed() >= std::time::Duration::from_secs(2));
        assert_eq!(execs(&env), 1);
    }

    #[tokio::test]
    async fn local_reads_exactly_the_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let data = pattern(3 * 1024 * 1024 + 7);
        let file = dir.path().join("f");
        std::fs::write(&file, &data).unwrap();
        let go = || Arc::new(AtomicBool::new(false));
        assert_eq!(local(file.clone(), Some(5), go()).await.unwrap(), sha(&data[..5]));
        assert_eq!(local(file.clone(), None, go()).await.unwrap(), sha(&data));
        assert_eq!(local(file.clone(), Some(data.len() as u64), go()).await.unwrap(), sha(&data));
        let long = local(file.clone(), Some(data.len() as u64 + 1), go()).await;
        assert_eq!(long.unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
        assert!(local(file, None, Arc::new(AtomicBool::new(true))).await.is_err());
    }

    fn decoded(input: &[u8]) -> String {
        let line = input.strip_suffix(b"\n.\n").unwrap();
        String::from_utf8(STANDARD.decode(line).unwrap()).unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn windows_is_asked_through_powershell() {
        let answers = ExecAnswers::new();
        let config = windows(ServerConfig {
            exec_answers: Some(answers.clone()),
            ..ServerConfig::default()
        });
        let (env, _root, base) = served_with(config, false, fast(), SftpConfig::new).await;
        let _session = env.open().await;
        let entry = pooled(&env.manager);
        let ask = |path: String, len| {
            let (manager, entry) = (&env.manager, &entry);
            async move { remote(manager, entry, Uuid::from_u128(1), &path, len, 5).await.unwrap() }
        };

        for path in [format!("{base}/a"), "/C:/a\nb".to_owned()] {
            assert_eq!(ask(path, None).await, None);
        }
        assert!(answers.requests().is_empty());

        answers.push("");
        answers.push("Windows_NT$PSHOME\r\n");
        answers.push(format!("a profile\r\nROKAN-PID 4242\n{HEX}\nROKAN-SUM ok\n"));
        assert_eq!(ask("/C:/a b/it's [1].bin".to_owned(), Some(5)).await, Some(sha(b"abc")));
        let requests = answers.requests();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].0, b"cmd /q /d");
        assert_eq!(requests[2].0, powershell(LoginShell::Cmd).as_bytes());
        let script = decoded(&requests[2].1);
        assert!(script.contains(r"[IO.File]::Open('C:\a b\it''s [1].bin', "), "{script}");
        assert!(
            script.contains("$left = [long]5\n") && script.contains("-gt 2)") && !script.contains('@'),
            "{script}"
        );

        for said in ["ROKAN-PID 1\nROKAN-SUM short\n".to_owned(), format!("{HEX}\nROKAN-SUM ok\n")] {
            answers.push("");
            answers.push(said);
            assert_eq!(ask("/C:/a".to_owned(), None).await, None);
        }
        assert!(decoded(&answers.requests().last().unwrap().1).contains("$left = [long]-1\n"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hash_nobody_waits_for_is_ended_on_windows() {
        let config = windows(ServerConfig {
            hold_exec: true,
            ..ServerConfig::default()
        });
        let (env, _root, _base) = served_with(config, false, fast(), SftpConfig::new).await;
        let _session = env.open().await;
        let entry = pooled(&env.manager);
        let shells = env.server.inputs().len();
        let (control, asked, hash) = (shells, shells + 1, shells + 2);
        let inputs = |n: usize| env.server.inputs().get(n).cloned().unwrap_or_default();
        let told = async {
            until(|| env.server.inputs().len() > asked, "the login shell was not asked").await;
            for output in [Output::Stdout(b"Windows_NT$PSHOME\r\n".to_vec()), Output::Exit(0), Output::End] {
                env.server.output(asked, output).await;
            }
            until(|| !inputs(hash).is_empty(), "nothing was hashed").await;
        };
        tokio::select! {
            ran = remote(&env.manager, &entry, Uuid::from_u128(1), "/C:/a", None, 5) => panic!("{ran:?}"),
            () = told => {}
        }
        env.server.output(hash, Output::Stdout(b"ROKAN-PID 4242\n".to_vec())).await;
        let ended = || String::from_utf8_lossy(&inputs(control)).contains("taskkill /PID 4242 /T /F");
        until(ended, "the process was left running").await;
    }
}
