//! The desktop tools and background jobs on a real Windows computer, over MCP: scripts/win-tools-tests.sh. This runs
//! on the Mac, and the computer needs the agent of this version, the account signed in with its screen unlocked, and
//! nobody at the mouse for a minute, which is waited for. With ROKAN_REAL_WIN_INSTALL=1 the agent is installed first
//! and removed at the end.
//!
//! Only programs started here are touched. Each has the mark of this run in its command line, by which whatever is left
//! is ended. Notepad opens a file of this run, and not while another Notepad is open, since that could take the file in
//! a tab of its window. The clipboard is not used. The picture is only of that Notepad. What fails names codes and
//! never what is on the screen.
//!
//! The jobs run over a connection of their own: eight of them leave no channel to count their processes on.
//!
//! A session that waits for the mouse lists the windows itself first, since coordinates count only for whoever saw the
//! window.

use super::desktop::{Client, calls};
use super::*;
use rokan_core::ssh::{AgentRun, Line, SessionEvent, SshTerminal};
use rokan_term::palette::Palette;
use rokan_term::session::{TermSize, Terminal, outbound_channel};
use rokan_tools::{ServerHandle, serve_mcp};
use std::path::PathBuf;

const TYPED: &str = "你好，桌面 ✓";
const SIZE: TermSize = TermSize {
    cols: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};

struct Computer {
    tools: Arc<Tools>,
    server: ServerHandle,
    vault: Arc<Mutex<Vault>>,
    host: ConnectionDraft,
    manager: Arc<ConnectionManager>,
    secret: Zeroizing<String>,
    line: Line,
    mark: u32,
    local: TempDir,
    _engine: Arc<Engine>,
    _ssh: SshTerminal,
}

fn setting(name: &str) -> String {
    let name = format!("ROKAN_REAL_WIN_{name}");
    std::env::var(&name).unwrap_or_else(|_| panic!("{name} is not set; run scripts/win-tools-tests.sh"))
}

fn on_web(mut args: Value) -> Value {
    args["connection"] = "web".into();
    args
}

