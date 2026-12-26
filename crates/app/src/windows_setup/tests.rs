use super::*;
use crate::app::App;
use crate::backend::Backend;
use crate::backend::mock::{MockBackend, MockScenario, method};
use crate::testing::{Recorder, agree, cover, draft, make, settle, start};
use rokan_core::connections::{ConnectionProfile, ProxyConfig};
use rokan_core::ssh::{Endpoint, ProxyKind};

const PRINT: &str = "SHA256:TlXanakcMvRniYeplmhLLJ1G0MTb9X2BEPF4izNYqkA";
const LINE: &str = "li@192.168.1.40:22 SHA256:TlXanakcMvRniYeplmhLLJ1G0MTb9X2BEPF4izNYqkA";

fn normal(text: &str) -> Option<String> {
    setup_info(text).map(|info| info.to_string())
}

#[test]
fn setup_lines_parse() {
    let (head, tail) = PRINT.split_at(20);
    let ipv6 = format!("li@[fe80::1]:22 {PRINT}");
    let domain = format!(r"OFFICE\li li@pc.lan:2222 {PRINT}");
    for (text, expected) in [
        (LINE.to_owned(), LINE),
        (domain.clone(), &domain),
        (ipv6.clone(), &ipv6),
        (format!("li@192.168.1.40 {PRINT}"), LINE),
        (format!("  \t{LINE}  \r\n"), LINE),
        (format!("\r\n{LINE}\r\nPS C:\\Windows\\system32> "), LINE),
        (
            format!("PS C:\\> & (…) -Key \"ssh-ed25519 AAAA me@mac\"\r\n正在安装 OpenSSH 服务端…\r\n\r\n已就绪。请将下面一行粘贴到 Rokan：\r\n\r\n{LINE}\r\n"),
            LINE,
        ),
        (format!("Ready. Paste the next line into Rokan:\n{LINE}"), LINE),
        (format!("Old {PRINT}\n\n{LINE}"), LINE),
        (format!("li@192.168.1.40:22 {head}\r\n{tail}\r\nPS C:\\>"), LINE),
        (format!("Ready:\r\n\r\nOFFICE\\li l\r\ni@pc.lan:2222 {PRINT}"), &domain),
        (format!("Ready:\r\n\r\nOFFICE\\li li@pc.la\r\nn:2222 \r\n{head}\r\n{tail}"), &domain),
        (format!("li@192.16\n8.1.40:22 {PRINT}"), LINE),
    ] {
        assert_eq!(normal(&text).as_deref(), Some(expected), "{text}");
    }
}

#[test]
fn broken_setup_lines_do_not() {
    let short = &PRINT[..PRINT.len() - 1];
    for text in [
        String::new(),
        PRINT.into(),
        "li@192.168.1.40".into(),
        format!("li@192.168.1.40:22 {short}"),
        format!("li@192.168.1.40:22 {short}\r\nPS C:\\>"),
        format!("{LINE}x"),
        format!("{LINE}="),
        format!("192.168.1.40:22 {PRINT}"),
        format!("li@ {PRINT}"),
        format!("@192.168.1.40:22 {PRINT}"),
        format!("li@192.168.1.40:0 {PRINT}"),
        format!("li@192.168.1.40:x {PRINT}"),
        format!("l\u{7}i@192.168.1.40:22 {PRINT}"),
        format!("Ready:\n\nli@old\nwang@192.168.1.40:22 {PRINT}"),
        format!("Address: li@192.168.1.40:22 {PRINT}"),
        format!("\n说明：li@192.168.1.40:22 {PRINT}"),
        format!(r"OFFICE\li\li@192.168.1.40:22 {PRINT}"),
        format!("li@192.168.1.40：2222 {PRINT}"),
        format!("li@１９２.168.1.40:22 {PRINT}"),
        format!("li@fe80::1:22 {PRINT}"),
        format!("li@192.168.1.40:22:22 {PRINT}"),
    ] {
        assert_eq!(normal(&text), None, "{text:?}");
    }
}

struct Env {
    app: Arc<App>,
    mock: Arc<MockBackend>,
    rec: Arc<Recorder>,
    setup: Arc<WindowsSetup>,
}

async fn env() -> Env {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    rec.reenter(&app);
    let setup = app.windows_setup();
    setup.open(None).await.unwrap();
    Env { app, mock, rec, setup }
}

impl Env {
    async fn connections(&self) -> Vec<ConnectionProfile> {
        self.mock.connections().await.unwrap()
    }

    fn error(&self) -> Option<(SetupField, String)> {
        self.setup.state().error.map(|e| (e.field, e.text))
    }

