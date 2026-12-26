use std::fs;
use std::path::Path;

use rokan_tools_proto::{Candidate, DesktopLevel, Entry, ErrorCode, Reply, Request, Tier, ToolError, ToolName, cli_tools, exit_code, skill_markdown, tools};
use serde_json::{Value, json};

const NAMES: [(ToolName, &str); 29] = [
    (ToolName::Hosts, "hosts"),
    (ToolName::Stats, "stats"),
    (ToolName::Ls, "ls"),
    (ToolName::Cat, "cat"),
    (ToolName::Services, "services"),
    (ToolName::ServiceLogs, "service_logs"),
    (ToolName::Containers, "containers"),
    (ToolName::ContainerLogs, "container_logs"),
    (ToolName::Secrets, "secrets"),
    (ToolName::SecretEnv, "secret_env"),
    (ToolName::Exec, "exec"),
    (ToolName::Job, "job"),
    (ToolName::Put, "put"),
    (ToolName::Upload, "upload"),
    (ToolName::Download, "download"),
    (ToolName::Windows, "windows"),
    (ToolName::Screenshot, "screenshot"),
    (ToolName::Elements, "elements"),
    (ToolName::Wait, "wait"),
    (ToolName::Click, "click"),
    (ToolName::Type, "type"),
    (ToolName::Key, "key"),
    (ToolName::Scroll, "scroll"),
    (ToolName::Drag, "drag"),
    (ToolName::Hover, "hover"),
    (ToolName::Window, "window"),
    (ToolName::Clipboard, "clipboard"),
    (ToolName::Notify, "notify"),
    (ToolName::Desktop, "desktop"),
];

const ERRORS: [(ErrorCode, &str, u8); 39] = [
    (ErrorCode::Locked, "locked", 66),
    (ErrorCode::Unavailable, "unavailable", 71),
    (ErrorCode::InvalidKey, "invalid_key", 67),
    (ErrorCode::Denied, "denied", 68),
    (ErrorCode::UnknownConnection, "unknown_connection", 71),
    (ErrorCode::AmbiguousConnection, "ambiguous_connection", 71),
    (ErrorCode::NeedsInteractiveLogin, "needs_interactive_login", 71),
    (ErrorCode::HostKeyUntrusted, "host_key_untrusted", 71),
    (ErrorCode::Timeout, "timeout", 69),
    (ErrorCode::Cancelled, "cancelled", 71),
    (ErrorCode::RemoteStateUnknown, "remote_state_unknown", 70),
    (ErrorCode::TooLarge, "too_large", 71),
    (ErrorCode::InvalidArguments, "invalid_arguments", 64),
    (ErrorCode::Busy, "busy", 71),
    (ErrorCode::RemoteError, "remote_error", 71),
    (ErrorCode::Unsupported, "unsupported", 71),
    (ErrorCode::NeedsAgent, "needs_agent", 71),
    (ErrorCode::Internal, "internal", 71),
    (ErrorCode::DesktopDenied, "desktop_denied", 71),
    (ErrorCode::DesktopOff, "desktop_off", 71),
    (ErrorCode::DesktopStopped, "desktop_stopped", 71),
    (ErrorCode::DesktopBusy, "desktop_busy", 71),
    (ErrorCode::NoUser, "no_user", 71),
    (ErrorCode::OtherUser, "other_user", 71),
    (ErrorCode::ScreenLocked, "screen_locked", 71),
    (ErrorCode::AdminPrompt, "admin_prompt", 71),
    (ErrorCode::DesktopUnreachable, "desktop_unreachable", 71),
    (ErrorCode::AdminWindow, "admin_window", 71),
    (ErrorCode::PersonActive, "person_active", 71),
    (ErrorCode::StaleElement, "stale_element", 71),
    (ErrorCode::WindowGone, "window_gone", 71),
    (ErrorCode::WindowMoved, "window_moved", 71),
    (ErrorCode::WindowMinimized, "window_minimized", 71),
    (ErrorCode::NotInFront, "not_in_front", 71),
    (ErrorCode::InputIgnored, "input_ignored", 71),
    (ErrorCode::NotResponding, "not_responding", 71),
    (ErrorCode::NotFound, "not_found", 71),
    (ErrorCode::ClipboardPrivate, "clipboard_private", 71),
    (ErrorCode::HelperFailed, "helper_failed", 71),
];

