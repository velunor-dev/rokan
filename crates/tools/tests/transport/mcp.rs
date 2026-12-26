//! Use one loopback HTTP connection per request. A legacy protocol version exercises
//! real sessions, including the standalone server event stream.

use super::*;
use rokan_tools::{ServerHandle, serve_mcp};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

const ANSWER: Duration = Duration::from_secs(90);
const INIT: &str =
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#;
const INITIALIZED: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
pub const LIST: &str = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;

pub struct Response {
    pub status: u16,
    session: Option<String>,
    body: BufReader<TcpStream>,
}

impl Response {
    pub async fn result(mut self) -> Value {
        assert_eq!(self.status, 200);
        let mut body = String::new();
        timeout(ANSWER, self.body.read_to_string(&mut body)).await.unwrap().unwrap();
        let data = body
            .lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .find(|l| l.trim_start().starts_with('{'))
            .expect("JSON response event");
        serde_json::from_str::<Value>(data).unwrap()["result"].take()
    }
}

pub async fn send(server: &ServerHandle, method: &str, key: &str, session: &str, extra: &str, body: &str) -> Response {
    let address = server.addr().unwrap();
    let mut stream = BufReader::new(TcpStream::connect(address).await.unwrap());
    let mut headers = Zeroizing::new(String::new());
    if !key.is_empty() {
        headers.push_str(&format!("Authorization: Bearer {key}\r\n"));
    }
    if !session.is_empty() {
        headers.push_str(&format!("Mcp-Session-Id: {session}\r\nMCP-Protocol-Version: 2025-06-18\r\n"));
    }
    let request = Zeroizing::new(format!(
        "{method} /mcp HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}{extra}\r\n{body}",
        body.len(),
        headers.as_str()
    ));
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut line = String::new();
    timeout(ANSWER, stream.read_line(&mut line)).await.unwrap().unwrap();
    let status = line.split_whitespace().nth(1).unwrap().parse().unwrap();
    let mut session = None;
    loop {
        line.clear();
        if stream.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("mcp-session-id")
        {
            session = Some(value.trim().to_owned());
        }
    }
    Response { status, session, body: stream }
}

pub async fn init(server: &ServerHandle, key: &str) -> String {
    let response = send(server, "POST", key, "", "", INIT).await;
    assert_eq!(response.status, 200);
    let session = response.session.unwrap();
    assert_eq!(send(server, "POST", key, &session, "", INITIALIZED).await.status, 202);
    session
}

fn read_key(e: &Env) -> Zeroizing<String> {
    e.v()
        .create_access_key("read", Tier::ReadOnly, DesktopTier::None, e.key.scope.clone(), None)
        .unwrap()
        .1
}

#[tokio::test]
async fn mcp_requires_bearer_on_every_request() {
    let e = env().await;
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    assert_eq!(send(&server, "POST", "", "", "", INIT).await.status, 401);
    let id = init(&server, &e.secret).await;
    for method in ["POST", "GET", "DELETE"] {
        for key in ["", "bad"] {
            assert_eq!(send(&server, method, key, &id, "", LIST).await.status, 401);
        }
    }
    assert_eq!(send(&server, "POST", &e.secret, &id, "Authorization: Bearer bad\r\n", LIST).await.status, 401);
    e.v().revoke_access_key(e.key.id).unwrap();
    assert_eq!(send(&server, "POST", &e.secret, &id, "", LIST).await.status, 401);
}

#[tokio::test]
async fn mcp_rejects_foreign_origin() {
    let e = env().await;
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let port = server.addr().unwrap().port();
    for origin in [
        "https://example.com",
        "null",
        "http://localhost:0",
        "http://127.0.0.1",
        "http://localhost:0/path",
    ] {
        assert_eq!(send(&server, "POST", &e.secret, "", &format!("Origin: {origin}\r\n"), INIT).await.status, 403);
    }
    for host in ["127.0.0.1", "localhost"] {
        let origin = format!("Origin: http://{host}:{port}\r\n");
        assert_eq!(send(&server, "POST", &e.secret, "", &origin, INIT).await.status, 200);
        assert_eq!(
            send(&server, "POST", &e.secret, "", &format!("{origin}Origin: null\r\n"), INIT).await.status,
            403
        );
    }
}

