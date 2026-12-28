//! This binary owns the process logger. All peers, credentials and paths are temporary.
//! Queue exec replies, including checksums, so no command or shell script runs on the host.
//! The private tools socket returns the test variable without launching a command.
//! A forward needs a free port before bind, as in real_backend's round trip.

pub mod support;

use rokan_app::backend::{Backend, ImportSource};
use rokan_core::access::{DesktopTier, Scope, Tier};
use rokan_core::collect::manage::ManageRequest;
use rokan_core::connections::{AuthRef, SecretChange};
use rokan_core::diag;
use rokan_core::forwards::ForwardKind;
use rokan_core::platform_secrets::{Platform, SecretDraft};
use rokan_core::ssh::{CommandCapture, CommandEnd, Direction, SessionEvent, TransferRequest, TrustKind};
use rokan_ssh_testkit::{ExecAnswers, Output, ServerConfig, SftpConfig, TestServer};
use rokan_term::session::TermEvent;
use rokan_tools_proto::{Reply, Request, ToolName};
use sha2::{Digest, Sha256};
use ssh_key::{LineEnding, PrivateKey, private::Ed25519Keypair};
use std::fs;
use std::sync::Arc;
use std::time::Duration;
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UnixStream};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;
use zeroize::Zeroizing;

const USER: &str = "diag-login-7803";
const KEY_USER: &str = "diag-key-289019";
const CLIPBOARD: &str = "clipboard-741895";
const ENCODED: &str = "Y2xpcGJvYXJkLTc0MTg5NQ==";
const TITLE0: &str = "title-082711";
const TITLE2: &str = "title-291423";
const LINK: &str = "https://link-851003.invalid/";
const ENV_VALUE: &str = "environment-947601";
const SSH_CONNECTION: &str = "192.0.2.91 54219 192.0.2.92 22";
const REMOTE: &str = "remote-path-973491";
const WRONG: &str = "incorrect-973201";
const PASS: &str = "passphrase-572941";
const INPUT: &str = "input-998017";
const OUTPUT: &str = "output-511982";
const COMMAND: &str = "command-582019";
const CONTENT: &str = "contents-350916";
const FORWARD: &str = "forward-689015";

const DNS_TOKEN: &str = "SENTINEL-CLOUDFLARE-73549";
const SITE_KEY: &str = "SENTINEL-PRIVATE-8319";
const SITE_PASSWORD: &str = "SENTINEL-ACCESS-3161";
const NGINX_LINE: &str = "SENTINEL-NGINX-LINE";