impl Computer {
    async fn connect() -> Self {
        let local = tempfile::tempdir().unwrap();
        let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(local.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
            panic!("vault not ready")
        };
        let private = Zeroizing::new(fs::read_to_string(setting("KEY")).expect("read the key"));
        let private = vault.import_private_key("real", &private, None).expect("import the key");
        let host = ConnectionDraft {
            host: setting("HOST"),
            user: setting("USER"),
            auth: vec![AuthRef::Key(private.id)],
            known_hosts: Some(vec![PathBuf::from(setting("KNOWN_HOSTS"))]),
            ..draft("web", setting("PORT").parse().expect("the port"))
        };
        let id = vault.create_connection(host.clone()).unwrap().id;
        let scope = Scope::Connections(vec![id]);
        let (_, secret) = vault.create_access_key("test", Tier::Full, DesktopTier::Control, scope, None).unwrap();
        let vault = Arc::new(Mutex::new(vault));
        let runtime = Handle::current();
        let engine = Engine::new(local.path().to_owned(), runtime.clone());
        let prompts = Arc::new(NoPrompts);
        let manager = ConnectionManager::new(vault.clone(), runtime.clone(), local.path().to_owned(), prompts, Settings::default());
        let state = Stage::Ready(vault.clone(), manager.clone());
        engine.transition::<_, EngineError>(|_| None, move |_| (state, Ok(()))).await.unwrap();

        let (tx, outbound) = outbound_channel(1024);
        let terminal = Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(|_| {}));
        let bound = Arc::new(Mutex::new(None));
        let told = bound.clone();
        let events = Box::new(move |event| {
            if let SessionEvent::Bound(line) = event {
                *told.lock().unwrap() = Some(line);
            }
        });
        let opening = manager.open_terminal(id, Uuid::from_u128(1), terminal, outbound, events);
        let ssh = timeout(Duration::from_secs(30), opening).await.expect("no connection").expect("no connection");
        let line = bound.lock().unwrap().expect("the terminal announced no line");
        assert!(manager.line_windows(line), "the computer does not run Windows");
        let tools = Tools::new(engine.clone(), runtime);
        Self {
            server: serve_mcp(tools.clone(), 0).await.unwrap(),
            tools,
            vault,
            host,
            manager,
            secret,
            line,
            mark: 1_000_000 + std::process::id(),
            local,
            _engine: engine,
            _ssh: ssh,
        }
    }

    async fn client(&self) -> Client<'_> {
        Client::new(&self.server, &self.secret).await
    }

    async fn shell(&self, script: &str) -> String {
        let args = on_web(json!({"command":script,"timeout_secs":30}));
        let reply = self.tools.call(&self.secret, Exec, args).await.expect("a command did not run");
        assert_eq!(reply["exit_code"], 0, "a command failed");
        reply["stdout"].as_str().unwrap().trim().to_owned()
    }

    async fn running(&self, count: usize) {
        let (script, count) = (processes(&format!("-n {} ", self.mark)) + ".Count", count.to_string());
        for _ in 0..20 {
            if self.shell(&script).await == count {
                return;
            }
            sleep(Duration::from_millis(500)).await;
        }
        panic!("not {count} processes of this run");
    }

    async fn install(&self) {
        let probe = self.manager.agent_probe(self.line).await.expect("ask about the agent");
        assert!(
            !probe.foreign && probe.run == AgentRun::Absent,
            "an agent is on this computer already, nothing was changed"
        );
        let agent = fs::read(setting("AGENT")).expect("read the agent");
        self.manager.agent_install(self.line, agent, None).await.expect("install the agent");
    }

    async fn ready(&self) {
        let client = self.client().await;
        let code = client.code("windows", on_web(json!({}))).await;
        assert_eq!(code, "ok", "the computer is not ready, sign in, unlock the screen and update the agent");
        let status = client.call("desktop", on_web(json!({"action":"status"}))).await;
        assert!(status["holder"].is_null(), "an AI is using this desktop");
        let open = self
            .windows(&client, |window| window["app"].as_str().unwrap().eq_ignore_ascii_case("notepad.exe"))
            .await;
        assert!(open.is_empty(), "close Notepad on that computer first");
    }

    async fn windows(&self, client: &Client<'_>, wanted: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut reply = client.call("windows", on_web(json!({}))).await;
        let mut windows = std::mem::take(reply["windows"].as_array_mut().expect("no list of windows"));
        windows.retain(wanted);
        windows
    }

    async fn notepad(&self) {
        let client = self.client().await;
        let name = format!("rokan-tools-test-{}.txt", self.mark);
        let file = self.shell(&format!("(New-Item -ItemType File -Path $env:TEMP -Name '{name}').FullName")).await;
        let open = json!({"action":"open","program":r"C:\Windows\System32\notepad.exe","arguments":format!("\"{file}\"")});
        assert_eq!(client.code("window", on_web(open)).await, "ok", "open Notepad");
        let mark = self.mark.to_string();
        let ours = |window: &Value| window["title"].as_str().unwrap().contains(&mark);
        let waited = client.call("wait", on_web(json!({"title":mark,"seconds":20}))).await;
        assert_eq!(waited["found"], true, "Notepad did not open");
        let window = self.windows(&client, ours).await.remove(0);
        let id = &window["id"];

        let field = element(&self.elements(&client, id).await, |role, _| matches!(role, "edit" | "document")).expect("no text field");
        let typing = client.call("type", on_web(json!({"element":field,"text":TYPED}))).await;
        assert_eq!(typing.get("code"), None, "type");
        let waited = client.call("wait", on_web(json!({"window":id,"text":TYPED,"seconds":5}))).await;
        assert_eq!(waited["found"], true, "the text did not arrive");
        assert!(self.elements(&client, id).await.contains(TYPED), "the elements do not hold the text");
        let gone = json!({"window":id,"text":"no such text","gone":true,"seconds":10});
        assert_eq!(
            client.call("wait", on_web(gone)).await["found"],
            true,
            "the search of the window did not finish"
        );

        self.screenshot(&client, id).await;
        self.in_turn(&client, id).await;

        assert_eq!(
            client.code("window", on_web(json!({"action":"close","window":id}))).await,
            "ok",
            "close Notepad"
        );
        for _ in 0..20 {
            if self.windows(&client, ours).await.is_empty() {
                return;
            }
            let question = client.call("elements", on_web(json!({"window":id}))).await;
            let refuses = |role: &str, line: &str| role == "button" && ["不保存", "n't save", "n’t save"].iter().any(|text| line.to_lowercase().contains(text));
            if let Some(button) = question["elements"].as_str().and_then(|lines| element(lines, refuses)) {
                client.call("click", on_web(json!({"element":button}))).await;
            }
            sleep(Duration::from_millis(300)).await;
        }
        panic!("Notepad did not close");
    }

    async fn elements(&self, client: &Client<'_>, window: &Value) -> String {
        let reply = client.call("elements", on_web(json!({"window":window}))).await;
        reply["elements"].as_str().expect("no elements").to_owned()
    }

    async fn screenshot(&self, client: &Client<'_>, window: &Value) {
        let result = client.result("screenshot", on_web(json!({"window":window}))).await;
        assert_eq!(result["isError"], false, "screenshot");
        let picture = STANDARD.decode(result["content"][0]["data"].as_str().unwrap()).unwrap();
        let told: Value = serde_json::from_str(result["content"][1]["text"].as_str().unwrap()).unwrap();
        let [from, to] = ["picture", "bitmap"].map(|name| self.local.path().join(name));
        fs::write(&from, picture).unwrap();
        let decoded = tokio::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "bmp"])
            .arg(from)
            .arg("--out")
            .arg(&to)
            .output()
            .await
            .unwrap();
        assert!(decoded.status.success(), "the picture cannot be decoded");
        let bitmap = fs::read(to).unwrap();
        let side = |at: usize| i32::from_le_bytes(bitmap[at..at + 4].try_into().unwrap()).unsigned_abs();
        assert_eq!(told["picture"], json!({"width":side(18),"height":side(22)}));
        let id = window.as_str().unwrap();
        let place = &self.windows(client, |window| window["id"] == id).await[0]["place"];
        assert_eq!(&told["area"], place, "the picture is not of the whole window");
        let scaled = |side: &str| place[side].as_f64().unwrap() * told["scale"].as_f64().unwrap() - told["picture"][side].as_f64().unwrap();
        assert!(scaled("width").abs() <= 1.0 && scaled("height").abs() <= 1.0, "the scale is wrong");
    }

    async fn in_turn(&self, client: &Client<'_>, window: &Value) {
        let other = self.client().await;
        let place = &self.windows(&other, |shown| shown["id"] == *window).await[0]["place"];
        let middle = |start: &str, side: &str| place[start].as_i64().unwrap() + place[side].as_i64().unwrap() / 2;
        let hover = on_web(json!({"window":window,"x":middle("x", "width"),"y":middle("y", "height")}));
        let mut first = other.code("hover", hover.clone()).await;
        for _ in 0..70 {
            if first != "person_active" {
                break;
            }
            sleep(Duration::from_secs(2)).await;
            first = other.code("hover", hover.clone()).await;
        }
        assert_eq!(first, "ok", "the first hover");
        assert_eq!(other.code("desktop", on_web(json!({"action":"release"}))).await, "ok", "release");
        assert_eq!(client.code("desktop", on_web(json!({"action":"reserve","minutes":2}))).await, "ok", "reserve");
        let hovering = other.code("hover", hover);
        tokio::pin!(hovering);
        assert!(timeout(Duration::from_secs(3), &mut hovering).await.is_err(), "the mouse was free");
        assert_eq!(client.code("desktop", on_web(json!({"action":"release"}))).await, "ok", "release");
        let moved = timeout(Duration::from_secs(10), hovering).await.expect("the turn did not come");
        assert_eq!(moved, "ok", "hover");
        other.code("desktop", on_web(json!({"action":"release"}))).await;
    }

    async fn switched_off(&self) {
        let client = self.client().await;
        self.manager.allow_desktop_use(self.line, false).await.unwrap();
        for (tool, args) in calls() {
            assert_eq!(client.code(tool, args).await, "desktop_off", "{tool}");
        }
        self.manager.allow_desktop_use(self.line, true).await.unwrap();
        assert_eq!(client.code("windows", on_web(json!({}))).await, "ok");
    }

    async fn job(&self, secret: &str, host: &str) -> Value {
        let command = format!("cmd /c ping -n {} 127.0.0.1", self.mark);
        let args = json!({"connection":host,"command":command,"background":true});
        let id = self.tools.call(secret, Exec, args).await.expect("no job started")["job"].clone();
        for _ in 0..40 {
            let reply = self.tools.call(secret, Job, json!({"job":id})).await.unwrap();
            assert_eq!(reply["state"], "running");
            if reply["output"].as_str().unwrap().contains("127.0.0.1") {
                return id;
            }
            sleep(Duration::from_millis(250)).await;
        }
        panic!("the ping of a job said nothing");
    }

    async fn jobs(&self) {
        let id = self.job(&self.secret, "web").await;
        self.running(2).await;
        let reply = self.tools.call(&self.secret, Job, json!({"job":id,"stop":true})).await.unwrap();
        assert_eq!((&reply["state"], reply.get("note")), (&json!("stopped"), None));
        self.running(0).await;

        let twin = ConnectionDraft {
            name: "twin".into(),
            ..self.host.clone()
        };
        let twin = self.vault.lock().unwrap().create_connection(twin).unwrap().id;
        let key = |name| {
            let scope = Scope::Connections(vec![twin]);
            let made = self.vault.lock().unwrap().create_access_key(name, Tier::Full, DesktopTier::None, scope, None);
            made.unwrap()
        };
        let (revoked, secret) = key("revoked");
        for _ in 0..8 {
            self.job(&secret, "twin").await;
        }
        self.running(16).await;
        self.vault.lock().unwrap().revoke_access_key(revoked.id).unwrap();
        self.tools.revoked(revoked.id);
        self.running(0).await;

        let (_, secret) = key("deleted");
        self.job(&secret, "twin").await;
        self.running(2).await;
        self.vault.lock().unwrap().delete_connection(twin).unwrap();
        self.running(0).await;
    }

    async fn clean(&self) {
        let processes = processes(&self.mark.to_string());
        let script = format!(
            "{processes} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}\nRemove-Item -Path \"$env:TEMP\\rokan-tools-test-{}.txt\" -Force -ErrorAction SilentlyContinue\nexit 0",
            self.mark
        );
        self.shell(&script).await;
    }
}