#[tokio::test]
async fn mcp_lists_tools_per_key() {
    let e = env().await;
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let read = read_key(&e);
    let full = init(&server, &e.secret).await;
    let limited = init(&server, &read).await;
    for (key, id, count) in [(&e.secret, &full, 12), (&read, &limited, 9)] {
        let result = send(&server, "POST", key, id, "", LIST).await.result().await;
        let tools = result["tools"].as_array().unwrap();
        assert_eq!(tools.len(), count);
        assert_eq!(tools.iter().any(|t| t["name"] == "exec"), count == 12);
        assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));
    }
    e.v()
        .update_access_key(e.key.id, "changed", Tier::ReadOnly, DesktopTier::None, e.key.scope.clone(), None)
        .unwrap();
    let result = send(&server, "POST", &e.secret, &full, "", LIST).await.result().await;
    assert_eq!(result["tools"].as_array().unwrap().len(), 9);
}

#[tokio::test]
async fn secret_env_rejected_over_mcp() {
    let e = env().await;
    e.grant(&[e.platform_secret("cloud", &[("TOKEN", "private-mcp-marker")])]);
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let session = init(&server, &e.secret).await;
    let list = send(&server, "POST", &e.secret, &session, "", LIST).await.result().await;
    let tools = list["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "secrets"));
    assert!(!tools.iter().any(|t| t["name"] == "secret_env"));
    let body = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"secret_env","arguments":{"names":["cloud"],"command":"test"}}});
    let result = send(&server, "POST", &e.secret, &session, "", &body.to_string()).await.result().await;
    assert!(!result.to_string().contains("private-mcp-marker"));
    assert_eq!(result["isError"], true);
    assert_eq!(result["structuredContent"]["code"], "denied");
    assert_eq!(e.rows()[0].result, CallResult::Denied);
}

#[tokio::test]
async fn large_files_are_not_offered_over_mcp() {
    let e = env().await;
    fs::write(e.remote.path().join("data"), "private-mcp-marker").unwrap();
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let session = init(&server, &e.secret).await;
    let list = send(&server, "POST", &e.secret, &session, "", LIST).await.result().await;
    for name in ["upload", "download"] {
        assert!(!list["tools"].as_array().unwrap().iter().any(|t| t["name"] == name));
        let body = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":name,"arguments":{"connection":"web","path":"data"}}});
        let result = send(&server, "POST", &e.secret, &session, "", &body.to_string()).await.result().await;
        assert_eq!(result["structuredContent"]["code"], "denied");
        assert_eq!(e.rows()[0].result, CallResult::Denied);
    }
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test]
async fn mcp_session_bound_to_key() {
    let e = env().await;
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let read = read_key(&e);
    let full = init(&server, &e.secret).await;
    let limited = init(&server, &read).await;
    for (key, foreign) in [(&read, &full), (&e.secret, &limited)] {
        for method in ["POST", "GET", "DELETE"] {
            assert!(matches!(send(&server, method, key, foreign, "", LIST).await.status, 401 | 404));
        }
    }
    assert_eq!(send(&server, "POST", &e.secret, &full, "", LIST).await.status, 200);
    assert_eq!(send(&server, "POST", &read, &limited, "", LIST).await.status, 200);
}

