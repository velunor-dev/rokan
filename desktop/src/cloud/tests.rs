use super::*;
use crate::{
    bridge::draw,
    shell::tests::{open, shutdown},
    shot::ShotPage::*,
};
use gpui_kit::{TestAppContext, test::TestWindowExt};
use rokan_app::backend::mock::MockScenario;
#[test]
fn parse_args_accepts_callback_url() {
    let url = "rokan://auth?code=test&state=fixture";
    let args = crate::parse_args([url.to_owned()].into_iter()).unwrap();
    assert_eq!(args.callback.as_deref(), Some(url));
    assert!(crate::parse_args([url.into(), "--smoke".into()].into_iter()).is_err());
}
fn check_alert(cx: &mut gpui_kit::VisualTestContext, width: f32) {
    draw(cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    draw(cx);
    let bounds = cx.debug_bounds("compact-dialog").unwrap();
    assert_eq!(bounds.size.width, px(width));
    assert!(cx.update(|w, _| w.find_all(gpui_kit::SharedString::from(t("ui-close"))).is_empty()));
}

#[gpui_kit::test]
fn account_states_render(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    for (page, id) in [
        (AccountSignedOut, "cloud-login"),
        (AccountSignedIn, "cloud-now"),
        (AccountStates, "cloud-retry"),
        (CloudRestore, "cloud-submit"),
    ] {
        cx.update(|w, cx| shot::prepare(page, shell.clone(), w, cx));
        draw(cx);
        if page == CloudRestore {
            check_alert(cx, 520.);
        } else {
            let card = cx.debug_bounds("cloud-account-card").unwrap();
            assert!(card.size.height <= px(72.), "{card:?}");
        }
        if matches!(page, AccountStates | AccountSignedIn) {
            cx.update(|w, _| {
                let first = w.find(("cloud-restore", 2usize)).bounds();
                let last = w.find(("cloud-restore", 6usize)).bounds();
                assert_eq!(last.top() - first.top(), px(4. * 56.));
                assert!(last.bottom() <= w.viewport_size().height, "{last:?}");
            });
        }
        if page == AccountStates {
            assert!(cx.debug_bounds(id).is_some());
            let banner = cx.debug_bounds("cloud-status").unwrap();
            assert_eq!(banner.top() - cx.debug_bounds("cloud-account-card").unwrap().bottom(), px(24.));
            assert!(banner.size.height <= px(72.), "{banner:?}");
        } else {
            cx.update(|w, _| {
                w.find(id);
            });
        }
    }
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn only_a_valid_account_offers_its_actions(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    let plan = rokan_app::app::restore_plan(true, false, false, false);
    for expired in [false, true] {
        for page in [AccountSignedIn, CloudRestore] {
            cx.update(|w, cx| shot::prepare(page, shell.clone(), w, cx));
            store.update(cx, |s, cx| {
                s.features.cloud.update(cx, |c, cx| {
                    c.snapshot.expired = expired;
                    c.snapshot.auto = false;
                    c.snapshot = preview_cloud(c.snapshot.clone());
                    cx.notify()
                })
            });
            draw(cx);
            cx.update(|w, _| {
                let shown = |id: &'static str| !w.find_all(id).is_empty();
                if page == CloudRestore {
                    assert_eq!(shown("cloud-switch"), !expired);
                    assert_eq!(w.find_all(("cloud-choice", 0usize)).is_empty(), expired);
                    let label = t(if expired { "ui-cloud-sign-in-again" } else { "ui-continue" });
                    assert_eq!(w.find("cloud-submit").label(), Some(label.as_str()));
                } else {
                    assert_eq!(shown("cloud-relogin"), expired);
                    assert!(shown("cloud-signout"));
                    for id in ["cloud-now", "cloud-add-device"] {
                        assert_eq!(shown(id), !expired, "{id}");
                    }
                }
            });
        }
        store.read_with(cx, |s, cx| {
            let notes: Vec<_> = cloud_restore::notice(s, &plan, cx).collect();
            assert_eq!(notes.contains(&t("ui-cloud-restart-account")), !expired);
        });
    }
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn add_device_qr_and_countdown(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    cx.update(|w, cx| shot::prepare(AddDevice, shell, w, cx));
    check_alert(cx, 520.);
    let qr = cx.debug_bounds("cloud-qr").unwrap();
    assert_eq!(qr.size, gpui_kit::size(px(124.), px(124.)));
    cx.update(|w, _| {
        w.find("cloud-copy");
        assert_eq!(w.find("cloud-submit").bounds().size.height, px(25.));
    });
    shutdown(&store, cx);
}
#[gpui_kit::test]
fn cloud_restore_words_code_and_scan(cx: &mut TestAppContext) {
    let png = crate::ui::qr::Qr::new(shot::CODE).unwrap().png();
    assert_eq!(cloud_restore::decode(png, cx.update(|cx| cx.svg_renderer())).as_deref(), Some(shot::CODE));
}
#[gpui_kit::test]
fn recovery_reminder_flow(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    cx.update(|w, cx| shot::prepare(RecoveryReminder, shell.clone(), w, cx));
    check_alert(cx, 448.);
    cx.update(|w, cx| w.click("reminder-show", cx));
    draw(cx);
    assert!(shell.read_with(cx, |s, cx| s.settings.read(cx).security_open(cx)));
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn hidden_lock_clears_cloud_forms(cx: &mut TestAppContext) {
    let (store, _, cx) = open(cx, MockScenario::Showcase);
    let core = store.read_with(cx, |s, _| s.core().clone());
    futures::executor::block_on(core.set_password(None, "temporary-password".into())).unwrap();
    store.update(cx, |s, cx| s.features.cloud.update(cx, |c, _| c.snapshot.sheet = Some(CloudSheet::AddDevice)));
    let forms = cx.update(|w, cx| {
        ["reminder", "pair", "login", "cloud-selection"].map(|key| {
            let f = cx.new(|cx| new_form(key, store.clone(), w, cx));
            f.update(cx, |f, cx| {
                ui::fill_input(&f.password, "fixture", w, cx);
                f.login = Some(1);
                f.paired(device_pairing(shot::CODE.into(), 0, now() + 60), shot::CODE);
                f.copy(Some(key.into()), cx);
                f.tick(cx);
            });
            f
        })
    });
    assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()).as_deref(), Some("cloud-selection"));
    crate::bridge::lock_hidden(&store, cx);
    for f in forms {
        f.read_with(cx, |f, cx| {
            assert!(ui::input_value(&f.password, cx).is_empty());
            assert!(f.login.is_none() && f.choice.is_none() && f.timer.is_none());
            assert!(f.pairing.is_none() && f.qr.is_none() && f.copy.is_none());
        })
    }
    assert!(cx.read_from_clipboard().and_then(|item| item.text()).is_none());
    shutdown(&store, cx)
}
fn live_login(cx: &mut TestAppContext) -> (Entity<Store>, &mut gpui_kit::VisualTestContext) {
    let (store, _, cx) = open(cx, MockScenario::Showcase);
    store.read_with(cx, |s, _| s.core().cloud()).open_sheet(CloudSheet::Login, false);
    crate::bridge::wait_until(cx, |cx| {
        store.read_with(cx, |s, cx| s.features.cloud.read(cx).snapshot.login_expires_at.is_some())
    });
    draw(cx);
    (store, cx)
}
fn copied(cx: &mut gpui_kit::VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}
#[gpui_kit::test]
fn copied_login_link_clears_when_sheet_closes(cx: &mut TestAppContext) {
    let (store, cx) = live_login(cx);
    let failed = |cx: &mut gpui_kit::VisualTestContext| cx.debug_bounds("cloud-error").is_some();
    ui::clipboard::BUSY.set(1);
    cx.update(|w, cx| w.click("cloud-copy-link", cx));
    draw(cx);
    assert_eq!(copied(cx), None);
    assert!(failed(cx));
    cx.update(|w, cx| w.click("cloud-copy-link", cx));
    draw(cx);
    assert!(copied(cx).is_some_and(|url| url.contains("state=")));
    assert!(!failed(cx));
    cx.update(|w, cx| w.click("cloud-cancel", cx));
    crate::bridge::wait_until(cx, |cx| store.read_with(cx, |s, cx| s.features.cloud.read(cx).snapshot.sheet.is_none()));
    draw(cx);
    assert_eq!(copied(cx), None);
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn copied_login_link_clears_at_expiry_while_hidden(cx: &mut TestAppContext) {
    let (store, cx) = live_login(cx);
    cx.update(|w, cx| w.click("cloud-copy-link", cx));
    assert!(copied(cx).is_some());
    cx.simulate_visibility_change(gpui_kit::WindowVisibility::Hidden);
    let expiry = store.read_with(cx, |s, cx| s.features.cloud.read(cx).snapshot.login_expires_at.unwrap());
    cx.executor().advance_clock(Duration::from_secs(expiry - now() + 1));
    assert_eq!(copied(cx), None);
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn backup_cloud_close_on_lock(cx: &mut TestAppContext) {
    use crate::bridge::wait_until;
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    let core = store.read_with(cx, |s, _| s.core().clone());
    futures::executor::block_on(core.set_password(None, "temporary-password".into())).unwrap();
    cx.update(|w, cx| {
        shell.update(cx, |s, cx| {
            s.show(Some(rokan_app::app::AppPage::Settings), w, cx);
            s.settings.update(cx, |v, cx| v.select("settings-backup", cx))
        })
    });
    draw(cx);
    cx.update(|w, cx| w.click("security-backup-export", cx));
    draw(cx);
    assert!(shell.read_with(cx, |s, _| s.sheet.is_some()));
    core.cloud().open_sheet(CloudSheet::Login, false);
    wait_until(cx, |cx| store.read_with(cx, |s, cx| s.features.cloud.read(cx).snapshot.sheet.is_some()));
    draw(cx);
    crate::bridge::lock_hidden(&store, cx);
    wait_until(cx, |cx| {
        shell.read_with(cx, |s, cx| {
            s.sheet.is_none() && s.store.read(cx).boot().lock.locked && s.store.read(cx).features.cloud.read(cx).snapshot.sheet.is_none()
        })
    });
    draw(cx);
    cx.update(|w, _| assert!(w.find_all("cloud-submit").is_empty()));
    shutdown(&store, cx);
}

#[cfg(debug_assertions)]
#[gpui_kit::test]
fn login_opens_browser_and_accepts_callback(cx: &mut TestAppContext) {
    use crate::bridge::wait_until;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };
    const TEST: &str = "cloud::tests::login_opens_browser_and_accepts_callback";
    if std::env::var("ROKAN_LOGIN_FIXTURE").as_deref() != Ok(TEST) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let backup = rokan_app::backend::mock::mock_backup(true).bytes;
            for stream in listener.incoming().take(4) {
                let mut stream = stream.unwrap();
                let mut r = BufReader::new(&stream);
                let mut line = String::new();
                r.read_line(&mut line).unwrap();

                let body: &[u8] = match line.split_whitespace().nth(1).unwrap() {
                    "/api/auth/desktop/token" => br#"{"token":"fixture"}"#,
                    "/api/me" => br#"{"spaces":[{"kind":"personal","id":"p"}],"id":"A","created":"2026-01-01T00:00:00Z","email":"test@example.com"}"#,
                    "/api/spaces/p/backups" => b"[]",
                    "/api/spaces/p/backups/other" => &backup,
                    _ => break,
                };
                let mut len = 0;
                loop {
                    line.clear();
                    if r.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = value.trim().parse().unwrap()
                    }
                }
                r.read_exact(&mut vec![0; len]).unwrap();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(body).unwrap();
            }
        });
        assert!(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST])
                .env("ROKAN_CLOUD_URL", url)
                .env("ROKAN_LOGIN_FIXTURE", TEST)
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    let (store, _, cx) = open(cx, MockScenario::Showcase);
    let core = store.read_with(cx, |s, _| s.core().clone());
    let model = core.cloud();
    crate::os::open::FAIL_BROWSER.set(true);
    model.open_sheet(CloudSheet::Login, false);
    wait_until(cx, |cx| store.read_with(cx, |s, cx| s.features.cloud.read(cx).snapshot.sheet.is_some()));
    draw(cx);
    wait_until(cx, |cx| cx.opened_url().is_some() || model.snapshot().problem.is_some());
    assert_eq!(model.snapshot().problem, Some(t("ui-cloud-open-failed")));
    crate::os::open::FAIL_BROWSER.set(false);
    draw(cx);
    cx.update(|w, cx| w.click("cloud-submit", cx));
    wait_until(cx, |cx| cx.opened_url().is_some());
    assert!(model.snapshot().problem.is_none());
    let url = cx.opened_url().unwrap();
    assert!(url.starts_with("http://127.0.0.1:"));
    let state = url.split("state=").nth(1).unwrap().split('&').next().unwrap();
    let args = vec![format!("rokan://auth?code=unique&state={state}")];
    let req = callback(args.clone(), &model).unwrap();
    assert!(callback(args, &model).is_none());
    futures::executor::block_on(req.wait()).unwrap();
    wait_until(cx, |cx| {
        store.read_with(cx, |s, cx| s.features.cloud.read(cx).snapshot.signed_in.as_deref() == Some("test@example.com"))
    });
    wait_until(cx, |_| !model.snapshot().working);
    core.inspect_cloud(CloudBackup {
        id: "other".into(),
        device: "Fixture".into(),
        created: now(),
        size: 1024,
        needs_old_words: true,
    });
    wait_until(cx, |cx| {
        store.read_with(cx, |s, _| matches!(s.restore.step, Some(rokan_app::app::RestoreStep::Words)))
    });
    draw(cx);
    cx.update(|w, cx| w.click(("restore-method", 1usize), cx));
    draw(cx);
    cx.update(|w, _| {
        w.find("restore-scan");
    });
    let ticket = core.begin_scan().unwrap();
    cx.update(|w, cx| w.click(("restore-method", 0usize), cx));
    assert!(!core.finish_scan(ticket, Some(shot::CODE.into())));
    let r = core.restore_state();
    core.submit_restore(r.presentation, None, Some(rokan_app::backend::mock::mock_backup(true).words));
    wait_until(cx, |cx| store.read_with(cx, |s, _| s.restore.preview.is_some()));
    draw(cx);
    cx.update(|w, cx| w.click("restore-submit", cx));
    draw(cx);
    cx.update(|w, _| {
        w.find("dialog-cancel");
    });
    core.close_restore();
    shutdown(&store, cx)
}
