//! A plugin on the disposable host named by scripts/e2e.sh, reached as root through rokan-agent connect.
//! Mirror downloads can outlast the 60 s follow deadline. Send the same heartbeat as core's SSH client even
//! when the package manager has no output. Dropping the sender ends the writer when the view ends.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rokan_collect::Head;
use rokan_collect::manage::{ManageError, ManageReply};
use rokan_collect::plugins::*;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const WAIT: Duration = Duration::from_secs(60);

pub struct Host {
    container: String,
    id: &'static str,
    source: PluginSource,
}

pub struct Connection {
    child: Child,
    replies: BufReader<std::process::ChildStdout>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Connection {
    /// The next frame, or the word of an error.
    pub fn frame(&mut self) -> Result<Vec<u8>, String> {
        let mut head = String::new();
        self.replies.read_line(&mut head).unwrap();
        match Head::parse(head.trim_end().as_bytes()) {
            Some(Head::Ok(len)) => {
                let mut body = vec![0; len];
                self.replies.read_exact(&mut body).unwrap();
                Ok(body)
            }
            Some(Head::Error(word)) => Err(word),
            None => panic!("{head:?}"),
        }
    }
}

pub fn decode<T: DeserializeOwned>(body: &[u8]) -> Result<T, ManageError> {
    match serde_json::from_slice(body).unwrap() {
        ManageReply::Data { data, .. } => Ok(data),
        ManageReply::Error(e) => Err(e),
    }
}

impl Host {
    pub fn new(id: &'static str, source: PluginSource) -> Self {
        Self {
            container: std::env::var("ROKAN_E2E_CONTAINER").unwrap(),
            id,
            source,
        }
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("docker");
        command.args(["exec", "-i", &self.container]).args(args);
        command
    }

    /// The trimmed stdout of a shell script that must succeed.
    pub fn sh(&self, script: &str) -> String {
        let out = self.command(&["sh", "-ec", script]).output().unwrap();
        assert!(
            out.status.success(),
            "{script}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    pub fn holds(&self, condition: &str) -> bool {
        self.command(&["sh", "-c", condition])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    pub fn until(&self, condition: &str) {
        let deadline = Instant::now() + WAIT;
        while !self.holds(condition) {
            assert!(Instant::now() < deadline, "{condition} never held");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn write(&self, path: &str, bytes: &[u8]) {
        let mut child = self.command(&["sh", "-ec", &format!("cat > {path}")]).stdin(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(bytes).unwrap();
        assert!(child.wait().unwrap().success());
    }

    pub fn send(&self, name: &str, body: &str) -> Connection {
        let mut child = self
            .command(&["/opt/rokan-agent/bin/rokan-agent", "connect"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.as_mut().unwrap();
        write!(stdin, "{name} {}\n{body}", body.len()).unwrap();
        stdin.flush().unwrap();
        let replies = BufReader::new(child.stdout.take().unwrap());
        Connection { child, replies }
    }

    pub fn ask<T: DeserializeOwned>(&self, name: &str, body: Value) -> Result<T, ManageError> {
        let body = if body.is_null() { String::new() } else { body.to_string() };
        decode(&self.send(name, &body).frame().unwrap())
    }

    fn begin(&self, name: &str, body: Value) -> Result<u64, ManageError> {
        self.ask(name, body).map(|started: PluginStarted| started.run)
    }

    pub fn install(&self, bytes: &[u8]) -> Result<u64, ManageError> {
        self.install_version(bytes, None)
    }

    pub fn install_version(&self, bytes: &[u8], source_version: Option<&str>) -> Result<u64, ManageError> {
        let list: Vec<InstalledPlugin> = self.ask("manage.plugin_list", Value::Null)?;
        let expected = list.into_iter().find(|p| p.id == self.id).and_then(|p| p.current.or(p.target));
        self.write("/root/fixture.rokanplugin", bytes);
        self.begin(
            "manage.plugin_install",
            json!({
                "path": "/root/fixture.rokanplugin", "expected_sha256": expected.map(|r| r.sha256),
                "sha256": hex::encode(Sha256::digest(bytes)), "source": self.source, "scripts_ok": true,
                "source_version": source_version
            }),
        )
    }

    pub fn uninstall(&self, [stop_services, remove_packages, remove_data]: [bool; 3]) -> Result<u64, ManageError> {
        self.begin(
            "manage.plugin_uninstall",
            json!({ "id": self.id, "stop_services": stop_services, "remove_packages": remove_packages, "remove_data": remove_data, "force": false }),
        )
    }

    pub fn retry(&self) -> Result<u64, ManageError> {
        self.begin("manage.plugin_retry", json!({ "id": self.id }))
    }

    pub fn query(&self, query: &str) -> Result<PluginRows, ManageError> {
        self.ask("manage.plugin_query", json!({ "id": self.id, "query": query }))
    }

    pub fn action(&self, action: &str, args: Value) -> Result<PluginActionReply, ManageError> {
        self.ask("manage.plugin_action", json!({ "id": self.id, "action": action, "args": args }))
    }

    /// The steps the task goes through and how it ends.
    pub fn done(&self) -> (Vec<PluginStep>, Option<PluginState>, Option<PluginFailure>) {
        let mut view = self.send("manage.plugin_view", "");
        let mut stdin = view.child.stdin.take().unwrap();
        std::thread::scope(|scope| {
            let (_stop, stopped) = std::sync::mpsc::channel::<()>();
            scope.spawn(move || {
                while stopped.recv_timeout(Duration::from_secs(30)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                    if stdin.write_all(b"manage.heartbeat 0\n").is_err() {
                        break;
                    }
                }
            });
            let mut steps = Vec::new();
            loop {
                match decode(&view.frame().unwrap()).unwrap() {
                    PluginChunk::Step { step } => steps.push(step),
                    PluginChunk::Done { state, failure, .. } => return (steps, state, failure),
                    PluginChunk::Idle => panic!("no task"),
                    _ => {}
                }
            }
        })
    }

    pub fn succeeds(&self, state: Option<PluginState>) -> Vec<PluginStep> {
        let (steps, ended, failure) = self.done();
        assert_eq!((ended, failure), (state, None), "{}", self.plugin().output.unwrap_or_default());
        steps
    }

    pub fn plugin(&self) -> InstalledPlugin {
        let mut list: Vec<InstalledPlugin> = self.ask("manage.plugin_list", Value::Null).unwrap();
        assert_eq!(list.len(), 1);
        list.remove(0)
    }
}
