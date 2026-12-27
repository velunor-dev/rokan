use super::*;
use crate::app::{App, BootState};
use crate::backend::{
    Backend,
    mock::MockScenario,
    real::{RealBackend, RealConfig},
};
use crate::testing::{Recorder, draft, make, system};
use rokan_core::connections::{AuthRef, SecretChange};
use rokan_core::keystore::MemoryKeyStore;
use std::{fs, net::TcpListener, path::Path, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    runtime::Handle,
    time::timeout,
};

async fn isolated() -> (tempfile::TempDir, Arc<App>) {
    let home = tempfile::tempdir().unwrap();
    let (app, _) = start(home.path(), Arc::new(MemoryKeyStore::new())).await;
    (home, app)
}

async fn start(home: &Path, store: Arc<MemoryKeyStore>) -> (Arc<App>, Arc<RealBackend>) {
    let backend = RealBackend::new(
        RealConfig {
            tools_endpoint: home.join("data").join("tools.sock"),
            data_dir: home.join("data"),
            home: home.into(),
            agents: None,
            keystore: Ok(store),
            restore_item: Ok(Arc::new(MemoryKeyStore::new())),
            local_user: None,
            shell: "/bin/sh".into(),
            shell_args: vec![],
        },
        Handle::current(),
    );
    let rec = Arc::new(Recorder::default());
    let app = App::with_backend(backend.clone(), rec.clone(), Handle::current());
    app.start(system("en-US"));
    rec.until(|_| app.state().boot != BootState::Starting).await;
    assert_eq!(app.state().boot, BootState::Ready);
    (app, backend)
}

#[tokio::test]
async fn servers_follow_settings_before_unlock() {
    let home = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryKeyStore::new());
    let (first, _) = start(home.path(), store.clone()).await;
    let initial = first.ai().servers();
    assert!(!initial.mcp_enabled && !initial.cli_enabled);
    assert_eq!(initial.mcp_port, 47181);
    first.set_password(None, "test password".into()).await.unwrap();
    let key = first
        .ai()
        .create_key(
            "test".into(),
            Tier::ReadOnly,
            DesktopTier::None,
            Scope::Connections { ids: vec![] },
            None,
            vec![],
        )
        .await
        .unwrap();
    first.ai().set_mcp(true, 0).await.unwrap();
    first.ai().set_cli(true).await.unwrap();
    first.shutdown();
    drop(first);
    let (app, _) = start(home.path(), store).await;
    assert!(app.state().lock.locked);
    let status = app.ai().servers();
    assert!(status.mcp_listening && status.socket_listening, "{:?}", status.last_error);
    TcpStream::connect(status.mcp_address.trim_start_matches("http://").trim_end_matches("/mcp"))
        .await
        .unwrap();
    let path = home.path().join("data/tools.sock");
    let mut client = tokio::net::UnixStream::connect(&path).await.unwrap();
    let msg = serde_json::json!({"key":key.secret,"tool":"hosts","args":{}});
    client.write_all(format!("{msg}\n").as_bytes()).await.unwrap();
    let mut reply = String::new();
    client.read_to_string(&mut reply).await.unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&reply).unwrap()["error"]["code"], "locked");
    app.ai().set_cli(false).await.unwrap();
    assert!(!path.exists());
    assert_eq!(app.ai().servers().mcp_address, status.mcp_address);
    app.ai().set_cli(true).await.unwrap();
    app.unlock("test password".into()).await;
    let ai = app.ai();
    let rows = ai
        .calls(CallFilter {
            key_id: Some(key.row.id),
            result: Some(CallResult::Denied),
            connection_id: None,
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].error.as_deref(), Some("locked"));
    assert_eq!(ai.call_args(rows[0].id.clone()).await.unwrap(), "{}");
    ai.clear_calls().await.unwrap();
    assert!(ai.calls(CallFilter::default()).await.unwrap().is_empty());
    app.shutdown();
    assert!(!path.exists() && !app.ai().servers().mcp_listening);
}

#[tokio::test]
async fn port_in_use_reported() {
    let (_home, app) = isolated().await;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let ai = app.ai();
    ai.set_mcp(true, port).await.unwrap();
    ai.set_cli(true).await.unwrap();
    let status = ai.servers();
    assert!(status.mcp_enabled && !status.mcp_listening && status.socket_listening);
    assert!(status.last_error.unwrap().contains(&port.to_string()));
    for enabled in [true, false] {
        ai.set_mcp(enabled, port).await.unwrap();
        let key = ai
            .create_key("ops".into(), Tier::Full, DesktopTier::None, Scope::Groups { ids: vec![] }, None, vec![])
            .await
            .unwrap();
        assert_eq!(key.env_line, format!("ROKAN_KEY={}", key.secret));
        assert!(key.mcp_config.is_none());
    }
    assert!(ai.servers().last_error.is_none());
    app.shutdown();
}

#[tokio::test]
async fn create_key_returns_configs_once() {
    let (_home, app) = isolated().await;
    let ai = app.ai();
    ai.set_mcp(true, 0).await.unwrap();
    let key = ai
        .create_key(
            "read".into(),
            Tier::ReadOnly,
            DesktopTier::None,
            Scope::Connections { ids: vec![] },
            None,
            vec![],
        )
        .await
        .unwrap();
    let url = ai.servers().mcp_address;
    let config = key.mcp_config.as_deref().unwrap();
    assert!(key.secret.starts_with("rk_") && key.env_line == format!("ROKAN_KEY={}", key.secret));
    assert!(config.contains(&format!(
        "claude mcp add --transport http rokan {url} --header \"Authorization: Bearer {}\"",
        key.secret
    )));
    assert!(config.contains(&format!(
        "[mcp_servers.rokan]\nurl = \"{url}\"\nhttp_headers = {{ Authorization = \"Bearer {}\" }}",
        key.secret
    )));
    let rows = ai.keys().await.unwrap();
    assert_eq!(rows, vec![key.row.clone()]);
    assert_eq!(rows[0].prefix, &key.secret[..11]);
    assert!(!format!("{rows:?}").contains(&key.secret));
    ai.update_key(
        key.row.id,
        "ops".into(),
        Tier::Full,
        DesktopTier::None,
        Scope::Groups { ids: vec![] },
        Some(123),
        vec![],
    )
    .await
    .unwrap();
    let row = ai.keys().await.unwrap().remove(0);
    assert_eq!((row.name.as_str(), row.tier, row.expires_at), ("ops", Tier::Full, Some(123)));
}

