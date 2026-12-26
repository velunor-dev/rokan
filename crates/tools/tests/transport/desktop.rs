//! The desktop tools over MCP, the only way they are offered, against an agent that answers by script.
//! No key here is read-only and controls desktops, because the vault keeps none.

use super::mcp::{LIST, init, send};
use super::*;
use rokan_collect::{Head, PROTOCOL, encode_status};
use rokan_tools::{ServerHandle, serve_mcp};
use std::collections::BTreeSet;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

const MARK: &str = "private-marker";

#[derive(Clone)]
enum Answer {
    Reply(Value),
    Word(&'static str),
    Hang,
    Close,
}

#[derive(Debug, Clone, PartialEq)]
enum Event {
    Used(usize, Value),
    Closed(usize),
}

type Script = Arc<dyn Fn(&Value) -> Answer + Send + Sync>;

struct Agent {
    events: Arc<Mutex<Vec<Event>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(stream: UnixStream, line: usize, script: Script, events: Arc<Mutex<Vec<Event>>>) {
    let mut stream = BufReader::new(stream);
    let mut head = String::new();
    while stream.read_line(&mut head).await.is_ok_and(|read| read > 0) {
        let (name, length) = head.trim_end().split_once(' ').unwrap();
        let mut body = vec![0; length.parse().unwrap()];
        stream.read_exact(&mut body).await.unwrap();
        let answer = match name {
            "agent.status" => {
                let status = rokan_collect::Status {
                    protocol: PROTOCOL,
                    version: "0.1.0".into(),
                    now: 1_765_000_000,
                    epoch: 7,
                    step: 10,
                };
                Ok(encode_status(&status))
            }
            _ => {
                let request: Value = serde_json::from_slice(&body).unwrap();
                let answer = script(&request["action"]);
                events.lock().unwrap().push(Event::Used(line, request));
                match answer {
                    Answer::Reply(reply) => Ok(reply.to_string()),
                    Answer::Word(word) => Err(word),
                    Answer::Close => break,
                    Answer::Hang => {
                        let _ = stream.read_u8().await;
                        break;
                    }
                }
            }
        };
        let answer = match answer {
            Ok(body) => Head::Ok(body.len()).line() + &body,
            Err(word) => Head::Error(word.into()).line(),
        };
        if stream.get_mut().write_all(answer.as_bytes()).await.is_err() {
            break;
        }
        head.clear();
    }
    events.lock().unwrap().push(Event::Closed(line));
}

impl Agent {
    fn start(e: &Env, script: impl Fn(&Value) -> Answer + Send + Sync + 'static) -> Self {
        let listener = UnixListener::bind(e.remote.path().join("agent.sock")).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let (log, script): (_, Script) = (events.clone(), Arc::new(script));
        let task = tokio::spawn(async move {
            let mut line = 0;
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, line, script.clone(), log.clone()));
                line += 1;
            }
        });
        Self { events, task }
    }

    fn used(&self) -> Vec<Value> {
        let events = self.events.lock().unwrap();
        let used = events.iter().filter_map(|event| match event {
            Event::Used(_, request) => Some(request.clone()),
            Event::Closed(_) => None,
        });
        used.collect()
    }

    fn line_of(&self, action: &str) -> usize {
        let events = self.events.lock().unwrap();
        let line = events.iter().rev().find_map(|event| match event {
            Event::Used(line, request) if request["action"]["do"] == action => Some(*line),
            _ => None,
        });
        line.unwrap()
    }

    fn closed(&self, line: usize) -> bool {
        self.events.lock().unwrap().contains(&Event::Closed(line))
    }

    async fn until(&self, met: impl Fn(&Self) -> bool) {
        timeout(Duration::from_secs(6), async {
            while !met(self) {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
}

pub struct Client<'a> {
    server: &'a ServerHandle,
    key: &'a str,
    session: String,
}

impl<'a> Client<'a> {
    pub async fn new(server: &'a ServerHandle, key: &'a str) -> Self {
        let session = init(server, key).await;
        Self { server, key, session }
    }

    pub async fn result(&self, tool: &str, args: Value) -> Value {
        let body = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":tool,"arguments":args}});
        send(self.server, "POST", self.key, &self.session, "", &body.to_string()).await.result().await
    }

    pub async fn call(&self, tool: &str, args: Value) -> Value {
        self.result(tool, args).await["structuredContent"].take()
    }

    pub async fn code(&self, tool: &str, args: Value) -> String {
        self.call(tool, args).await["code"].as_str().unwrap_or("ok").to_owned()
    }

    async fn tools(&self) -> BTreeSet<String> {
        let list = send(self.server, "POST", self.key, &self.session, "", LIST).await.result().await;
        let names = list["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap().to_owned());
        names.collect()
    }
}

fn done(result: Value) -> Answer {
    Answer::Reply(json!({"state":"done","method":null,"app":null,"role":null,"result":result}))
}

fn refused(reason: &str) -> Value {
    json!({"state":"refused","reason":reason,"app":null,"seconds":null,"typed":null,"names":[]})
}

async fn desktop(tier: Tier, level: DesktopTier) -> Env {
    let e = windows().await;
    permit(&e, tier, level);
    e
}

fn permit(e: &Env, tier: Tier, level: DesktopTier) {
    e.v().update_access_key(e.key.id, "full", tier, level, e.key.scope.clone(), None).unwrap();
}

/// Arguments of every tool that are complete, with the mark wherever text can be.
pub fn calls() -> Vec<(&'static str, Value)> {
    let host = |mut args: Value| {
        args["connection"] = "web".into();
        args
    };
    vec![
        ("windows", host(json!({}))),
        ("screenshot", host(json!({"window":MARK,"elements":true}))),
        ("elements", host(json!({"window":MARK}))),
        ("wait", host(json!({"window":MARK,"text":MARK,"title":MARK,"seconds":1}))),
        ("click", host(json!({"elements":[MARK,"b"]}))),
        ("type", host(json!({"fields":[{"element":MARK,"text":MARK},{"element":"b","text":"中文"}]}))),
        ("key", host(json!({"window":MARK,"keys":MARK}))),
        ("scroll", host(json!({"element":MARK,"direction":"up"}))),
        ("drag", host(json!({"element":MARK,"window":MARK,"to_x":-3,"to_y":4}))),
        ("hover", host(json!({"window":MARK,"x":-1,"y":2}))),
        ("window", host(json!({"action":"open","program":MARK,"arguments":MARK}))),
        ("clipboard", host(json!({"action":"write","text":MARK}))),
        ("notify", host(json!({"title":MARK,"text":MARK}))),
        ("desktop", host(json!({"action":"reserve","purpose":MARK}))),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn desktop_tiers() {
    let e = windows().await;
    let agent = Agent::start(&e, |action| {
        done(if action["do"] == "find" {
            json!({"kind":"found","found":true,"complete":true})
        } else {
            json!({"kind":"nothing"})
        })
    });
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    let looks = ["windows", "screenshot", "elements", "wait"];
    for tier in [Tier::ReadOnly, Tier::Full] {
        for level in [DesktopTier::None, DesktopTier::View, DesktopTier::Control] {
            if (tier, level) == (Tier::ReadOnly, DesktopTier::Control) {
                continue;
            }
            permit(&e, tier, level);
            let listed = client.tools().await;
            for (tool, args) in calls() {
                let allowed = match level {
                    DesktopTier::None => false,
                    DesktopTier::View => looks.contains(&tool),
                    DesktopTier::Control => true,
                };
                let before = agent.used().len();
                let code = client.code(tool, args).await;
                assert_eq!(code, if allowed { "ok" } else { "desktop_denied" }, "{tool} {tier:?} {level:?}");
                assert_eq!(
                    (listed.contains(tool), agent.used().len() > before),
                    (allowed, allowed),
                    "{tool} {tier:?} {level:?}"
                );
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_desktop_call_names_its_host() {
    let e = desktop(Tier::Full, DesktopTier::View).await;
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    for (host, found) in [(json!("web"), Some(e.id)), (json!("other"), None), (json!(7), None)] {
        assert_eq!(client.code("hover", json!({"connection":host,"window":MARK})).await, "desktop_denied");
        let row = &e.rows()[0];
        assert_eq!((row.connection_id, row.result), (found, CallResult::Denied));
        assert_eq!((row.tool.as_str(), row.error.as_deref()), ("hover", Some("desktop_denied")));
    }
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test]
async fn desktop_tools_are_not_on_the_command_line() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    for (tool, args) in calls() {
        let tool: ToolName = serde_json::from_value(json!(tool)).unwrap();
        assert_eq!(e.call(tool, args).await.unwrap_err().code, Denied);
        let row = e.rows()[0].id;
        assert!(!e.v().call_args(row).unwrap().contains(MARK));
    }
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn linux_hosts_have_no_desktop() {
    let e = env().await;
    permit(&e, Tier::Full, DesktopTier::Control);
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    let reply = client.call("windows", json!({"connection":"web"})).await;
    assert_eq!(
        (reply["code"].as_str(), reply["message"].as_str()),
        (Some("unsupported"), Some("This host has no Windows desktop."))
    );
    assert!(e.server.commands().is_empty() && e.server.streamlocals().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_agent_needs_an_update() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    assert_eq!(client.code("windows", json!({"connection":"web"})).await, "needs_agent");
    let _agent = Agent::start(&e, |_| Answer::Word("unsupported"));
    assert_eq!(client.code("windows", json!({"connection":"web"})).await, "needs_agent");
}

#[tokio::test(flavor = "multi_thread")]
async fn faults_have_codes() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    let next = Arc::new(Mutex::new(Answer::Close));
    let _agent = Agent::start(&e, {
        let next = next.clone();
        move |_| next.lock().unwrap().clone()
    });
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    for (answer, looking, acting) in [
        (Answer::Close, "timeout", "remote_state_unknown"),
        (Answer::Word("timeout"), "timeout", "remote_state_unknown"),
        (Answer::Word("large"), "too_large", "too_large"),
        (Answer::Word("invalid"), "invalid_arguments", "invalid_arguments"),
        (Answer::Word("unavailable"), "unsupported", "unsupported"),
        (Answer::Word("busy"), "remote_error", "remote_error"),
    ] {
        *next.lock().unwrap() = answer;
        assert_eq!(client.code("windows", json!({"connection":"web"})).await, looking);
        assert_eq!(client.code("hover", json!({"connection":"web","element":"1.1"})).await, acting);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_says_what_was_done() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    let _agent = Agent::start(&e, |_| {
        let mut reply = refused("person_active");
        (reply["app"], reply["seconds"], reply["typed"]) = ("excel.exe".into(), 42.into(), 5.into());
        Answer::Reply(reply)
    });
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    let reply = client.call("type", json!({"connection":"web","element":"1.1","text":"0123456789"})).await;
    let message = "Someone is using that computer. Try again in 42 seconds, or use a method that leaves the mouse alone. 5 characters were already typed.";
    assert_eq!((reply["code"].as_str(), reply["message"].as_str()), (Some("person_active"), Some(message)));
    let row = &e.rows()[0];
    assert_eq!(row.result, CallResult::Cancelled);
    let args: Value = serde_json::from_str(&e.v().call_args(row.id).unwrap()).unwrap();
    assert_eq!(args, json!({"app":"excel.exe","chars":5}));
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_asks_again_and_leaving_cancels() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    let left = Mutex::new(2);
    let agent = Agent::start(&e, move |action| {
        if action["do"] == "hover" {
            return Answer::Hang;
        }
        let mut left = left.lock().unwrap();
        if *left == 0 {
            return done(json!({"kind":"nothing"}));
        }
        *left -= 1;
        Answer::Reply(json!({"state":"waiting","ahead":0,"holder":null}))
    });
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    assert_eq!(client.call("key", json!({"connection":"web","keys":"win+r"})).await, json!({"done":true}));
    assert_eq!(agent.used().len(), 3);
    let call = client.code("hover", json!({"connection":"web","element":"1.1"}));
    let lock = async {
        agent.until(|agent| agent.used().len() == 4).await;
        e.engine.ready().unwrap().manager.lock_vault();
    };
    assert_eq!(tokio::join!(call, lock).0, "remote_state_unknown");
    let line = agent.line_of("hover");
    agent.until(|agent| agent.closed(line)).await;
}

fn reserving(e: &Env) -> Agent {
    Agent::start(e, |_| done(json!({"kind":"nothing"})))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reservation_keeps_its_line() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    let agent = reserving(&e);
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    let reserve = json!({"connection":"web","action":"reserve"});
    client.call("desktop", reserve.clone()).await;
    let first = agent.line_of("reserve");
    client.call("windows", json!({"connection":"web"})).await;
    let other = agent.line_of("windows");
    agent.until(|agent| agent.closed(other)).await;
    assert!(!agent.closed(first));
    client.call("desktop", reserve).await;
    agent.until(|agent| agent.closed(first)).await;
    assert!(!agent.closed(agent.line_of("reserve")));
}

#[derive(Debug, Clone, Copy)]
enum End {
    Release,
    Revoke,
    Lock,
    Session,
    Expiry,
    Scope,
}

#[tokio::test(flavor = "multi_thread")]
async fn it_ends_with() {
    for end in [End::Release, End::Revoke, End::Lock, End::Session, End::Expiry, End::Scope] {
        let e = desktop(Tier::Full, DesktopTier::Control).await;
        if let End::Expiry = end {
            let now = unix_now();
            let (scope, level) = (e.key.scope.clone(), DesktopTier::Control);
            e.v().update_access_key(e.key.id, "short", Tier::Full, level, scope, Some(now + 3)).unwrap();
        }
        let agent = reserving(&e);
        let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
        let [client, other] = [Client::new(&server, &e.secret).await, Client::new(&server, &e.secret).await];
        client.call("desktop", json!({"connection":"web","action":"reserve"})).await;
        let line = agent.line_of("reserve");
        assert!(!agent.closed(line), "{end:?}");
        match end {
            End::Release => assert_eq!(client.code("desktop", json!({"connection":"web","action":"release"})).await, "ok"),
            End::Revoke => e.tools.revoked(e.key.id),
            End::Lock => e.engine.ready().unwrap().manager.lock_vault(),
            End::Session => {
                assert_eq!(send(&server, "DELETE", &e.secret, &other.session, "", "").await.status, 202);
                sleep(Duration::from_millis(100)).await;
                assert!(!agent.closed(line));
                assert_eq!(send(&server, "DELETE", &e.secret, &client.session, "", "").await.status, 202);
            }
            End::Expiry => {}
            End::Scope => e.v().delete_connection(e.id).unwrap(),
        }
        agent.until(|agent| agent.closed(line)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reservation_that_cannot_be_recorded_is_given_back() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    let agent = reserving(&e);
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    refusing(&e, "INSERT ON tool_calls");
    assert_eq!(client.code("desktop", json!({"connection":"web","action":"reserve"})).await, "internal");
    agent.until(|agent| agent.closed(agent.line_of("reserve"))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_sessions_of_a_key_are_two_owners() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    let agent = reserving(&e);
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let mut sessions = Vec::new();
    for _ in 0..2 {
        let client = Client::new(&server, &e.secret).await;
        client.call("windows", json!({"connection":"web"})).await;
        client.call("windows", json!({"connection":"web"})).await;
        sessions.push(client.session);
    }
    let owners: Vec<_> = agent.used().iter().map(|request| request["owner"].as_str().unwrap().to_owned()).collect();
    let expected = sessions.iter().flat_map(|session| vec![format!("{}:{session}", e.key.id); 2]);
    assert_eq!(owners, expected.collect::<Vec<_>>());
    assert!(agent.used().iter().all(|request| request["name"] == "full"));
}

fn window(app: &str) -> Value {
    json!({"id":"1a-2b","title":MARK,"app":app,"place":{"x":0,"y":0,"width":8,"height":6},"state":"normal","front":false,"admin":false})
}

fn elements() -> Value {
    let row = |id: &str, depth: u8, role: &str, name: &str, value: Value, states: Value, x: i32| json!({"id":id,"depth":depth,"role":role,"name":name,"value":value,"states":states,"place":{"x":x,"y":40,"width":80,"height":24}});
    json!({"complete":false,"rows":[
        row("a3f1.1", 0, "pane", "", Value::Null, json!([]), -120),
        row("a3f1.12", 1, "button", "Save \"it\"", Value::Null, json!(["disabled"]), 120),
        row("a3f1.13", 1, "edit", MARK, json!("a\nb"), json!([]), 0),
    ]})
}

fn picture() -> Value {
    json!({"kind":"picture","place":{"x":-1920,"y":0,"width":1920,"height":1080},"image_width":1280,"image_height":720,
        "mime":"image/png","data":STANDARD.encode([7; 100]),"elements":elements()})
}

#[tokio::test(flavor = "multi_thread")]
async fn audits_hold_no_content() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    let answers = Arc::new(Mutex::new(true));
    let _agent = Agent::start(&e, {
        let answers = answers.clone();
        move |action| {
            if !*answers.lock().unwrap() {
                let mut reply = refused("not_found");
                (reply["app"], reply["names"]) = ("excel.exe".into(), json!([MARK]));
                return Answer::Reply(reply);
            }
            let result = match action["do"].as_str().unwrap() {
                "windows" => json!({"kind":"windows","windows":[window("excel.exe")],"monitors":[]}),
                "screenshot" => picture(),
                "elements" => {
                    let mut result = elements();
                    result["kind"] = "elements".into();
                    result
                }
                "find" => json!({"kind":"found","found":true,"complete":true}),
                "open" => json!({"kind":"opened","windows":[window("excel.exe")]}),
                _ => json!({"kind":"nothing"}),
            };
            Answer::Reply(json!({"state":"done","method":"message","app":"excel.exe","role":"button","result":result}))
        }
    });
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    let kept = |tool: &str| match tool {
        "screenshot" => json!({"area":"window"}),
        "click" => json!({"targets":2}),
        "type" => json!({"targets":2,"chars":MARK.len() + 2}),
        "window" => json!({"action":"open"}),
        "clipboard" => json!({"action":"write","chars":MARK.len()}),
        "notify" => json!({"chars":2 * MARK.len()}),
        "desktop" => json!({"action":"reserve"}),
        _ => json!({}),
    };
    let last = || {
        let row = e.rows().remove(0);
        let raw = e.v().call_args(row.id).unwrap();
        assert!(!raw.contains(MARK) && !format!("{row:?}").contains(MARK), "{raw}");
        (row, serde_json::from_str::<Value>(&raw).unwrap())
    };
    for (tool, args) in calls() {
        for works in [true, false] {
            *answers.lock().unwrap() = works;
            let result = client.result(tool, args.clone()).await;
            assert_eq!(result["isError"], !works, "{tool}: {result}");
            let (row, args) = last();
            let mut expected = kept(tool);
            if tool != "wait" {
                expected["app"] = "excel.exe".into();
            }
            if works && tool != "wait" {
                (expected["method"], expected["role"]) = ("message".into(), "button".into());
            }
            if works && matches!(tool, "screenshot" | "elements") {
                expected["elements"] = 3.into();
            }
            assert_eq!(args, expected, "{tool} {works}");
            if works && tool == "screenshot" {
                assert_eq!(row.out_bytes, 100);
            }
        }
        let mut wrong = args.clone();
        wrong[MARK] = MARK.into();
        assert_eq!(client.code(tool, wrong).await, "invalid_arguments");
        assert_eq!(last().1, kept(tool), "{tool}");
    }
    permit(&e, Tier::Full, DesktopTier::None);
    for (tool, args) in calls() {
        assert_eq!(client.code(tool, args).await, "desktop_denied");
        assert_eq!(last().1, kept(tool), "{tool}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_screenshot_is_an_image_block() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    let _agent = Agent::start(&e, |_| done(picture()));
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    let lines = concat!(
        "a3f1.1 pane -120,40 80x24\n",
        "  a3f1.12 button \"Save \\\"it\\\"\" 120,40 80x24 disabled\n",
        "  a3f1.13 edit \"private-marker\" 0,40 80x24 = \"a\\nb\"\n"
    );
    let shot = json!({"area":{"x":-1920,"y":0,"width":1920,"height":1080},"scale":0.666667,"picture":{"width":1280,"height":720},
        "elements":lines,"complete":false});
    let copied = json!({"picture":{"width":1280,"height":720},"elements":lines,"complete":false});
    for (tool, args, rest) in [
        ("screenshot", json!({"connection":"web"}), shot),
        ("clipboard", json!({"connection":"web","action":"read"}), copied),
    ] {
        let result = client.result(tool, args).await;
        assert!(result.get("structuredContent").is_none() && result["isError"] == false, "{result}");
        let [image, text] = result["content"].as_array().unwrap().as_slice() else {
            panic!("{result}")
        };
        assert_eq!(image, &json!({"type":"image","data":STANDARD.encode([7; 100]),"mimeType":"image/png"}));
        assert_eq!(serde_json::from_str::<Value>(text["text"].as_str().unwrap()).unwrap(), rest);
        assert_eq!(e.rows()[0].out_bytes, 100);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn negative_coordinates_and_flags_validate() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    let agent = Agent::start(&e, |_| done(json!({"kind":"nothing"})));
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    let mut args = json!({"connection":"web","window":"1-1","x":-1920,"y":-1,"hold":["ctrl"],"count":2,"button":"right"});
    assert_eq!(client.code("click", args.clone()).await, "ok");
    let click = json!({"do":"click","targets":[{"kind":"point","window":"1-1","x":-1920,"y":-1}],"button":"right","count":2,"hold":["ctrl"],"method":"auto"});
    assert_eq!(agent.used()[0]["action"], click);
    let clear = json!({"connection":"web","fields":[{"element":"1.1","text":""}],"clear":true});
    assert_eq!(client.code("type", clear).await, "ok");
    let typed = json!({"do":"type","fields":[{"target":{"kind":"element","id":"1.1"},"text":""}],"clear":true,"enter":false,"method":"auto"});
    assert_eq!(agent.used()[1]["action"], typed);
    for (field, value) in [
        ("x", json!(1.5)),
        ("x", json!("1")),
        ("x", json!(3_000_000_000_i64)),
        ("hold", json!(["win"])),
        ("hold", json!("ctrl")),
        ("count", json!(4)),
        ("window", json!("")),
        ("window", json!("a\0")),
        ("method", json!("fast")),
    ] {
        let before = std::mem::replace(&mut args[field], value);
        assert_eq!(client.code("click", args.clone()).await, "invalid_arguments", "{field}");
        args[field] = before;
    }
    for (tool, args) in [
        ("type", json!({"element":"1.1","text":"a","clear":1})),
        ("type", json!({"fields":[{"element":"1.1"}]})),
        ("type", json!({"fields":[{"element":"1.1","text":"a","more":1}]})),
        ("notify", json!({"title":"é".repeat(64),"text":"a"})),
    ] {
        let mut args = args;
        args["connection"] = "web".into();
        assert_eq!(client.code(tool, args.clone()).await, "invalid_arguments", "{args}");
    }
    assert_eq!(client.code("notify", json!({"connection":"web","title":"é".repeat(63),"text":"a"})).await, "ok");
    assert_eq!(agent.used().len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_beside_an_element_is_ignored() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    let agent = Agent::start(&e, |_| done(json!({"kind":"nothing"})));
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    let element = |id: &str| json!({"kind":"element","id":id});
    for (n, (tool, args, used)) in [
        ("click", json!({"element":"1.1"}), json!({"targets":[element("1.1")]})),
        ("click", json!({"elements":["1.1","1.2"]}), json!({"targets":[element("1.1"),element("1.2")]})),
        ("scroll", json!({"element":"1.1","direction":"up"}), json!({"target":element("1.1")})),
        ("hover", json!({"element":"1.1"}), json!({"target":element("1.1")})),
        (
            "drag",
            json!({"element":"1.1","to_element":"1.2"}),
            json!({"from":element("1.1"),"to":element("1.2")}),
        ),
        (
            "drag",
            json!({"element":"1.1","to_x":3,"to_y":4}),
            json!({"from":element("1.1"),"to":{"kind":"point","window":"1-1","x":3,"y":4}}),
        ),
        (
            "type",
            json!({"element":"1.1","text":"a"}),
            json!({"fields":[{"target":element("1.1"),"text":"a"}]}),
        ),
        (
            "type",
            json!({"fields":[{"element":"1.1","text":"a"}]}),
            json!({"fields":[{"target":element("1.1"),"text":"a"}]}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut args = args;
        args["connection"] = "web".into();
        args["window"] = "1-1".into();
        assert_eq!(client.code(tool, args.clone()).await, "ok", "{tool} {args}");
        let action = &agent.used()[n]["action"];
        for (name, value) in used.as_object().unwrap() {
            assert_eq!(&action[name], value, "{tool} {args}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_combination_says_what_is_missing() {
    let e = desktop(Tier::Full, DesktopTier::Control).await;
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let client = Client::new(&server, &e.secret).await;
    let ids = vec!["1.1"; 26];
    for (tool, args, says) in [
        ("click", json!({}), "Give either element, or window with x and y."),
        ("click", json!({"x":1,"y":2}), "Give either element, or window with x and y."),
        (
            "click",
            json!({"element":"1.1","window":"1-1","x":1,"y":2}),
            "Give either element, or window with x and y.",
        ),
        ("hover", json!({"element":"1.1","x":1}), "Give either element, or window with x and y."),
        (
            "click",
            json!({"elements":["1.1"],"element":"1.2"}),
            "Give either elements, or a single element or point.",
        ),
        (
            "click",
            json!({"elements":["1.1"],"window":"1-1","x":1,"y":2}),
            "Give either elements, or a single element or point.",
        ),
        (
            "click",
            json!({"elements":ids,"count":2}),
            "At most 50 clicks in one call, all targets together.",
        ),
        ("type", json!({"text":"a"}), "Give text with either element or window, or fields."),
        (
            "type",
            json!({"text":"a","fields":[{"element":"1.1","text":"b"}]}),
            "Give either fields, or text with element or window.",
        ),
        (
            "type",
            json!({"element":"1.1","text":"a".repeat(100_001)}),
            "At most 100,000 characters in one call.",
        ),
        ("key", json!({"keys":"ctrl+s"}), "Give window, unless keys contain win."),
        ("drag", json!({"element":"1.1"}), "Give either to_element, or window with to_x and to_y."),
        ("screenshot", json!({"x":1,"y":1,"width":5}), "A region needs x, y, width and height."),
        (
            "screenshot",
            json!({"window":"1-1","monitor":1}),
            "Give only one of window, monitor and a region.",
        ),
        ("screenshot", json!({"elements":true}), "elements needs window."),
        ("wait", json!({"text":"a"}), "text needs window."),
        ("wait", json!({"gone":true}), "gone needs window or title."),
        ("window", json!({"action":"open"}), "open needs program."),
        ("window", json!({"action":"close"}), "close needs window."),
        ("window", json!({"action":"move","window":"1-1","x":1}), "move needs x and y."),
        (
            "window",
            json!({"action":"move","window":"1-1","x":1,"y":1,"width":5}),
            "Give width and height together.",
        ),
        ("clipboard", json!({"action":"write"}), "write needs either text or image_path."),
    ] {
        let mut args = args;
        args["connection"] = "web".into();
        let reply = client.call(tool, args).await;
        assert_eq!(
            (reply["code"].as_str(), reply["message"].as_str()),
            (Some("invalid_arguments"), Some(says)),
            "{tool}"
        );
        assert_eq!(e.rows()[0].connection_id, Some(e.id));
    }
    assert_eq!(e.server.accepted_connections(), 0);
}