#[cfg(feature = "mock")]
async fn site_activity() {
    use rokan_app::{
        app::{App, BootState, Listener, ModelId, SystemInfo},
        backend::mock::{MockBackend, MockScenario, SHOWCASE_HOSTS},
        manage::{ManageSection, ManageStatus, SiteEdit, SiteUser, site_editor},
    };
    struct Silent;
    impl Listener for Silent {
        fn changed(&self, _: ModelId) {}
        fn clipboard(&self, _: String, _: u64, _: String) {}
    }
    let mock = MockBackend::new(MockScenario::Management);
    let app = App::with_backend(mock.clone(), Arc::new(Silent), tokio::runtime::Handle::current());
    app.start(SystemInfo {
        locale: "en".into(),
        preferred_scale: 100,
    });
    until("mock ready", WAIT, || app.state().boot == BootState::Ready).await;
    app.hosts().reload().await.unwrap();
    let host = SHOWCASE_HOSTS[0];
    app.monitor().set_enabled(false).await.unwrap();
    app.sessions().connect(host.to_string());
    let model = app.manage();
    model.watch(host.to_string());
    until("host ready", WAIT, || model.state().status == ManageStatus::Available).await;
    model.select_section(ManageSection::Security);
    model.show_logins().wait().await;
    let login = model.current_logins().unwrap().recent.remove(0);
    model.set_security_sheet(None);
    assert!(model.current_logins().is_none());
    model.select_section(ManageSection::Sites);
    assert_eq!(login.user, "audit-showcase");
    assert_eq!(login.address, "2001:db8::a91");
    model.refresh(false).wait().await;
    let pane = model.sites_pane(0);
    let row = pane
        .list
        .unwrap()
        .sites
        .into_iter()
        .find(|s| s.name.as_deref() == Some("api.example.com"))
        .unwrap();
    model.select_site(&row).wait().await;
    let editor = site_editor(model.sites_pane(0).detail);
    let mut users = editor.settings().users;
    let kept = users.len();
    users.push(SiteUser {
        name: "ops".into(),
        password: Some(SITE_PASSWORD.to_string().into()),
    });
    editor.edit(SiteEdit::Users {
        names: users.iter().map(|u| u.name.clone()).collect(),
        provided: (0..users.len()).map(|i| i == kept).collect(),
    });
    model.bind_site(Some(editor.clone()));
    mock.fail_site(host, rokan_core::collect::manage::ManageError::Rejected { output: NGINX_LINE.into() });
    let work = model.save_site(editor, users);
    work.wait().await;
    assert_eq!(model.edit_result(work).failure.unwrap().output.as_deref(), Some(NGINX_LINE));
    let ticket = model.begin_upload(None);
    model.submit_upload(ticket, "chain".into(), SITE_KEY.into(), false).wait().await;
    assert!(model.upload_state().unwrap().saved.is_some());
    use rokan_app::manage::{DnsMode, IssueRequest, IssueState};
    mock.save_platform_secret(
        None,
        SecretDraft {
            name: "dns-test".into(),
            platform: Platform::Cloudflare,
            note: String::new(),
            vars: vec![("CLOUDFLARE_API_TOKEN".into(), Zeroizing::new(DNS_TOKEN.into()))],
        },
    )
    .await
    .unwrap();
    let secret = mock
        .platform_secrets()
        .await
        .unwrap()
        .into_iter()
        .find(|(s, _)| s.name == "dns-test")
        .unwrap()
        .0
        .id
        .to_string();
    model.request_certificate();
    let ticket = model.order_state().current.unwrap().ticket;
    let request = IssueRequest {
        domains: vec!["example.org".into()],
        dns: Some(DnsMode::Cloudflare {
            secret,
            variable: String::new(),
        }),
        staging: false,
        email: None,
        renew: None,
        site: None,
    };
    model.start_order(ticket, request).wait().await;
    until("DNS cleanup", WAIT, || {
        matches!(model.order_state().current.and_then(|o| o.state), Some(IssueState::Done { .. }))
    })
    .await;
    let entries = app.activity().state().entries;
    assert!(entries.len() >= 2);
    for sentinel in [DNS_TOKEN, SITE_KEY, SITE_PASSWORD, NGINX_LINE] {
        assert!(entries.iter().all(|e| !e.text.contains(sentinel) && !e.detail.contains(sentinel)));
    }
    model.unwatch();
}

#[tokio::test(flavor = "multi_thread")]
async fn logs_exclude_secrets() {
    tokio::time::timeout(Duration::from_secs(45), exercise())
        .await
        .expect("diagnostic exercise timed out");
}