async fn request(addr: &str, key: &str, session: &str, body: &str, code: u16) -> (String, BufReader<TcpStream>) {
    let mut stream = BufReader::new(TcpStream::connect(addr).await.unwrap());
    let method = if body.is_empty() { "GET" } else { "POST" };
    let header = if session.is_empty() {
        String::new()
    } else {
        format!("Mcp-Session-Id: {session}\r\nMCP-Protocol-Version: 2025-06-18\r\n")
    };
    let msg = format!(
        "{method} /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {key}\r\n{header}Connection: close\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.get_mut().write_all(msg.as_bytes()).await.unwrap();
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    assert!(line.starts_with(&format!("HTTP/1.1 {code} ")), "{line}");
    let mut id = String::new();
    loop {
        line.clear();
        assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("mcp-session-id")
        {
            id = value.trim().to_owned();
        }
    }
    (id, stream)
}

#[tokio::test]
async fn revoke_cancels_and_hides_secret() {
    let (_home, app) = isolated().await;
    let ai = app.ai();
    ai.set_mcp(true, 0).await.unwrap();
    let key = ai
        .create_key("ops".into(), Tier::Full, DesktopTier::None, Scope::Groups { ids: vec![] }, None, vec![])
        .await
        .unwrap();
    let status = ai.servers();
    let addr = status.mcp_address.trim_start_matches("http://").trim_end_matches("/mcp");
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#;
    let (id, _) = request(addr, &key.secret, "", init, 200).await;
    request(addr, &key.secret, &id, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, 202).await;
    let (_, mut stream) = request(addr, &key.secret, &id, "", 200).await;
    assert!(timeout(Duration::from_millis(50), stream.read_to_end(&mut vec![])).await.is_err());
    let mut scope = Scope::Groups { ids: vec![] };
    let mut tier = Tier::Full;
    let mut desktop = DesktopTier::None;
    let mut expiry = None;
    ai.save_platform_secret(None, secrets::draft("cloud", "marker")).await.unwrap();
    let secret_id = ai.platform_secrets().await.unwrap().remove(0).id;
    let mut grants = vec![];
    for change in ["desktop", "tier", "scope", "shorten", "extend", "grant", "remove"] {
        ai.update_key(key.row.id.clone(), change.into(), tier, desktop, scope.clone(), expiry, grants.clone())
            .await
            .unwrap();
        assert!(timeout(Duration::from_millis(50), stream.read_to_end(&mut vec![])).await.is_err());
        match change {
            "desktop" => desktop = DesktopTier::View,
            "tier" => tier = Tier::ReadOnly,
            "scope" => scope = Scope::Connections { ids: vec![] },
            "shorten" => expiry = Some(jiff::Timestamp::now().as_second() + 120),
            "grant" => grants.push(secret_id.clone()),
            "remove" => grants.clear(),
            _ => expiry = None,
        }
        ai.update_key(key.row.id.clone(), change.into(), tier, desktop, scope.clone(), expiry, grants.clone())
            .await
            .unwrap();
        timeout(Duration::from_secs(2), stream.read_to_end(&mut vec![])).await.unwrap().unwrap();
        let (id, _) = request(addr, &key.secret, "", init, 200).await;
        request(addr, &key.secret, &id, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, 202).await;
        (_, stream) = request(addr, &key.secret, &id, "", 200).await;
    }
    ai.revoke_key(key.row.id).await.unwrap();
    timeout(Duration::from_secs(2), stream.read_to_end(&mut vec![])).await.unwrap().unwrap();
    request(addr, &key.secret, "", init, 401).await;
    let rows = ai.keys().await.unwrap();
    assert!(rows[0].revoked_at.is_some() && !format!("{rows:?}").contains(&key.secret));
    app.shutdown();
}

#[tokio::test]
async fn calls_filter_and_clear() {
    let (app, mock, _) = make(MockScenario::Showcase).await;
    let ai = app.ai();
    let keys = ai.keys().await.unwrap();
    assert_eq!(keys.len(), 4);
    assert_eq!(ai.pauses().await.unwrap().len(), 1);
    assert!(keys.iter().any(|k| k.tier == Tier::ReadOnly));
    assert!(keys.iter().any(|k| k.expires_at.is_some_and(|e| e < k.created_at + 86400)));
    assert!(
        ai.calls(CallFilter {
            key_id: Some("invalid".into()),
            ..CallFilter::default()
        })
        .await
        .is_err()
    );
    let mut rows = ai.calls(CallFilter::default()).await.unwrap();
    assert!((11..20).contains(&rows.len()));
    let denied = rows.iter().find(|r| r.result == CallResult::Denied).unwrap();
    let filter = CallFilter {
        key_id: denied.key_id.clone(),
        connection_id: denied.connection_id.clone(),
        result: Some(CallResult::Denied),
    };
    let selected = ai.calls(filter).await.unwrap();
    assert!(
        !selected.is_empty()
            && selected
                .iter()
                .all(|r| r.key_id == denied.key_id && r.connection_id == denied.connection_id && r.result == CallResult::Denied)
    );
    assert!(!ai.call_args(denied.id.clone()).await.unwrap().is_empty());
    ai.clear_calls().await.unwrap();
    assert!(ai.calls(CallFilter::default()).await.unwrap().is_empty());
    assert!(mock.calls().iter().any(|s| s == "clear_calls"));
    let (locked, _, _) = make(MockScenario::Locked).await;
    assert!(locked.ai().call_args(denied.id.clone()).await.is_err());
    assert!(locked.ai().call_display(rows.remove(0)).await.is_err());
}

#[tokio::test]
async fn pause_confirm_flow() {
    let home = tempfile::tempdir().unwrap();
    let (app, backend) = start(home.path(), Arc::new(MemoryKeyStore::new())).await;
    let mut profile = draft("web", "one.example", vec![AuthRef::Agent], vec![]);
    let c = backend
        .save_connection(None, profile.clone(), None, SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    let ai = app.ai();
    let key = ai
        .create_key(
            "ops".into(),
            Tier::Full,
            DesktopTier::None,
            Scope::Connections { ids: vec![c.id.to_string()] },
            None,
            vec![],
        )
        .await
        .unwrap();
    profile.host = "two.example".into();
    backend
        .save_connection(Some(c.id), profile, Some(c.edit_version), SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    let pauses = ai.pauses().await.unwrap();
    assert_eq!(pauses.len(), 1);
    assert_eq!(pauses[0].key_id, key.row.id);
    ai.confirm_pause(key.row.id, c.id.to_string()).await.unwrap();
    assert!(ai.pauses().await.unwrap().is_empty());
}

#[tokio::test]
async fn group_move_lists_covering_keys() {
    let home = tempfile::tempdir().unwrap();
    let (app, backend) = start(home.path(), Arc::new(MemoryKeyStore::new())).await;
    let parent = backend.create_group(None, "prod".into()).await.unwrap();
    let group = backend.create_group(Some(parent.id), "web".into()).await.unwrap();
    let ai = app.ai();
    let key = ai
        .create_key(
            "ops".into(),
            Tier::Full,
            DesktopTier::None,
            Scope::Groups {
                ids: vec![parent.id.to_string()],
            },
            None,
            vec![],
        )
        .await
        .unwrap();
    assert_eq!(backend.keys_covering_group(group.id).await.unwrap()[0].name, "ops");
    ai.revoke_key(key.row.id).await.unwrap();
    assert!(backend.keys_covering_group(group.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn install_skill_writes_generated_markdown() {
    let (home, app) = isolated().await;
    let ai = app.ai();
    let file = home.path().join(".agents/skills/rokan/SKILL.md");
    assert_eq!(ai.install_skill(None, false).await.unwrap(), file.to_str().unwrap());
    let contents = fs::read_to_string(&file).unwrap();
    assert_eq!(contents, rokan_tools_proto::skill_markdown(env!("ROKAN_VERSION")));
    fs::write(&file, "mine").unwrap();
    assert!(matches!(ai.install_skill(None, false).await, Err(AppError::Exists { .. })));
    assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
    ai.install_skill(None, true).await.unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), contents);
    ai.install_skill(Some(home.path().display().to_string()), false).await.unwrap();
    assert!(home.path().join("SKILL.md").exists());
}

#[test]
fn user_path_add_and_remove() {
    let dir = r"C:\Bin";
    for (current, added, removed) in [
        ("", Some(dir), None),
        (r"c:\BIN\", None, Some("")),
        (r"%HOME%;;D:\X", Some(r"%HOME%;;D:\X;C:\Bin"), None),
        (r"%HOME%;;C:\Bin", None, Some("%HOME%;")),
        (r"C:\Bin;D:\X;c:\bin", None, Some(r"D:\X")),
        ("A;", Some(r"A;;C:\Bin"), None),
    ] {
        assert_eq!(path_with(current, dir).as_deref(), added);
        assert_eq!(path_without(current, dir).as_deref(), removed);
    }
}

#[test]
fn a_packaged_cli_is_found_beside_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("rokan-desktop");
    assert_eq!(cli_beside(&exe), None);
    let cli = dir.path().join("rokan");
    fs::write(&cli, "").unwrap();
    assert_eq!(cli_beside(&exe), Some(cli));
}

#[cfg(unix)]
#[test]
fn the_link_to_the_packaged_cli_is_shown_only_when_it_leads_there() {
    let dir = tempfile::tempdir().unwrap();
    let [cli, other, link, missing] = ["app", "other", "link", "missing"].map(|name| dir.path().join(name));
    fs::write(&cli, "").unwrap();
    fs::write(&other, "").unwrap();
    for (target, expected) in [(&cli, &link), (&other, &cli)] {
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(target, &link).unwrap();
        assert_eq!(&linked_cli(cli.clone(), [missing.clone(), link.clone()]), expected);
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
#[test]
fn unsupported_cli_leaves_directory_absent() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("bin");
    let exe = home.path().join("app/bin/rokan");
    assert_eq!(install_cli_at(&exe, &dir).unwrap_err().kind(), std::io::ErrorKind::Unsupported);
    assert!(!dir.exists());
}

#[cfg(target_os = "macos")]
#[test]
fn install_cli_needs_admin_command() {
    let home = tempfile::tempdir().unwrap();
    let exe = home.path().join("User's Rokan.app/Contents/MacOS/Rokan");
    let helper = exe.parent().unwrap().parent().unwrap().join("Helpers/rokan");
    let dest = home.path().join("rokan");
    assert_eq!(install_cli_at(&exe, home.path()).unwrap(), InstallResult::Installed);
    assert_eq!(fs::read_link(&dest).unwrap(), helper);
    assert_eq!(install_cli_at(&exe, home.path()).unwrap(), InstallResult::Installed);
    fs::remove_file(&dest).unwrap();
    fs::write(&dest, "other").unwrap();
    assert_eq!(install_cli_at(&exe, home.path()).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(&dest).unwrap(), "other");
    fs::remove_file(&dest).unwrap();
    fs::create_dir(&dest).unwrap();
    assert_eq!(install_cli_at(&exe, home.path()).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    fs::remove_dir(&dest).unwrap();
    std::os::unix::fs::symlink(home.path(), &dest).unwrap();
    let InstallResult::NeedsAdmin { command } = install_cli_at(&exe, home.path()).unwrap() else {
        panic!()
    };
    assert!(command.starts_with("sudo ln -sfh '") && command.contains("User'\\''s Rokan.app/Contents/Helpers/rokan'"));
    assert!(command.ends_with(&format!("'{}'", dest.display())));
    assert_eq!(fs::read_link(dest).unwrap(), home.path());
}

#[test]
fn a_read_only_key_views_at_most() {
    use DesktopTier::{Control, None, View};
    for desktop in [None, View, Control] {
        assert_eq!(desktop_tier_for(Tier::Full, desktop), desktop);
        assert_eq!(desktop_tier_for(Tier::ReadOnly, desktop), if desktop == Control { View } else { desktop });
    }
}

#[tokio::test]
async fn editing_a_name_keeps_the_desktop() {
    let (_home, app) = isolated().await;
    let ai = app.ai();
    let scope = Scope::Groups { ids: vec![] };
    let key = ai
        .create_key("one".into(), Tier::Full, DesktopTier::Control, scope.clone(), None, vec![])
        .await
        .unwrap()
        .row;
    assert_eq!(key.desktop, DesktopTier::Control);
    for (name, tier, desktop) in [("two", Tier::Full, DesktopTier::Control), ("three", Tier::ReadOnly, DesktopTier::View)] {
        let row = ai.keys().await.unwrap().remove(0);
        ai.edit_key(Some(row.clone()));
        let draft = KeyDraftInput {
            name: name.into(),
            tier,
            desktop: row.desktop,
            scope: scope.clone(),
            expires_at: None,
            secret_ids: vec![],
        };
        ai.save_key(ai.state().presentation, Some(row.id), draft).unwrap().wait().await.unwrap();
        let row = ai.keys().await.unwrap().remove(0);
        assert_eq!((row.name.as_str(), row.tier, row.desktop), (name, tier, desktop));
    }
    app.shutdown();
}

#[test]
fn key_validity_names_the_day_and_the_year_when_it_is_another() {
    let tz = jiff::tz::TimeZone::UTC;
    let now = 1_798_000_000;
    let key = |expires_at, paused, revoked_at| AccessKeyRow {
        id: String::new(),
        name: String::new(),
        prefix: String::new(),
        tier: Tier::Full,
        desktop: DesktopTier::None,
        scope: Scope::Connections { ids: vec![] },
        secret_ids: vec![],
        expires_at,
        created_at: now,
        revoked_at,
        paused,
        last_used_at: None,
        max_concurrent: 1,
    };
    let past = Some(now - 1);
    for (row, active, expired, text) in [
        (key(None, false, None), true, false, "永不过期"),
        (key(Some(now + 86400), false, None), true, false, "12-24 到期"),
        (key(Some(now + 20 * 86400), false, None), true, false, "2027-01-12 到期"),
        (key(past, false, None), false, true, "已过期"),
        (key(past, true, None), false, false, "已暂停"),
        (key(past, true, Some(now)), false, false, "已撤销"),
    ] {
        let text = text.to_owned();
        assert_eq!(row.validity(now, Some(&tz), "zh-Hans"), KeyValidity { active, expired, text });
    }
}

#[test]
fn filter_lists_order_equal_names_by_id() {
    let ids = ["c", "b", "d", "a", "b"].map(str::to_owned);
    let list = parties(ids.iter(), |id| if id == "a" { "z".into() } else { "same".into() });
    assert_eq!(list.iter().map(|party| party.id.as_str()).collect::<Vec<_>>(), ["b", "c", "d", "a"]);
}

#[test]
fn call_labels_and_parameters() {
    let mut row = CallRow {
        id: Uuid::nil().to_string(),
        at: 0,
        key_id: None,
        connection_id: None,
        tool: String::new(),
        result: CallResult::Completed,
        error: None,
        exit_code: None,
        duration_ms: 400,
        out_bytes: 1843,
    };
    for (tool, name, argument) in [
        ("hosts", "列出主机", "—"),
        ("stats", "查看监控数据", "—"),
        ("ls", "列出目录", "/etc"),
        ("cat", "读取文件", "/etc"),
        ("services", "列出服务", "—"),
        ("service_logs", "查看服务日志", "ssh.service -n 2"),
        ("containers", "列出容器", "—"),
        ("container_logs", "查看容器日志", "web --tail 2"),
        ("exec", "执行命令", "uptime"),
        ("put", "写入文件", "/etc"),
        ("upload", "写入文件", "/etc"),
        ("download", "读取文件", "/etc"),
    ] {
        row.tool = tool.into();
        let args =
            r#"{"command":"uptime","connection":"host","path":"/etc","encoding":"text","unit":"ssh.service","container":"web","lines":2,"host_count":8}"#;
        let display = call_display(&row, args, "zh-Hans");
        assert_eq!(display.tool, name);
        assert_eq!(display.arguments, argument);
        assert_eq!(
            display.summary,
            match tool {
                "hosts" => "主机 8",
                "exec" => "退出码未知",
                _ => "1.8 KB",
            }
        );
        assert_eq!(display.duration, "0.4 s");
    }
    row.tool = "hosts".into();
    row.duration_ms = 50;
    let display = call_display(&row, "{}", "en");
    assert_eq!(display.summary, "1.8 KB");
    assert_eq!(display.duration, "<0.1 s");
    row.tool = "exec".into();
    assert_eq!(call_display(&row, "", "en").arguments, "—");
    assert_eq!(call_display(&row, r#"{"command":"one\ntwo"}"#, "en").arguments, "one two");
    row.out_bytes = 0;
    for code in [0, 23] {
        row.exit_code = Some(code);
        let display = call_display(&row, "", "en");
        assert_eq!((display.summary, display.alert), (format!("Exit code {code}"), code != 0));
        assert_eq!(call_display(&row, "", "zh-Hans").summary, format!("退出码 {code}"));
    }
    row.exit_code = None;
    assert_eq!(call_display(&row, "", "en").summary, "Exit code unknown");
    let background = call_display(&row, r#"{"command":"make","background":true}"#, "en");
    assert_eq!(
        (background.arguments.as_str(), background.summary),
        ("make", Text::new("ui-ai-completed").render("en"))
    );
    row.result = CallResult::Denied;
    row.error = Some("denied".into());
    let display = call_display(&row, "", "zh-Hans");
    assert_eq!((display.summary.as_str(), display.alert), ("已拒绝", true));
    assert_eq!(call_display(&row, r#"{"secrets":["cloud"]}"#, "en").summary, "Denied");
    row.tool = "secret_env".into();
    assert_eq!(call_display(&row, r#"{"names":["cloud"]}"#, "en").summary, "Denied");
    row.tool = "exec".into();
    row.connection_id = Some(Uuid::nil().to_string());
    assert_eq!(call_display(&row, "", "zh-Hans").summary, "已拒绝");
    row.error = Some("unknown_connection".into());
    assert_eq!(call_display(&row, "", "zh-Hans").summary, "已拒绝 · 不在授权范围");
    row.error = Some("locked".into());
    assert_eq!(call_display(&row, "", "en").summary, "Denied · Locked");
}

fn desktop_call(tool: &str, result: CallResult, error: &str, args: &str) -> CallDisplay {
    let row = CallRow {
        id: Uuid::nil().to_string(),
        at: 0,
        key_id: None,
        connection_id: None,
        tool: tool.into(),
        result,
        error: (!error.is_empty()).then(|| error.into()),
        exit_code: None,
        duration_ms: 100,
        out_bytes: if tool == "screenshot" { 318 << 10 } else { 20 },
    };
    call_display(&row, args, "zh-Hans")
}

#[test]
fn desktop_calls_are_described() {
    use CallResult::{Cancelled, Completed, Denied, Failed};
    for (tool, result, error, args, shown, alert) in [
        (
            "type",
            Cancelled,
            "person_active",
            r#"{"app":"excel.exe","chars":12,"method":"message"}"#,
            "输入文字|excel.exe · 字符 12|已停止 · 有人正在使用|0.1 s",
            true,
        ),
        (
            "click",
            Completed,
            "",
            r#"{"app":"excel.exe","role":"button","method":"accessibility"}"#,
            "点击|excel.exe · 按钮|成功|0.1 s",
            false,
        ),
        (
            "elements",
            Completed,
            "",
            r#"{"app":"excel.exe","elements":214}"#,
            "读取界面|excel.exe|元素 214|0.1 s",
            false,
        ),
        ("screenshot", Completed, "", r#"{"area":"screen"}"#, "截取屏幕|整个屏幕|318 KB|0.1 s", false),
        (
            "screenshot",
            Failed,
            "screen_locked",
            r#"{"area":"screen"}"#,
            "截取屏幕|整个屏幕|失败 · 已锁屏|0.1 s",
            true,
        ),
        (
            "click",
            Failed,
            "admin_window",
            r#"{"app":"taskmgr.exe"}"#,
            "点击|taskmgr.exe|失败 · 管理员窗口|0.1 s",
            true,
        ),
        (
            "screenshot",
            Denied,
            "desktop_denied",
            r#"{"area":"screen"}"#,
            "截取屏幕|整个屏幕|已拒绝 · 无桌面权限|—",
            true,
        ),
        ("windows", Denied, "desktop_off", "{}", "列出窗口|—|已拒绝 · 主机未允许|—", true),
        (
            "type",
            Completed,
            "",
            r#"{"chars":3,"targets":2}"#,
            "输入文字|— · 元素 2 · 字符 3|成功|0.1 s",
            false,
        ),
        (
            "screenshot",
            Failed,
            "window_gone",
            r#"{"area":"window"}"#,
            "截取屏幕|—|失败 · 窗口已关闭|0.1 s",
            true,
        ),
        (
            "window",
            Completed,
            "",
            r#"{"app":"excel.exe","action":"close"}"#,
            "管理窗口|excel.exe · 关闭|成功|0.1 s",
            false,
        ),
        (
            "clipboard",
            Failed,
            "clipboard_private",
            r#"{"action":"read"}"#,
            "使用剪贴板|读取|失败 · 剪贴板内容受保护|0.1 s",
            true,
        ),
        ("notify", Completed, "", r#"{"chars":5}"#, "发送通知|字符 5|成功|0.1 s", false),
        (
            "desktop",
            Denied,
            "desktop_busy",
            r#"{"action":"reserve"}"#,
            "预约桌面|预约|已拒绝 · 其他 AI 正在使用|—",
            true,
        ),
        (
            "job",
            Completed,
            "",
            r#"{"job":"k3f9a2","state":"running"}"#,
            "后台任务|k3f9a2|正在运行|0.1 s",
            false,
        ),
        (
            "job",
            Completed,
            "",
            r#"{"job":"k3f9a2","state":"stopped"}"#,
            "后台任务|k3f9a2|已停止|0.1 s",
            false,
        ),
        (
            "job",
            Completed,
            "",
            r#"{"job":"k3f9a2","state":"stopped","may_run":true}"#,
            "后台任务|k3f9a2|已停止 · 命令可能仍在运行|0.1 s",
            true,
        ),
        (
            "clipboard",
            CallResult::Failed,
            "not_found",
            r#"{"action":"write"}"#,
            "使用剪贴板|写入|失败 · 未找到文件|0.1 s",
            true,
        ),
        (
            "job",
            Completed,
            "",
            r#"{"job":"k3f9a2","state":"lost"}"#,
            "后台任务|k3f9a2|连接已中断|0.1 s",
            true,
        ),
        (
            "job",
            Completed,
            "",
            r#"{"job":"k3f9a2","state":"exited"}"#,
            "后台任务|k3f9a2|退出码未知|0.1 s",
            false,
        ),
    ] {
        let display = desktop_call(tool, result, error, args);
        assert_eq!([display.tool, display.arguments, display.summary, display.duration].join("|"), shown);
        assert_eq!(display.alert, alert, "{shown}");
    }
}

#[test]
fn desktop_calls_never_show_typed_text() {
    let args = r#"{"connection":"MARK","window":"MARK","element":"MARK","text":"MARK","title":"MARK","keys":"MARK","purpose":"MARK","program":"MARK","arguments":"MARK","action":"MARK","role":"MARK","area":"MARK","chars":4}"#;
    let tools: Vec<_> = rokan_tools_proto::tools().iter().filter(|info| info.desktop.is_some()).collect();
    assert!(tools.len() >= 14);
    for info in tools {
        let name = serde_json::json!(info.name);
        let tool = name.as_str().unwrap();
        for (result, error) in [(CallResult::Completed, ""), (CallResult::Failed, "not_found")] {
            let display = desktop_call(tool, result, error, args);
            assert!(![display.tool, display.arguments, display.summary].concat().contains("MARK"), "{tool}");
        }
    }
}

#[test]
fn every_refusal_of_a_desktop_has_a_reason() {
    let errors = [
        "desktop_denied",
        "desktop_off",
        "desktop_stopped",
        "desktop_busy",
        "no_user",
        "other_user",
        "screen_locked",
        "admin_prompt",
        "desktop_unreachable",
        "admin_window",
        "stale_element",
        "window_gone",
        "window_moved",
        "window_minimized",
        "not_in_front",
        "input_ignored",
        "not_responding",
        "not_found",
        "clipboard_private",
        "helper_failed",
    ];
    let shown = errors.map(|error| desktop_call("click", CallResult::Failed, error, "{}").summary);
    assert!(shown.iter().all(|text| text.starts_with("失败 · ")), "{shown:?}");
    assert_eq!(shown.iter().collect::<std::collections::HashSet<_>>().len(), errors.len());
}

#[test]
fn a_key_lists_what_it_allows() {
    use DesktopTier::{Control, None, View};
    let allowed = |tier, desktop| key_abilities(tier, desktop).into_iter().map(|ability| ability.allowed).collect::<Vec<_>>();
    assert_eq!(allowed(Tier::ReadOnly, None), [true, false, false, false]);
    assert_eq!(allowed(Tier::ReadOnly, View), [true, false, true, false]);
    assert_eq!(allowed(Tier::Full, None), [true, true, false, false]);
    assert_eq!(allowed(Tier::Full, Control), [true, true, true, true]);
}

#[tokio::test]
async fn hosts_summary_counts_the_original_response() {
    let home = tempfile::tempdir().unwrap();
    let (app, backend) = start(home.path(), Arc::new(MemoryKeyStore::new())).await;
    let ai = app.ai();
    let c = backend
        .save_connection(
            None,
            draft("web", "one.example", vec![AuthRef::Agent], vec![]),
            None,
            SecretChange::Keep,
            SecretChange::Keep,
        )
        .await
        .unwrap();
    let key = ai
        .create_key(
            "test".into(),
            Tier::ReadOnly,
            DesktopTier::None,
            Scope::Connections { ids: vec![c.id.to_string()] },
            None,
            vec![],
        )
        .await
        .unwrap();
    ai.set_cli(true).await.unwrap();
    let mut client = tokio::net::UnixStream::connect(home.path().join("data/tools.sock")).await.unwrap();
    let msg = serde_json::json!({"key":key.secret,"tool":"hosts","args":{}});
    client.write_all(format!("{msg}\n").as_bytes()).await.unwrap();
    let mut reply = String::new();
    client.read_to_string(&mut reply).await.unwrap();
    assert!(reply.contains("web"));
    ai.revoke_key(key.row.id).await.unwrap();
    let row = ai.calls(CallFilter::default()).await.unwrap().remove(0);
    let raw = ai.call_args(row.id.clone()).await.unwrap();
    assert!(!raw.contains("web"));
    assert_eq!(call_display(&row, &raw, "zh-Hans").summary, "主机 1");
    app.shutdown();
}

mod secrets {
    use super::*;
    use crate::backend::mock::method;

    pub(super) fn draft(name: &str, value: &str) -> SecretDraftInput {
        SecretDraftInput {
            name: name.into(),
            platform: SecretPlatform::Aws,
            note: "ops".into(),
            vars: vec![SecretVar {
                name: "TOKEN".into(),
                value: value.into(),
            }],
        }
    }

    #[tokio::test]
    async fn env_parser_handles_common_forms() {
        let (home, app) = isolated().await;
        let path = home.path().join("fixture.txt");
        let file = path.to_str().unwrap().to_owned();
        let text = "export A=1\r\nB=\"x # y\"\r\nC='q'\r\nD=\r\n# comment\r\n\r\nE=v # trailing\r\nF='x=y' # end\r\n";
        fs::write(&path, text).unwrap();
        let preview = app.ai().parse_env_file(file.clone()).await.unwrap();
        let vars = preview.vars;
        assert!(
            vars.iter()
                .map(|v| (v.name.as_str(), v.value.as_str()))
                .eq([("A", "1"), ("B", "x # y"), ("C", "q"), ("D", ""), ("E", "v"), ("F", "x=y")])
        );
        assert!(fs::read_to_string(&path).unwrap() == text);
        #[cfg(target_os = "macos")]
        assert_eq!(app.ai().trash_file(preview.source).await.unwrap(), Some(file.clone()));
        assert!(path.is_file());
        assert!(app.ai().parse_env_file(home.path().display().to_string()).await.is_err());
        for bad in ["BAD-NAME=marker", "1X=marker", "bad=marker", "Z='marker", "Z=\"marker\" extra", "marker"] {
            fs::write(&path, format!("# comment\n\n{bad}")).unwrap();
            let error = app.ai().parse_env_file(file.clone()).await.err().unwrap().to_string();
            assert!(error.contains('3') && !error.contains("marker"));
        }
    }

    #[tokio::test]
    async fn trash_requires_unchanged_imported_file() {
        let (home, app) = isolated().await;
        let ai = app.ai();
        let path = home.path().join("fixture.txt");
        let file = path.display().to_string();
        fs::write(&path, "X=1").unwrap();
        let original = ai.parse_env_file(file.clone()).await.unwrap().source;
        let replacement = home.path().join("other.txt");
        fs::write(&replacement, "X=2").unwrap();
        #[cfg(unix)]
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        #[cfg(windows)]
        let modified = std::time::UNIX_EPOCH + Duration::from_secs(1);
        fs::File::options().write(true).open(&replacement).unwrap().set_modified(modified).unwrap();
        fs::rename(replacement, &path).unwrap();
        #[cfg(unix)]
        assert!(ai.trash_file(original).await.unwrap_err().to_string().contains("Import"));
        #[cfg(not(unix))]
        assert!(ai.trash_file(original).await.is_err());
        let same_size = ai.parse_env_file(file.clone()).await.unwrap().source;
        fs::write(&path, "X=3").unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        assert!(ai.trash_file(same_size).await.is_err());
        let next = ai.parse_env_file(file.clone()).await.unwrap().source;
        fs::write(&path, "X=updated").unwrap();
        assert!(ai.trash_file(next).await.is_err());
        #[cfg(not(target_os = "linux"))]
        {
            let unchanged = ai.parse_env_file(file.clone()).await.unwrap().source;
            assert_eq!(ai.trash_file(unchanged).await.unwrap(), Some(file.clone()));
        }
        let (mock, _, _) = make(MockScenario::Showcase).await;
        let simulated = mock.ai().parse_env_file(file).await.unwrap();
        assert!(mock.ai().trash_file(simulated.source).await.unwrap().is_none());
        #[cfg(windows)]
        assert!(!path.exists());
        #[cfg(not(windows))]
        assert_eq!(fs::read_to_string(path).unwrap(), "X=updated");
    }

    #[tokio::test]
    async fn import_limits_apply_before_preview() {
        let (home, app) = isolated().await;
        let ai = app.ai();
        let file = home.path().join("fixture.txt").display().to_string();
        let at_limit = format!("#{}", "a".repeat(256 * 1024 - 1));
        fs::write(&file, &at_limit).unwrap();
        assert!(ai.parse_env_file(file.clone()).await.is_ok());
        fs::write(&file, at_limit + "x").unwrap();
        assert!(ai.parse_env_file(file.clone()).await.is_err());
        let mut text = format!("# comment\nX={}\n", "λ".repeat(8192));
        for i in 1..32 {
            text.push_str(&format!("X{i}=value\n"));
        }
        fs::write(&file, &text).unwrap();
        assert_eq!(ai.parse_env_file(file.clone()).await.unwrap().vars.len(), 32);
        for (input, line) in [(text + "OVER=marker\nbad", "34"), (format!("\nX={}a\nbad", "λ".repeat(8192)), "2")] {
            fs::write(&file, input).unwrap();
            let error = ai.parse_env_file(file.clone()).await.err().unwrap().to_string();
            assert!(error.contains(line) && !error.contains("marker"));
        }
    }

    fn grant(name: &str, tier: Tier) -> SecretGrant {
        SecretGrant { name: name.into(), tier }
    }

    #[tokio::test]
    async fn inactive_grants_do_not_count_or_affect_deletion() {
        let (_home, app) = isolated().await;
        let (mock, _, _) = make(MockScenario::Showcase).await;
        for ai in [app.ai(), mock.ai()] {
            ai.save_platform_secret(None, draft("cloud", "marker")).await.unwrap();
            let id = ai.platform_secrets().await.unwrap().into_iter().find(|s| s.name == "cloud").unwrap().id;
            for (name, expires) in [("valid", None), ("expired", Some(1)), ("revoked", None)] {
                let key = ai
                    .create_key(
                        name.into(),
                        Tier::ReadOnly,
                        DesktopTier::None,
                        Scope::Connections { ids: vec![] },
                        expires,
                        vec![id.clone()],
                    )
                    .await
                    .unwrap();
                if name == "revoked" {
                    ai.revoke_key(key.row.id).await.unwrap();
                }
            }
            assert_eq!(ai.platform_secrets().await.unwrap().iter().find(|s| s.id == id).unwrap().key_count, 1);
            assert_eq!(ai.secret_delete_impact(id).await.unwrap(), [grant("valid", Tier::ReadOnly)]);
        }
    }

    #[tokio::test]
    async fn secret_edits_and_grant_changes_survive_until_deletion() {
        let (_home, app) = isolated().await;
        let ai = app.ai();
        ai.save_platform_secret(None, draft("cloud", "first-marker")).await.unwrap();
        let row = ai.platform_secrets().await.unwrap().remove(0);
        assert_eq!((row.name.as_str(), row.platform, row.note.as_str()), ("cloud", SecretPlatform::Aws, "ops"));
        assert_eq!(row.vars, ["TOKEN"]);
        assert_eq!((row.last_used_at, row.key_count), (None, 0));
        assert!(ai.secret_values(row.id.clone()).await.unwrap()[0].value == "first-marker");
        ai.save_platform_secret(Some(row.id.clone()), draft("renamed", "second-marker")).await.unwrap();
        assert_eq!(ai.platform_secrets().await.unwrap()[0].name, "renamed");
        assert!(ai.secret_values(row.id.clone()).await.unwrap()[0].value == "second-marker");
        ai.delete_platform_secret(row.id.clone()).await.unwrap();
        assert!(ai.platform_secrets().await.unwrap().is_empty());
        assert!(ai.secret_values(row.id).await.is_err());

        ai.save_platform_secret(None, draft("cloud", "marker")).await.unwrap();
        let id = ai.platform_secrets().await.unwrap().remove(0).id;
        let scope = Scope::Connections { ids: vec![] };
        let key = ai
            .create_key("ops".into(), Tier::ReadOnly, DesktopTier::None, scope.clone(), None, vec![])
            .await
            .unwrap();
        assert!(key.row.secret_ids.is_empty());
        ai.update_key(
            key.row.id.clone(),
            "ops".into(),
            Tier::ReadOnly,
            DesktopTier::None,
            scope.clone(),
            None,
            vec![id.clone()],
        )
        .await
        .unwrap();
        assert_eq!(ai.platform_secrets().await.unwrap()[0].key_count, 1);
        assert_eq!(ai.secret_delete_impact(id.clone()).await.unwrap(), [grant("ops", Tier::ReadOnly)]);
        assert!(
            ai.update_key(
                key.row.id.clone(),
                "changed".into(),
                Tier::Full,
                DesktopTier::None,
                scope.clone(),
                None,
                vec![Uuid::nil().to_string()]
            )
            .await
            .is_err()
        );
        let saved = ai.keys().await.unwrap().remove(0);
        assert_eq!(saved.secret_ids, std::slice::from_ref(&id));
        assert_eq!(saved.tier, Tier::ReadOnly);
        ai.update_key(key.row.id, "ops".into(), Tier::ReadOnly, DesktopTier::None, scope.clone(), None, vec![])
            .await
            .unwrap();
        assert!(ai.secret_delete_impact(id.clone()).await.unwrap().is_empty());
        let second = ai
            .create_key("two".into(), Tier::Full, DesktopTier::None, scope, None, vec![id.clone()])
            .await
            .unwrap();
        assert_eq!(second.row.secret_ids, std::slice::from_ref(&id));
        ai.delete_platform_secret(id).await.unwrap();
        assert!(
            ai.keys().await.unwrap().iter().all(|k| k.secret_ids.is_empty()),
            "deleting the second secret clears grants"
        );
    }

    #[tokio::test]
    async fn delete_reports_impact() {
        let (app, mock, _) = make(MockScenario::Showcase).await;
        let ai = app.ai();
        let rows = ai.platform_secrets().await.unwrap();
        assert_eq!(rows.len(), 3);
        let row = rows.iter().find(|s| s.key_count == 2).unwrap();
        let grants = ai.secret_delete_impact(row.id.clone()).await.unwrap();
        assert_eq!(grants, [grant("Claude Code", Tier::Full), grant("Status checks", Tier::ReadOnly)]);
        assert!(!mock.calls().iter().any(|s| s == method::SECRET_VALUES));
        ai.delete_platform_secret(row.id.clone()).await.unwrap();
        assert!(ai.keys().await.unwrap().iter().all(|key| !key.secret_ids.contains(&row.id)));
        assert!(ai.secret_values(row.id.clone()).await.is_err());
    }

    #[tokio::test]
    async fn secret_values_discarded_across_unlock_generations() {
        let (app, mock, _) = make(MockScenario::Showcase).await;
        app.set_password(None, "pw".into()).await.unwrap();
        let ai = app.ai();
        let id = ai.platform_secrets().await.unwrap().remove(0).id;
        let gate = mock.gate_after(method::SECRET_VALUES, 1);
        let read = tokio::spawn(async move { ai.secret_values(id).await });
        gate.entered().await;
        app.lock().await;
        app.unlock("pw".into()).await;
        gate.release();
        assert!(read.await.unwrap().is_err());
    }
}

mod presentation {
    use super::*;
    use crate::backend::mock::method;
    use crate::deployments::PromptAnswer;

    #[test]
    fn checks_only_names_in_field_order() {
        for (name, expected) in [
            ("0-key", true),
            ("a", true),
            ("", false),
            ("-a", false),
            ("A", false),
            ("a_", false),
            ("é", false),
        ] {
            assert_eq!(secret_check(name.into(), vec!["_1".into()]).valid, expected);
        }
        let mut vars: Vec<String> = (0..32).map(|i| format!("A{i}")).collect();
        assert!(secret_check("0".repeat(63), vars.clone()).valid);
        assert!(!secret_check("a".repeat(64), vars.clone()).valid);
        vars.push("_".into());
        assert!(!secret_check("a".into(), vars).valid);
        for fields in [vec![], vec!["".into()]] {
            let check = secret_check("a".into(), fields);
            assert!(!check.valid && check.invalid.is_empty());
        }
        let check = secret_check("x".into(), ["A", "A", "1A", "bad", "A", "A-", "字", ""].map(String::from).to_vec());
        assert_eq!(check.invalid, ["A", "1A", "bad", "A-", "字"]);
        assert!(!check.valid);
    }

    fn key_draft(name: &str, secret_ids: Vec<String>) -> KeyDraftInput {
        KeyDraftInput {
            name: name.into(),
            tier: Tier::ReadOnly,
            desktop: DesktopTier::None,
            scope: Scope::Connections { ids: vec![] },
            expires_at: None,
            secret_ids,
        }
    }

    async fn loaded() -> (Arc<App>, Arc<crate::backend::mock::MockBackend>, Arc<AiModel>) {
        let (app, mock, _) = make(MockScenario::Showcase).await;
        let ai = app.ai();
        ai.reload(false).wait().await.unwrap();
        (app, mock, ai)
    }

    async fn ask(ai: &AiModel, action: AiQuestion) -> Arc<AiPrompt> {
        let AiResult::Ask { prompt } = ai.question(action).wait().await.unwrap() else {
            panic!("missing question")
        };
        prompt
    }

    #[tokio::test]
    async fn history_and_stale_answers_leave_editor_feedback_alone() {
        for refresh_first in [false, true] {
            let (_app, mock, ai) = loaded().await;
            let prompt = ask(&ai, AiQuestion::Clear).await;
            ai.edit_secret(None).wait().await.unwrap();
            mock.fail_next(method::SAVE_PLATFORM_SECRET, BackendError::Unavailable);
            let gate = mock.gate(method::SAVE_PLATFORM_SECRET, 1);
            let save = ai.save_secret(ai.state().presentation, None, super::secrets::draft("new", "demo")).unwrap();
            gate.entered().await;
            if refresh_first {
                ai.refresh_history().wait().await.unwrap();
            }
            gate.release();
            assert!(save.wait().await.is_err());
            let error = ai.state().error.unwrap();
            if !refresh_first {
                ai.refresh_history().wait().await.unwrap();
            }
            assert_eq!(ai.state().error.as_ref(), Some(&error));
            prompt.answer(PromptAnswer::Cancel).wait().await.unwrap();
            assert_eq!(ai.state().error, Some(error));
        }
    }

    #[tokio::test]
    async fn history_pages_bound_metadata_as_well_as_indices() {
        let (_app, _, ai) = loaded().await;
        assert!(ai.state().count > 1);
        let first = ai.call_rows(0, 1, 0);
        let second = ai.call_rows(1, 1, 0);
        assert_eq!(first.records.as_ref().unwrap().len(), 1);
        assert_eq!(second.records.as_ref().unwrap().len(), 1);
        assert_ne!(first.records.unwrap()[0].id, second.records.unwrap()[0].id);
    }

    #[tokio::test]
    async fn new_key_selection_is_published_with_the_catalog() {
        let (app, mock, rec) = make(MockScenario::Showcase).await;
        let ai = app.ai();
        ai.edit_key(None);
        let gate = mock.gate(method::ACCESS_KEYS, 1);
        let create = ai.save_key(ai.state().presentation, None, key_draft("demo", vec![])).unwrap();
        let before = rec.changed().len();
        gate.entered().await;
        let premature = rec.changed()[before..].contains(&ModelId::Ai);
        gate.release();
        let AiResult::Created { key, .. } = create.wait().await.unwrap() else {
            panic!()
        };
        assert!(!premature);
        assert!(ai.catalog().keys.contains(&key.row));
        assert_eq!(ai.state().selection, Some(key.row.id));
    }

    #[tokio::test]
    async fn an_expiry_raises_the_catalog_only_while_keys_are_shown() {
        let (app, _, rec) = make(MockScenario::Showcase).await;
        let ai = app.ai();
        let version = || ai.state().catalog_version;
        let secret = ai.platform_secrets().await.unwrap().remove(0);
        ai.reload(false).wait().await.unwrap();
        ai.select_secret(Some(secret.id.clone()));
        let counts = || {
            let listed = ai.catalog().secrets.into_iter().find(|row| row.id == secret.id).unwrap().key_count;
            (listed, ai.state().selected_secret.unwrap().key_count)
        };
        let expiring = async || {
            let end = jiff::Timestamp::now().as_second() + 2;
            let scope = Scope::Connections { ids: vec![] };
            ai.create_key("short".into(), Tier::ReadOnly, DesktopTier::None, scope, Some(end), vec![secret.id.clone()])
                .await
                .unwrap();
            ai.reload(true).wait().await.unwrap();
            version()
        };
        let before = expiring().await;
        assert_eq!(counts(), (secret.key_count + 1, secret.key_count + 1));
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(version(), before);
        for visible in [true, false, true] {
            ai.set_visible(visible);
            assert_eq!(version(), before + 1);
        }
        let before = expiring().await;
        rec.until(|_| version() > before).await;
        assert_eq!(version(), before + 1);
        let now = jiff::Timestamp::now().as_second();
        assert!(ai.catalog().keys.iter().all(|key| key.name != "short" || !key.active(now)));
        assert_eq!(counts(), (secret.key_count, secret.key_count));
    }

    #[tokio::test]
    async fn idle_disclosure_and_editor_cleanup_are_silent() {
        let (app, _, rec) = make(MockScenario::Showcase).await;
        let ai = app.ai();
        let before = rec.changed().len();
        ai.dismiss();
        ai.conceal_secrets();
        assert!(!rec.changed()[before..].contains(&ModelId::Ai));
    }

    #[tokio::test]
    async fn filtering_uses_cached_history_and_today_includes_both_endpoints() {
        let (_app, mock, ai) = loaded().await;
        let before = mock.calls();
        let page = ai.call_rows(0, 100, 0);
        let rows = page.records.unwrap();
        let denied = rows.iter().find(|r| r.result == CallResult::Denied).unwrap();
        ai.set_filter(CallFilter {
            key_id: denied.key_id.clone(),
            connection_id: denied.connection_id.clone(),
            result: Some(CallResult::Denied),
        });
        let filtered = ai.call_rows(0, 100, page.records_version);
        assert!(filtered.records.is_none());
        assert!(!filtered.indices.is_empty());
        assert!(
            filtered
                .indices
                .iter()
                .map(|&i| &rows[i as usize])
                .all(|r| r.key_id == denied.key_id && r.connection_id == denied.connection_id && r.result == CallResult::Denied)
        );
        assert_ne!(page.version, filtered.version);
        assert_eq!(mock.calls(), before);
        ai.refresh_history().wait().await.unwrap();
        assert_eq!(ai.call_rows(0, 100, 0).version, filtered.version);
        let now = jiff::Timestamp::now().to_zoned_datetime(rokan_core::zone::system());
        let start = now.start_of_day().unwrap().timestamp().as_second();
        let end = now.timestamp().as_second();
        let rows = [start - 1, start, end, end + 1].map(|at| CallRow { at, ..denied.clone() });
        assert_eq!(super::super::presentation::today(&rows, now), 2);
        let prompt = ask(&ai, AiQuestion::Clear).await;
        prompt.answer(PromptAnswer::Action).wait().await.unwrap();
        assert!(ai.call_rows(0, 100, 0).indices.is_empty());
        assert_eq!(ai.state().filter, CallFilter::default());
    }

    #[tokio::test]
    async fn editor_and_detail_tickets_bind_the_original_object() {
        let (_app, mock, ai) = loaded().await;
        ai.select_section(AiSection::Secrets);
        let row = ai.state().selected_secret.unwrap();
        let detail = ai.state().detail;
        let _request = ai.read_variable(row.id.clone(), row.vars[0].clone(), detail).unwrap();
        ai.conceal_secrets();
        assert!(ai.read_variable(row.id.clone(), row.vars[0].clone(), detail).is_none());
        ai.edit_secret(Some(row)).wait().await.unwrap();
        assert!(ai.save_secret(ai.state().presentation, None, super::secrets::draft("wrong", "demo")).is_none());
        let key = ai.catalog().keys[0].clone();
        ai.edit_key(Some(key.clone()));
        let ticket = ai.state().presentation;
        ai.edit_key(Some(key.clone()));
        let before = mock.calls();
        for (ticket, id) in [(ticket, Some(key.id)), (ai.state().presentation, None)] {
            assert!(ai.save_key(ticket, id, key_draft("bad", vec![])).is_none());
        }
        assert_eq!(before, mock.calls());
    }

    #[tokio::test]
    async fn reading_a_variable_requires_the_same_selection_and_section() {
        let (_app, mock, ai) = loaded().await;
        let catalog = ai.catalog();
        let row = &catalog.secrets[0];
        let name = row.vars[0].clone();
        ai.select_section(AiSection::Secrets);
        assert!(ai.read_variable(row.id.clone(), "missing".into(), ai.state().detail).is_none());
        for (i, section) in [false, true].into_iter().enumerate() {
            let gate = mock.gate_after(method::SECRET_VALUES, i as u32 + 1);
            let request = ai.read_variable(row.id.clone(), name.clone(), ai.state().detail).unwrap();
            gate.entered().await;
            if section {
                ai.select_section(AiSection::Keys);
                ai.select_section(AiSection::Secrets);
            } else {
                ai.select_secret(Some(catalog.secrets[1].id.clone()));
                ai.select_secret(Some(row.id.clone()));
            }
            gate.release();
            assert!(matches!(request.wait().await, Ok(AiResult::Done)));
        }
    }

    #[tokio::test]
    async fn deletion_resume_and_revocation_require_individual_consent() {
        let (_app, _, ai) = loaded().await;
        let catalog = ai.catalog();
        let row = catalog.secrets.iter().find(|r| r.key_count == 2).unwrap();
        let delete = || AiQuestion::DeleteSecret { id: row.id.clone() };
        let prompt = ask(&ai, delete()).await;
        assert!(prompt.text().title.contains(&row.name));
        assert_eq!(
            prompt.grants().iter().map(|g| g.name.as_str()).collect::<Vec<_>>(),
            ["Claude Code", "Status checks"]
        );
        prompt.answer(PromptAnswer::Cancel).wait().await.unwrap();
        assert_eq!(ai.catalog().secrets.len(), 3);
        ask(&ai, delete()).await.answer(PromptAnswer::Action).wait().await.unwrap();
        assert!(ai.catalog().keys.iter().all(|k| !k.secret_ids.contains(&row.id)));
        let pause = &catalog.pauses[0];
        let resume = || AiQuestion::Resume {
            key: pause.key_id.clone(),
            connection: pause.connection_id.clone(),
            host: "example".into(),
        };
        let revoke = || AiQuestion::Revoke {
            id: catalog.keys[0].id.clone(),
        };
        for answer in [PromptAnswer::Cancel, PromptAnswer::Action] {
            let prompt = ask(&ai, resume()).await;
            assert!(prompt.text().message.contains("example"));
            prompt.answer(answer).wait().await.unwrap();
            assert_eq!(ai.catalog().pauses.is_empty(), answer == PromptAnswer::Action);
            let prompt = ask(&ai, revoke()).await;
            assert!(prompt.text().title.contains(&catalog.keys[0].name));
            prompt.answer(answer).wait().await.unwrap();
            assert_eq!(ai.catalog().keys[0].revoked_at.is_some(), answer == PromptAnswer::Action);
        }
    }

    #[tokio::test]
    async fn moving_and_overwriting_require_a_live_answer() {
        let (_app, mock, ai) = loaded().await;
        let group = mock.groups().await.unwrap()[0].id.to_string();
        let prompt = ask(&ai, AiQuestion::Move { group }).await;
        assert!(prompt.text().message.contains("Codex"));
        assert!(matches!(prompt.answer(PromptAnswer::Cancel).wait().await.unwrap(), AiResult::Done));
        let install = || AiQuestion::InstallSkill { dir: None };
        let gate = mock.gate(method::INSTALL_SKILL, 1);
        let request = ai.question(install());
        assert!(ai.state().installing);
        assert!(ai.install().is_none());
        gate.entered().await;
        gate.release();
        request.wait().await.unwrap();
        assert!(ai.state().skill.is_some());
        drop(ask(&ai, install()).await);
        assert!(!ai.state().installing);
        for answer in [PromptAnswer::Other, PromptAnswer::Cancel, PromptAnswer::Action] {
            let prompt = ask(&ai, install()).await;
            assert!(ai.install().is_none());
            prompt.answer(answer).wait().await.unwrap();
            assert_eq!(ai.state().skill.is_some(), answer == PromptAnswer::Action);
            assert!(!ai.state().installing);
        }
    }

    #[tokio::test]
    async fn only_successful_import_offers_the_original_source() {
        let (_app, mock, ai) = loaded().await;
        let ticket = ai.begin_editor();
        ai.dismiss();
        assert!(ai.preview_secret(ticket, "old".into()).is_none());
        let ticket = ai.begin_editor();
        let AiResult::Draft { source: Some(source), .. } = ai.preview_secret(ticket, "fixture.txt".into()).unwrap().wait().await.unwrap() else {
            panic!("missing preview")
        };
        let save = || ai.save_secret(ticket, None, super::secrets::draft("imported", "demo"));
        assert!(save().is_none());
        ai.accept_import();
        mock.fail_next(method::SAVE_PLATFORM_SECRET, BackendError::Unavailable);
        assert!(save().unwrap().wait().await.is_err());
        assert!(!ai.state().saving && ai.state().imported_path.is_none());
        save().unwrap().wait().await.unwrap();
        assert_eq!(ai.state().selected_secret.unwrap().name, "imported");
        assert!(ai.current_import(source.clone()));
        let gate = mock.gate_after(method::TRASH_FILE, 1);
        let trash = ai.trash_import().unwrap();
        gate.entered().await;
        ai.dismiss_import_notice();
        gate.release();
        assert!(matches!(trash.wait().await.unwrap(), AiResult::Done));
        assert!(!ai.current_import(source));
    }

    #[tokio::test]
    async fn creation_is_single_use_and_updates_reload_grants() {
        let (_app, mock, ai) = loaded().await;
        let grant = ai.catalog().secrets.last().unwrap().id.clone();
        ai.edit_key(None);
        let save = |id, grants| ai.save_key(ai.state().presentation, id, key_draft("access", grants));
        let gate = mock.gate(method::CREATE_ACCESS_KEY, 1);
        let request = save(None, vec![]).unwrap();
        assert!(ai.state().saving && save(None, vec![]).is_none());
        gate.entered().await;
        gate.release();
        let AiResult::Created { key, .. } = request.wait().await.unwrap() else {
            panic!("missing created key")
        };
        assert!(request.wait().await.is_err() && save(None, vec![]).is_none());
        ai.edit_key(Some(key.row.clone()));
        save(Some(key.row.id), vec![grant.clone()]).unwrap().wait().await.unwrap();
        assert_eq!(ai.state().selected.unwrap().secret_ids, [grant]);
        assert_eq!(ai.catalog().secrets.last().unwrap().key_count, 1);
        let version = ai.state().history_version;
        mock.fail_next(method::LIST_CALLS, BackendError::Unavailable);
        ai.reload(true).wait().await.unwrap();
        assert_eq!(ai.state().history_version, version);
        assert!(ai.reload(false).wait().await.is_err());
    }

    #[tokio::test]
    async fn stale_questions_and_dropped_install_waits_do_not_keep_permission() {
        let (app, mock, ai) = loaded().await;
        let gate = mock.gate(method::INSTALL_CLI, 1);
        drop(ai.install().unwrap());
        gate.entered().await;
        assert!(matches!(
            ai.question(AiQuestion::InstallSkill { dir: None }).wait().await.unwrap(),
            AiResult::Done
        ));
        gate.release();
        crate::testing::settle(&app).await;
        assert!(!ai.state().installing && ai.state().cli.is_some());
        let prompt = ask(&ai, AiQuestion::Clear).await;
        ai.dismiss();
        prompt.answer(PromptAnswer::Action).wait().await.unwrap();
        assert!(ai.state().count > 0);
        let prompt = ask(&ai, AiQuestion::Clear).await;
        app.set_password(None, "pw".into()).await.unwrap();
        app.lock().await;
        app.unlock("pw".into()).await;
        assert!(!prompt.current());
        let s = ai.state();
        assert!(s.cli.is_none() && s.selection.is_none() && s.count == 0);
        prompt.answer(PromptAnswer::Action).wait().await.unwrap();
        ai.reload(false).wait().await.unwrap();
        assert!(ai.state().count > 0);
    }
}

#[test]
fn a_saved_secret_is_zeroizing_from_the_hand_off() {
    let input = SecretDraftInput {
        name: "tabbed".into(),
        platform: SecretPlatform::Other,
        note: String::new(),
        vars: vec![SecretVar {
            name: "TOKEN".into(),
            value: "a\tb".into(),
        }],
    };
    let draft = super::secrets::platform_draft(input);
    let value: &zeroize::Zeroizing<String> = &draft.vars[0].1;
    assert_eq!(value.as_str(), "a\tb");
}