fn processes(text: &str) -> String {
    format!("@(Get-CimInstance Win32_Process | Where-Object {{ $_.CommandLine -like '*{text}*' }})")
}

fn element(lines: &str, wanted: impl Fn(&str, &str) -> bool) -> Option<String> {
    lines.lines().find_map(|line| {
        let (id, rest) = line.trim_start().split_once(' ')?;
        wanted(rest.split(' ').next()?, rest).then(|| id.to_owned())
    })
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a real computer: scripts/win-tools-tests.sh"]
async fn a_real_windows_desktop() {
    let on = Arc::new(Computer::connect().await);
    let install = std::env::var("ROKAN_REAL_WIN_INSTALL").is_ok_and(|value| value == "1");
    if install {
        on.install().await;
    }
    let testing = on.clone();
    let tested = tokio::spawn(async move {
        let before = testing.manager.desktop_settings(testing.line).await;
        let before = before.expect("no agent answers, run this with ROKAN_REAL_WIN_INSTALL=1");
        assert!(before.ai_stopped_at.is_none(), "somebody stopped AI on that computer, allow it there first");
        testing.manager.allow_desktop_use(testing.line, true).await.unwrap();
        let parts = testing.clone();
        let done = tokio::spawn(async move {
            parts.ready().await;
            println!("ready");
            parts.notepad().await;
            println!("window, elements, type, screenshot and reservation: ok");
            parts.switched_off().await;
            println!("switched off: ok");
            parts.jobs().await;
            println!("jobs: ok");
        })
        .await;
        testing.manager.allow_desktop_use(testing.line, before.ai).await.expect("put the setting back");
        done.unwrap();
    })
    .await;
    let cleaning = on.clone();
    let cleaned = tokio::spawn(async move { cleaning.clean().await }).await;
    if install {
        on.manager.agent_uninstall(on.line, None).await.expect("uninstall the agent");
    }
    tested.unwrap();
    cleaned.unwrap();
}