async fn exercise() {
    let logs = tempfile::tempdir().unwrap();
    diag::install(logs.path(), "test").unwrap();
    diag::set_verbose(true);
    #[cfg(feature = "mock")]
    site_activity().await;
    let env = Env::new();
    let backend = env.ready().await;
    let remote = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut seed = Zeroizing::new([0; 32]);
    ssh_key::getrandom::fill(seed.as_mut()).unwrap();
    let key = PrivateKey::new(Ed25519Keypair::from_seed(&seed).into(), "temporary").unwrap();
    let encrypted = key.encrypt(&mut ssh_key::getrandom::SysRng, PASS).unwrap().to_openssh(LineEnding::LF).unwrap();
    let identity = local.path().join("identity");
    fs::write(&identity, encrypted.as_bytes()).unwrap();
    let replies = ExecAnswers::new();
    let server = TestServer::start(ServerConfig {
        authorized_keys: vec![key.public_key().clone()],
        sftp: Some(SftpConfig::new(remote.path().to_owned())),
        exec_answers: Some(replies.clone()),
        ..Default::default()
    })
    .await;
    let port = server.port();
    let password = server.exec_password().unwrap();
    let mut target = draft("test", "127.0.0.1", port, vec![AuthRef::Password]);
    target.user = USER.into();
    let wrong = create(&backend, target.clone(), secret(WRONG)).await;
    backend
        .resolve_host_key(wrong.id, wrong.revision, endpoint(port), host_key(), TrustKind::Unknown, vec![])
        .await
        .unwrap();
    assert!(backend.open_files(wrong.id, false, None).await.is_err());
    assert!(server.methods_tried().contains(&"password"));
    let profile = backend
        .save_connection(Some(wrong.id), target, Some(wrong.edit_version), secret(password), SecretChange::Keep)
        .await
        .unwrap();
    let files = backend.open_files(profile.id, false, None).await.unwrap();

    let config = write_config(
        env.home.path(),
        &format!(
            "Host key-test\n  HostName 127.0.0.1\n  Port {port}\n  User {KEY_USER}\n  IdentitiesOnly yes\n  IdentityFile {}\n",
            identity.display()
        ),
    );
    let batch = Arc::new(backend.read_import(ImportSource::SshConfig { config }).await.unwrap());
    let preview = backend.preview_import(batch.clone()).await.unwrap();
    let imported = backend.commit_import(batch, choices(&preview, Some(PASS))).await.unwrap();
    assert_eq!(imported.keys_imported.len(), 1);
    let (term, outbound, mut terminal_events) = terminal();
    let link = backend
        .open_ssh_terminal(
            imported.created[0].1,
            Uuid::from_u128(7),
            None,
            None,
            (term.clone(), outbound),
            Box::new(|_| {}),
        )
        .await
        .unwrap();
    assert!(server.signed_logins() > 0);
    let output = format!("\x1b]52;c;{ENCODED}\x07\x1b]0;{TITLE0}\x07\x1b]2;{TITLE2}\x07\x1b]8;;{LINK}\x07{OUTPUT}\x1b]8;;\x07");
    server.output(0, Output::Stdout(output.into_bytes())).await;
    until("remote output", WAIT, || screen(&term).contains(OUTPUT)).await;
    for expected in [
        TermEvent::ClipboardStore(CLIPBOARD.into()),
        TermEvent::Title(TITLE0.into()),
        TermEvent::Title(TITLE2.into()),
    ] {
        while terminal_events.recv().await.unwrap() != expected {}
    }
    let frame = term.acquire().unwrap();
    assert!(frame.links().iter().any(|link| {
        let start = link.uri_offset as usize;
        &frame.strings()[start..start + link.uri_len as usize] == LINK.as_bytes()
    }));
    assert!(term.text(INPUT));
    until("terminal input", WAIT, || {
        server.inputs().iter().any(|s| s.windows(INPUT.len()).any(|w| w == INPUT.as_bytes()))
    })
    .await;
    close(link).await;

    replies.push(b"done".to_vec());
    let (_stop, stopped) = watch::channel(false);
    let end = backend
        .run_command(profile.id, files.route(), COMMAND.into(), CommandCapture::default(), stopped)
        .await
        .unwrap();
    assert_eq!(end, CommandEnd::Exited(Some(0)));
    assert!(server.commands().iter().any(|c| c == COMMAND.as_bytes()));

    fs::write(local.path().join("source"), CONTENT).unwrap();
    for (direction, name) in [(Direction::Upload, "source"), (Direction::Download, "copy")] {
        let digest: String = Sha256::digest(CONTENT).iter().map(|b| format!("{b:02x}")).collect();
        replies.push(format!("{digest}\nROKAN-SUM ok\n"));
        let request = TransferRequest {
            id: Uuid::from_u128(if direction == Direction::Upload { 10 } else { 11 }),
            connection: profile.id,
            direction,
            local: local.path().join(name),
            remote: remote.path().join(REMOTE).display().to_string(),
            overwrite: false,
            route: Some(files.route()),
            expect: None,
        };
        let (sent, mut events) = mpsc::unbounded_channel();
        let _link = backend.start_transfer(
            request,
            false,
            Box::new(move |event| {
                let _ = sent.send(event);
            }),
        );
        finished(&mut events).await.unwrap();
    }
    assert!(fs::read(local.path().join("copy")).unwrap() == CONTENT.as_bytes());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let rule = backend
        .save_forward(None, forward_draft(profile.id, ForwardKind::Local, port, listener.local_addr().unwrap().port()))
        .await
        .unwrap();
    let forward = backend.start_forward(rule, false, Box::new(|_| {})).await.unwrap();
    let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    client.write_all(FORWARD.as_bytes()).await.unwrap();
    let (mut peer, _) = listener.accept().await.unwrap();
    let mut received = [0; FORWARD.len()];
    peer.read_exact(&mut received).await.unwrap();
    assert!(received == FORWARD.as_bytes());
    drop((client, peer));
    forward.stop().await;
    backend.derive_root(Zeroizing::new(PASS.into())).await.unwrap();
    backend.generate_key("temporary".into()).await.unwrap();
    let held = TestServer::start(ServerConfig {
        hold_exec: true,
        password: WRONG.into(),
        ..Default::default()
    })
    .await;
    let mut probe = draft("check", "127.0.0.1", held.port(), vec![AuthRef::Password]);
    probe.user = USER.into();
    let check = create(&backend, probe, secret(WRONG)).await;
    backend
        .resolve_host_key(check.id, check.revision, endpoint(held.port()), host_key(), TrustKind::Unknown, vec![])
        .await
        .unwrap();
    let (term, outbound, _events) = terminal();
    let (sent, mut events) = mpsc::unbounded_channel();
    let link = backend
        .open_ssh_terminal(
            check.id,
            Uuid::from_u128(8),
            None,
            None,
            (term, outbound),
            Box::new(move |event| {
                if let SessionEvent::Bound(line) = event {
                    let _ = sent.send(line);
                }
            }),
        )
        .await
        .unwrap();
    let line = events.recv().await.unwrap();
    assert!(backend.manage(check.id, line, ManageRequest::LogList, None).await.is_err());
    assert_eq!(held.streamlocals().len(), 1);
    let (result, ()) = tokio::join!(backend.agent_uninstall(check.id, line, None), async {
        until("held preflight", WAIT, || held.inputs().get(1).is_some_and(|s| !s.is_empty())).await;
        held.output(1, Output::Stderr(b"a\n\x1b".to_vec())).await;
        held.output(1, Output::Stderr(format!("{}overflow", "x".repeat(497)).into_bytes())).await;
        held.output(1, Output::Exit(1)).await;
        held.output(1, Output::End).await;
    });
    assert!(result.is_err());
    let (result, ()) = tokio::join!(backend.agent_uninstall(check.id, line, Some(Zeroizing::new(PASS.into()))), async {
        until("held password preflight", WAIT, || {
            held.inputs().get(2).is_some_and(|s| s.ends_with(format!("{PASS}\n").as_bytes()))
        })
        .await;
        held.output(2, Output::Stderr(PASS.as_bytes().to_vec())).await;
        held.output(2, Output::Exit(1)).await;
        held.output(2, Output::End).await;
    });
    assert!(result.is_err());
    let (link_info, ()) = tokio::join!(backend.ssh_link(check.id, line), async {
        until("SSH connection query", WAIT, || held.inputs().len() == 4).await;
        held.output(3, Output::Stdout(format!("{SSH_CONNECTION}\n").into_bytes())).await;
        held.output(3, Output::Stderr(ENV_VALUE.as_bytes().to_vec())).await;
        held.output(3, Output::Exit(0)).await;
        held.output(3, Output::End).await;
    });
    assert!(link_info.is_some());
    close(link).await;
    drop(files);
    let (words, _) = backend.recovery_words(None).await.unwrap();
    backend.lock().await.unwrap();
    let (root, _) = backend.reset_password(words.clone(), Zeroizing::new(PASS.into())).await.unwrap();
    backend.install_root(root).await.unwrap();

    backend
        .save_platform_secret(
            None,
            SecretDraft {
                name: "diagnostics".into(),
                platform: Platform::Other,
                note: String::new(),
                vars: vec![("TEST_VALUE".into(), Zeroizing::new(ENV_VALUE.into()))],
            },
        )
        .await
        .unwrap();
    let secret_id = backend.platform_secrets().await.unwrap()[0].0.id;
    let (_, token) = backend
        .create_access_key(
            "test".into(),
            Tier::ReadOnly,
            DesktopTier::None,
            Scope::Connections(vec![profile.id]),
            None,
            vec![secret_id],
        )
        .await
        .unwrap();
    backend.configure_servers(None, true).await.unwrap();
    let mut socket = UnixStream::connect(env.data.path().join("tools.sock")).await.unwrap();
    let request = Request {
        key: token.to_string(),
        tool: ToolName::SecretEnv,
        args: serde_json::json!({"names":["diagnostics"], "command":COMMAND}),
    };
    let mut bytes = Zeroizing::new(serde_json::to_vec(&request).unwrap());
    bytes.push(b'\n');
    socket.write_all(&bytes).await.unwrap();
    let mut reply = Zeroizing::new(Vec::new());
    socket.read_to_end(&mut reply).await.unwrap();
    assert!(matches!(serde_json::from_slice::<Reply>(&reply), Ok(Reply::Ok(value)) if value["vars"][0]["value"] == ENV_VALUE));
    let known = backend.log_known().unwrap();
    backend.release();
    diag::flush();

    let plain = key.to_openssh(LineEnding::LF).unwrap();
    let mut sentinels = vec![
        ("Cloudflare token", DNS_TOKEN),
        ("site key", SITE_KEY),
        ("SSH user", USER),
        ("key user", KEY_USER),
        ("login account", "audit-showcase"),
        ("login peer", "2001:db8::a91"),
        ("site password", SITE_PASSWORD),
        ("nginx output", NGINX_LINE),
        ("password", password),
        ("wrong password", WRONG),
        ("passphrase", PASS),
        ("recovery words", words.as_str()),
        ("access key", token.as_str()),
        ("environment", ENV_VALUE),
        ("SSH connection", SSH_CONNECTION),
        ("clipboard", CLIPBOARD),
        ("encoded clipboard", ENCODED),
        ("OSC 0", TITLE0),
        ("OSC 2", TITLE2),
        ("hyperlink", LINK),
        ("terminal input", INPUT),
        ("terminal output", OUTPUT),
        ("command", COMMAND),
        ("file", CONTENT),
        ("forward", FORWARD),
    ];
    for pem in [&plain, &encrypted] {
        sentinels.extend(pem.lines().filter(|s| s.len() >= 32).map(|s| ("private key", s)));
    }
    let mut modules = std::collections::HashSet::new();
    let expected = format!("stderr={:?}", format!("a\n\x1b{}", "x".repeat(497)));
    let mut diagnostics = 0;
    let mut refused = Vec::new();
    let mut exits = Vec::new();
    let mut fallback = false;
    let mut timed_handshake = false;
    let mut remote_path = false;
    let mut connected = false;
    for item in fs::read_dir(logs.path()).unwrap() {
        let text = fs::read_to_string(item.unwrap().path()).unwrap();
        for line in text.lines() {
            let mut fields = line.split_whitespace();
            let level = fields.nth(1).unwrap();
            let module = fields.next().unwrap_or("unknown");
            for (name, value) in &sentinels {
                assert!(!line.contains(value), "{name} in {module}");
            }
            for address in ["127.0.0.1", "192.0.2.91", "192.0.2.92"] {
                for (i, _) in line.match_indices(address) {
                    assert!(line[..i].ends_with("host=\"") || line[..i].ends_with("addr=\""), "address in {module}");
                    connected |= address == "127.0.0.1";
                }
            }
            if line.contains(REMOTE) {
                assert!(level == "DEBUG", "remote path in {module}");
                remote_path = true;
            }
            match module {
                "agent" => assert!(line.contains(&format!("conn={}", check.id)), "wrong connection in agent"),
                "forward" | "transfer" => assert!(line.contains(&format!("conn={}", profile.id)), "wrong connection in {module}"),
                _ => {}
            }
            assert!(!line.contains("overflow") && !line.contains('\x1b'));
            if module == "ssh.channel" && line.contains("channel refused") {
                refused.push(level.to_owned());
            }
            if module == "agent" && line.contains("exec exit=") {
                let status = line.split_whitespace().find_map(|field| field.strip_prefix("exit=")).unwrap();
                exits.push((level.to_owned(), status.parse::<u32>().unwrap()));
            }
            if module == "agent" && line.contains(&expected) && line.contains("exit=1") {
                diagnostics += 1;
            }
            if module == "keystore" {
                assert_ne!(level, "ERROR");
                fallback |= level == "WARN" && line.contains("password slot");
            }
            timed_handshake |= module == "ssh.connect" && line.contains("handshake") && line.contains("elapsed_ms=");
            modules.insert(module.to_owned());
        }
    }
    assert_eq!(diagnostics, 1);
    assert_eq!(exits, [("WARN".into(), 1), ("WARN".into(), 1), ("DEBUG".into(), 0)]);
    assert_eq!(refused, ["DEBUG"]);
    assert!(fallback);
    assert!(timed_handshake);
    assert!(connected && remote_path);
    for name in [
        "ssh.connect",
        "ssh.channel",
        "transfer",
        "forward",
        "store",
        "keystore",
        "import",
        "agent",
        "tools",
    ] {
        assert!(modules.contains(name), "missing {name}");
    }
    let out = local.path().join("export");
    diag::export(logs.path(), &out, Some(&known)).unwrap();
    let text = fs::read_to_string(out).unwrap();
    assert!(!text.contains("127.0.0.1") && !text.contains(USER) && !text.contains(KEY_USER));
}