#[test]
fn wire_names_are_stable() {
    for (name, text) in NAMES {
        assert_eq!(json!(name), text);
        assert_eq!(serde_json::from_value::<ToolName>(json!(text)).unwrap(), name);
    }
    for (code, text, status) in ERRORS {
        assert_eq!(json!(code), text);
        assert_eq!(exit_code(&code), status, "{text}");
        assert_eq!(serde_json::from_value::<ErrorCode>(json!(text)).unwrap(), code);
    }
}

#[test]
fn socket_messages_round_trip() {
    let request = json!({"key":"", "tool":"stats", "args":{"connection":"web"}});
    let parsed: Request = serde_json::from_value(request.clone()).unwrap();
    assert_eq!(parsed.tool, ToolName::Stats);
    assert_eq!(json!(parsed), request);
    let error = Reply::Error(ToolError {
        code: ErrorCode::AmbiguousConnection,
        message: "Choose a connection ID.".into(),
        candidates: vec![Candidate {
            id: "abc".into(),
            name: "web".into(),
        }],
    });
    let failure = json!({"error":{"code":"ambiguous_connection","message":"Choose a connection ID.","candidates":[{"id":"abc","name":"web"}]}});
    let data = json!({"output":"first\nsecond"});
    for (reply, wire) in [(error, failure), (Reply::Ok(data.clone()), json!({"ok":data}))] {
        let bytes = serde_json::to_vec(&reply).unwrap();
        assert!(!bytes.contains(&b'\n'));
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), wire);
        assert_eq!(serde_json::from_value::<Reply>(wire).unwrap(), reply);
    }
}

#[test]
fn every_tool_has_schema_and_cli() {
    use ToolName::*;
    assert_eq!(tools().len(), NAMES.len());
    for ((name, wire), tool) in NAMES.into_iter().zip(tools()) {
        assert_eq!(tool.name, name);
        if tool.desktop.is_some() {
            continue;
        }
        assert_eq!(
            tool.tier,
            if matches!(name, Exec | Job | Put | Upload) {
                Tier::Full
            } else {
                Tier::ReadOnly
            }
        );
        assert!(!tool.summary_en.is_empty());
        assert_eq!(tool.cli.is_none(), matches!(name, Upload | Download));
        if let Some(cli) = &tool.cli {
            assert!(cli.usage.starts_with("rokan "));
            assert!(!cli.description.is_empty());
            assert!(cli.example.starts_with("rokan "));
        }
        let schema = &tool.params_schema;
        assert_eq!(schema["type"], "object", "{wire}");
        assert_eq!(schema["additionalProperties"], false, "{wire}");
        let required: &[&str] = match name {
            Hosts | Secrets | Job => &[],
            SecretEnv => &["names", "command"],
            Stats | Services | Containers => &["connection"],
            Ls | Cat | Upload | Download => &["connection", "path"],
            ServiceLogs => &["connection", "unit"],
            ContainerLogs => &["connection", "container"],
            Exec => &["connection", "command"],
            Put => &["connection", "path", "content", "encoding"],
            _ => unreachable!(),
        };
        assert_eq!(schema["required"], json!(required), "{wire}");
        let properties = schema["properties"].as_object().unwrap();
        for &field in required {
            assert_eq!(properties[field]["type"], if field == "names" { "array" } else { "string" }, "{wire}.{field}");
        }
        let optional = match name {
            ServiceLogs | ContainerLogs => Some(("lines", 5000, 200)),
            Exec => Some(("timeout_secs", 600, 45)),
            _ => None,
        };
        let more: &[&str] = match name {
            Exec => &["background", "secrets"],
            Job => &["after", "job", "stop", "wait_secs"],
            _ => &[],
        };
        assert!(more.iter().all(|field| properties.contains_key(*field)), "{wire}");
        assert_eq!(properties.len(), required.len() + usize::from(optional.is_some()) + more.len(), "{wire}");
        if let Some((field, max, default)) = optional {
            let number = &properties[field];
            assert_eq!(number["type"], "integer");
            assert_eq!(number["minimum"], 1);
            assert_eq!(number["maximum"], max);
            assert_eq!(number["default"], default);
        }
        if name == Put {
            assert_eq!(properties["encoding"]["enum"], json!(["text", "base64"]));
        }
    }
}