#[tokio::test]
async fn mcp_binds_loopback_only() {
    let e = env().await;
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let addr = server.addr().unwrap();
    assert_eq!(addr.ip(), std::net::Ipv4Addr::LOCALHOST);
    assert_ne!(addr.port(), 0);
    drop(server);
    timeout(Duration::from_secs(2), async {
        while TcpStream::connect(addr).await.is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn mcp_structured_content_and_denial() {
    let e = env().await;
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let key = read_key(&e);
    let id = init(&server, &key).await;
    for (n, tool) in ["hosts", "exec"].into_iter().enumerate() {
        let body = json!({"jsonrpc":"2.0","id":3+n,"method":"tools/call","params":{"name":tool,"arguments":{}}});
        let result = send(&server, "POST", &key, &id, "", &body.to_string()).await.result().await;
        let structured = &result["structuredContent"];
        assert_eq!(
            serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap(),
            *structured
        );
        assert_eq!(result["isError"], tool == "exec");
        if tool == "hosts" {
            assert_eq!(structured["result"][0]["id"], json!(e.id));
        } else {
            assert_eq!(structured["code"], "denied");
        }
    }
}

#[tokio::test]
async fn mcp_revoke_closes_only_its_sessions_and_streams() {
    let e = env().await;
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let read = read_key(&e);
    let limited = init(&server, &read).await;
    let mut streams = Vec::new();
    for _ in 0..2 {
        let id = init(&server, &e.secret).await;
        let response = send(&server, "GET", &e.secret, &id, "", "").await;
        assert_eq!(response.status, 200);
        streams.push(response.body);
    }
    for stream in &mut streams {
        assert!(timeout(Duration::from_millis(50), stream.read_to_end(&mut Vec::new())).await.is_err());
    }
    e.v().revoke_access_key(e.key.id).unwrap();
    e.tools.revoked(e.key.id);
    for mut stream in streams {
        timeout(Duration::from_secs(2), stream.read_to_end(&mut Vec::new())).await.unwrap().unwrap();
    }
    assert_eq!(send(&server, "POST", &read, &limited, "", LIST).await.status, 200);
}

#[tokio::test]
async fn mcp_expiry_ends_open_stream() {
    let e = env().await;
    let now = unix_now();
    e.v()
        .update_access_key(e.key.id, "short", Tier::Full, DesktopTier::None, e.key.scope.clone(), Some(now + 2))
        .unwrap();
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let id = init(&server, &e.secret).await;
    let mut response = send(&server, "GET", &e.secret, &id, "", "").await;
    assert_eq!(response.status, 200);
    timeout(ANSWER, response.body.read_to_end(&mut Vec::new())).await.unwrap().unwrap();
    assert_eq!(send(&server, "POST", &e.secret, &id, "", LIST).await.status, 401);
}

#[tokio::test]
async fn mcp_stateless_requests_recheck_key() {
    let e = env().await;
    let server = serve_mcp(e.tools.clone(), 0).await.unwrap();
    let extra = "MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/list\r\n";
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
        "io.modelcontextprotocol/clientCapabilities": {}
    });
    let list = json!({"jsonrpc":"2.0","id":9,"method":"tools/list","params":{"_meta":meta}}).to_string();
    let result = send(&server, "POST", &e.secret, "", extra, &list).await.result().await;
    assert_eq!(result["tools"].as_array().unwrap().len(), 12);
    assert_eq!(result["ttlMs"], 0);
    assert_eq!(result["cacheScope"], "private");
    let call = json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"_meta":meta,"name":"hosts","arguments":{}}}).to_string();
    let call_headers = "MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\nMcp-Name: hosts\r\n";
    let result = send(&server, "POST", &e.secret, "", call_headers, &call).await.result().await;
    assert_eq!(result["structuredContent"][0]["id"], json!(e.id));
    assert_eq!(
        serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap(),
        result["structuredContent"]
    );
    let foreign = init(&server, &read_key(&e)).await;
    let extra = format!("{extra}Mcp-Session-Id: {foreign}\r\n");
    assert!(matches!(send(&server, "POST", &e.secret, "", &extra, &list).await.status, 401 | 404));
}