    async fn add(&self, name: &str, host: &str, user: &str) -> ConnectionProfile {
        let mut draft = ConnectionDraft {
            user: user.into(),
            ..draft(name, host, vec![AuthRef::Agent], Vec::new())
        };
        draft.options.startup = "tmux".into();
        self.mock
            .save_connection(None, draft, None, SecretChange::Keep, SecretChange::Keep)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn the_command_survives_reopening() {
    let e = env().await;
    let state = e.setup.state();
    assert!(state.open && state.install_agent && state.agent_available);
    let keys = e.mock.keys().await.unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(
        state.command,
        format!(
            r#"& ([scriptblock]::Create((irm https://dl.rokan.dev/windows.ps1))) -Key "{}" -Port 22"#,
            keys[0].public_openssh
        )
    );
    e.setup.set_info("half".into());
    e.setup.close();
    assert!(!e.setup.state().open);
    e.setup.open(None).await.unwrap();
    assert_eq!(e.setup.state(), state);
    settle(&e.app).await;

    let (again, _) = start(e.mock.clone(), "en-US").await;
    again.windows_setup().open(None).await.unwrap();
    assert_eq!(again.windows_setup().state().command, state.command);
    assert_eq!(e.mock.keys().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_used_or_deleted_key_is_replaced() {
    for deleted in [false, true] {
        let e = env().await;
        let key = e.mock.keys().await.unwrap()[0].id;
        if deleted {
            e.mock.delete_key(key).await.unwrap();
        } else {
            let other = draft("other", "other.example", vec![AuthRef::Key(key)], Vec::new());
            e.mock.save_connection(None, other, None, SecretChange::Keep, SecretChange::Keep).await.unwrap();
        }
        let before = e.setup.state().command;
        e.setup.open(None).await.unwrap();
        let command = e.setup.state().command;
        assert_ne!(command, before);
        let keys = e.mock.keys().await.unwrap();
        assert_eq!(keys.len(), if deleted { 1 } else { 2 });
        assert!(keys.iter().any(|k| k.id != key && command.contains(&k.public_openssh)));
    }
}

#[tokio::test]
async fn the_command_follows_source_and_port() {
    let e = env().await;
    e.setup.set_port("2222".into());
    for (source, end) in [
        (SetupSource::Any, "-Port 2222 -From any"),
        (SetupSource::LanTailscale, "-Port 2222 -From tailscale"),
        (SetupSource::Lan, "-Port 2222"),
    ] {
        e.setup.set_source(source);
        assert!(e.setup.state().command.ends_with(end));
    }
    e.setup.set_source(SetupSource::Any);
    e.setup.close();
    e.setup.open(None).await.unwrap();
    let state = e.setup.state();
    assert_eq!((state.source, state.port.as_str()), (SetupSource::Any, "2222"));
}

#[tokio::test]
async fn a_bad_port_keeps_the_last_command() {
    let e = env().await;
    e.setup.set_port("2222".into());
    let command = e.setup.state().command;
    for port in ["", "0", "70000", "x"] {
        e.setup.set_port(port.into());
        assert_eq!(e.setup.state().command, command);
        assert_eq!(e.error(), Some((SetupField::Port, Text::new("editor-port-invalid").render("en"))));
    }
    e.setup.set_port("22".into());
    assert_eq!(e.error(), None);
}

#[tokio::test]
async fn a_line_is_rewritten_and_names_the_computer() {
    let e = env().await;
    e.setup.set_info(format!("Ready:\r\n\r\nli@192.168.1.\r\n40:22 {PRINT}\r\n"));
    let state = e.setup.state();
    assert_eq!((state.info.as_str(), state.name.as_str()), (LINE, "192.168.1.40"));
    e.setup.set_name("office".into());
    e.setup.set_info("li@192.168.1.40\nrest".into());
    let state = e.setup.state();
    assert_eq!((state.info.as_str(), state.name.as_str()), ("li@192.168.1.40\nrest", "office"));
    assert_eq!(state.error, None);
    assert_eq!(e.setup.save(true, None).await.unwrap(), None);
    assert_eq!(e.error(), Some((SetupField::Info, Text::new("win-setup-incomplete").render("en"))));
    assert_eq!(e.mock.count(method::TEST_CONNECTION), 0);
    assert!(!format!("{:?}", e.setup.state()).contains("192.168"));
}

#[tokio::test]
async fn nothing_is_saved_when_the_trial_fails() {
    let e = env().await;
    e.setup.set_info(LINE.into());
    let command = e.setup.state().command;
    let endpoint = Endpoint {
        host: "192.168.1.40".into(),
        port: 22,
    };
    let unreachable = Text::new("win-setup-unreachable").arg("address", Arg::Str("192.168.1.40:22".into()));
    for (error, text) in [
        (
            ManagerError::Connect(ConnectError::Io {
                hop: 0,
                error: "refused".into(),
            }),
            unreachable.clone(),
        ),
        (ManagerError::Connect(ConnectError::Timeout { hop: 0 }), unreachable),
        (
            ManagerError::HostKeyUnexpected {
                connection: Uuid::nil(),
                endpoint,
            },
            Text::new("win-setup-key-mismatch"),
        ),
    ] {
        e.mock.fail_next(method::TEST_CONNECTION, BackendError::Manager(error));
        assert_eq!(e.setup.save(true, None).await.unwrap(), None);
        assert_eq!(e.error(), Some((SetupField::Connection, text.render("en"))));
        assert!(e.connections().await.is_empty());
        assert_eq!(e.setup.state().busy, None);
    }
    e.setup.open(None).await.unwrap();
    assert_eq!(e.setup.state().command, command);
}

#[tokio::test]
async fn saving_only_does_not_connect() {
    let e = env().await;
    let key = e.mock.keys().await.unwrap()[0].id;
    e.setup.set_source(SetupSource::Any);
    e.setup.set_info(LINE.into());
    e.setup.set_name("office-pc".into());
    let id = e.setup.save(false, None).await.unwrap().unwrap();
    assert_eq!(e.mock.count(method::TEST_CONNECTION), 0);
    let [saved] = &e.connections().await[..] else { panic!("one connection") };
    assert_eq!((saved.id.to_string(), saved.name.as_str()), (id, "office-pc"));
    assert_eq!((saved.user.as_str(), saved.host.as_str(), saved.port), ("li", "192.168.1.40", 22));
    assert_eq!(saved.auth, [AuthRef::Key(key)]);
    assert_eq!((saved.options.host_key.as_deref(), saved.options.install_agent), (Some(PRINT), true));
    assert_eq!(e.mock.keys().await.unwrap()[0].name, "office-pc");
    let state = e.setup.state();
    assert_eq!((state.open, state.source, state.info.as_str()), (false, SetupSource::Lan, ""));
    assert_eq!(e.app.hosts().names().len(), 1);
    e.setup.open(None).await.unwrap();
    assert_eq!(e.mock.keys().await.unwrap().len(), 2);
}

#[tokio::test]
async fn saving_and_connecting_tries_the_same_details_first() {
    let e = env().await;
    e.mock.set_windows_agent(false);
    e.setup.set_info(LINE.into());
    let gate = e.mock.gate(method::TEST_CONNECTION, 1);
    let saving = tokio::spawn({
        let setup = e.setup.clone();
        async move { setup.save(true, None).await.unwrap() }
    });
    gate.entered().await;
    let state = e.setup.state();
    assert_eq!(state.busy, Some(Text::new("win-setup-connecting").render("en")));
    e.setup.set_name("too late".into());
    assert_eq!(e.setup.state(), state);
    assert_eq!(e.setup.save(false, None).await.unwrap(), None);
    let trial = e.mock.last_trial().unwrap().draft;
    assert_eq!(trial.options.host_key.as_deref(), Some(PRINT));
    gate.release();
    assert!(saving.await.unwrap().is_some());
    let saved = &e.connections().await[0];
    assert_eq!((saved.name.as_str(), saved.options.install_agent), ("192.168.1.40", false));
    assert!(e.rec.changed().contains(&ModelId::WindowsSetup));
}

#[tokio::test]
async fn closing_cancels_the_trial() {
    let e = env().await;
    e.setup.set_info(LINE.into());
    let gate = e.mock.gate(method::TEST_CONNECTION, 1);
    let saving = tokio::spawn({
        let setup = e.setup.clone();
        async move { setup.save(true, None).await.unwrap() }
    });
    gate.entered().await;
    e.setup.close();
    assert_eq!(saving.await.unwrap(), None);
    gate.release();
    settle(&e.app).await;
    assert!(e.connections().await.is_empty());
    assert!(!e.setup.state().open);
}

#[tokio::test]
async fn locking_closes_and_clears() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    app.set_password(None, "pw".into()).await.unwrap();
    let setup = app.windows_setup();
    setup.open(None).await.unwrap();
    let command = setup.state().command;
    setup.set_info(LINE.into());
    app.lock().await;
    let state = setup.state();
    assert_eq!(
        (state.open, state.info.as_str(), state.name.as_str(), state.command.as_str()),
        (false, "", "", "")
    );
    assert!(setup.open(None).await.is_err());
    app.unlock("pw".into()).await;
    setup.open(None).await.unwrap();
    assert_eq!(setup.state().command, command);
    assert_eq!(mock.keys().await.unwrap().len(), 1);
}

#[tokio::test]
async fn locking_ends_a_running_trial() {
    let e = env().await;
    e.app.set_password(None, "pw".into()).await.unwrap();
    e.setup.set_info(LINE.into());
    let gate = e.mock.gate(method::TEST_CONNECTION, 1);
    let saving = tokio::spawn({
        let setup = e.setup.clone();
        async move { setup.save(true, None).await.unwrap() }
    });
    gate.entered().await;
    e.app.lock().await;
    assert_eq!(saving.await.unwrap(), None);
    gate.release();
    let state = e.setup.state();
    assert_eq!((state.open, state.busy, state.error, state.info.as_str()), (false, None, None, ""));
    e.app.unlock("pw".into()).await;
    settle(&e.app).await;
    assert!(e.connections().await.is_empty());
}

#[tokio::test]
async fn the_same_computer_updates_its_connection() {
    let e = env().await;
    let old = e.add("old", "PC.lan", "Li").await;
    let group = e.mock.create_group(None, "office".into()).await.unwrap().id;
    e.setup.open(Some(group.to_string())).await.unwrap();
    e.setup.set_info(format!("li@pc.LAN:22 {PRINT}"));
    e.setup.set_name("new".into());
    e.setup.set_install_agent(false);
    assert_eq!(e.setup.save(true, None).await.unwrap(), Some(old.id.to_string()));
    assert_eq!(e.mock.last_trial().unwrap().saved, Some((old.id, old.edit_version)));
    let [saved] = &e.connections().await[..] else { panic!("one connection") };
    assert_eq!((saved.name.as_str(), saved.user.as_str(), saved.group), ("new", "Li", Some(group)));
    assert_eq!((saved.options.startup.as_str(), saved.options.install_agent), ("tmux", false));
    assert_eq!(saved.options.host_key.as_deref(), Some(PRINT));
    assert!(matches!(saved.auth[..], [AuthRef::Key(_)]));
}

#[tokio::test]
async fn a_routed_connection_or_another_port_is_left_alone() {
    let e = env().await;
    let jump = e.add("jump", "jump.lan", "li").await;
    let mut routed = draft_of(&e.add("inner", "pc.lan", "li").await);
    let proxied = ConnectionDraft {
        name: "proxied".into(),
        proxy: Some(ProxyConfig {
            kind: ProxyKind::Socks5,
            host: "proxy.lan".into(),
            port: 1080,
            user: None,
        }),
        ..routed.clone()
    };
    let ported = ConnectionDraft {
        name: "ported".into(),
        port: 2222,
        ..routed.clone()
    };
    routed.jump = vec![jump.id];
    let inner = e
        .connections()
        .await
        .iter()
        .find(|p| p.name == "inner")
        .map(|p| (p.id, p.edit_version))
        .unwrap();
    for (id, draft) in [(Some(inner), routed), (None, proxied), (None, ported)] {
        let (id, version) = id.unzip();
        e.mock
            .save_connection(id, draft, version, SecretChange::Keep, SecretChange::Keep)
            .await
            .unwrap();
    }
    let before = e.connections().await;
    e.app.hosts().reload().await.unwrap();
    e.setup.set_info(format!("li@pc.lan:22 {PRINT}"));
    let first = e.setup.save(false, None).await.unwrap().unwrap();
    let after = e.connections().await;
    assert_eq!((after.len(), &after[..before.len()]), (before.len() + 1, &before[..]));
    e.setup.open(None).await.unwrap();
    e.setup.set_info(format!("li@pc.lan:22 {PRINT}"));
    assert_eq!(e.setup.save(false, None).await.unwrap(), Some(first), "the direct one is updated");
}

#[tokio::test]
async fn a_group_that_a_key_covers_is_not_filled_unasked() {
    let e = env().await;
    let group = e.mock.create_group(None, "ops".into()).await.unwrap().id;
    cover(&e.mock, "Codex", group).await;
    e.setup.set_info(LINE.into());
    e.setup.set_group(Some(group.to_string()));
    for connect in [false, true] {
        assert!(matches!(e.setup.save(connect, None).await, Err(AppError::Unapproved { .. })));
        assert!(e.connections().await.is_empty());
        assert_eq!((e.setup.state().error, e.mock.count(method::TEST_CONNECTION)), (None, 0));
    }
    let saved = e.setup.save(true, agree(&e.app, group).await).await.unwrap();
    assert_eq!(e.connections().await[0].group, Some(group));
    e.setup.open(None).await.unwrap();
    e.setup.set_info(LINE.into());
    e.setup.set_group(Some(group.to_string()));
    assert_eq!(e.setup.save(false, None).await.unwrap(), saved, "it is in the group already");
}