#[test]
fn values_and_large_files_are_socket_only() {
    use ToolName::*;
    for tool in tools() {
        let socket_only = matches!(tool.name, SecretEnv | Upload | Download);
        assert_eq!(tool.entry == Entry::SocketOnly, socket_only, "{:?}", tool.name);
        assert_eq!(tool.entry == Entry::McpOnly, tool.desktop.is_some(), "{:?}", tool.name);
        assert_eq!(cli_tools().any(|(t, _)| t.name == tool.name), tool.entry == Entry::Both, "{:?}", tool.name);
    }
}

fn matches_snapshot(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join(name);
    if std::env::var("UPDATE_SNAPSHOTS").as_deref() == Ok("1") {
        fs::write(&path, actual).unwrap();
    }
    let hint = "Run UPDATE_SNAPSHOTS=1 cargo test -p rokan-tools-proto to update the snapshot.";
    let expected = fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}. {hint}", path.display()));
    assert_eq!(actual, expected, "{hint}");
}

#[test]
fn desktop_schemas_are_exact() {
    use ToolName::*;
    let mut shown = serde_json::Map::new();
    for tool in tools().iter().filter(|tool| tool.desktop.is_some()) {
        let looks = matches!(tool.name, Windows | Screenshot | Elements | Wait);
        assert_eq!(tool.desktop, Some(if looks { DesktopLevel::View } else { DesktopLevel::Control }));
        assert_eq!(tool.tier, if looks { Tier::ReadOnly } else { Tier::Full });
        let Value::String(name) = json!(tool.name) else { unreachable!() };
        shown.insert(name, json!({"description": tool.summary_en, "schema": tool.params_schema}));
    }
    assert_eq!(shown.len(), 14);
    matches_snapshot("desktop.json", &(serde_json::to_string_pretty(&shown).unwrap() + "\n"));
}

#[test]
fn secret_names_are_bounded_string_arrays() {
    for (name, field) in [(ToolName::SecretEnv, "names"), (ToolName::Exec, "secrets")] {
        let tool = tools().iter().find(|t| t.name == name).unwrap();
        assert_eq!(
            tool.params_schema["properties"][field],
            json!({
                "type": "array",
                "items": {"type": "string", "pattern": "^[a-z0-9][a-z0-9-]{0,62}$"},
                "minItems": 1,
                "maxItems": 16
            })
        );
    }
}

#[test]
fn skill_skips_socket_only_tools() {
    let text = skill_markdown("test");
    assert!(!text.contains("secret_env"));
    for tool in tools().iter().filter(|tool| tool.entry == Entry::SocketOnly) {
        assert!(!text.contains(tool.summary_en));
    }
    for phrase in [
        "rokan secrets",
        "rokan run <名字> -- <命令>",
        "rokan exec <主机> --secrets <名字> -- <命令>",
        "不要读 `.env`",
        "不要打印注入的变量",
        "`***`",
        "分块边界",
        "stdout_truncated",
        "stderr_truncated",
        "addressable",
    ] {
        assert!(text.contains(phrase), "{phrase}");
    }
}

#[test]
fn skill_markdown_snapshot() {
    matches_snapshot("skill.md", &skill_markdown("1.2.3"));
}

#[test]
fn reply_debug_omits_success_payload() {
    let reply = Reply::Ok(json!({"vars":[{"name":"X","value":"private-marker"}]}));
    assert!(!format!("{reply:?}").contains("private-marker"));
    assert!(!format!("{reply:#?}").contains("private-marker"));
}
