//! The states of the boards on the hosts of the mock scenes. A page connects its hosts, opens the forwards of the firewall
//! page of `prod-web-01` (`prod-db-01` for the side of the target) and goes on from there as a user would.
//!
//! The hint of a tunnel that does not come up shows after 60 seconds of real time, so its page is not drawn in a test;
//! `tests.rs` draws that state from a changed form.
//!
//! The port has the focus and takes no text from the model then, so a scene fills the fields itself.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
use gpui_kit::{AsyncWindowContext, size};
use rokan_app::{
    app::{App as Core, AppPage},
    backend::mock::MockTunnelScene as Scene,
    manage::{ManageSection, ManageStatus},
    monitor::MonitorAgentState,
};
use std::time::Duration;

const WEB: &str = "prod-web-01";
const DB: &str = "prod-db-01";
const NAS: &str = "nas-home";
const OTHER: &str = "prod-web-02";

fn scene(page: ShotPage) -> Scene {
    use ShotPage::*;
    match page {
        TunnelFormStanding => Scene::Standing,
        TunnelFormWireguardStanding => Scene::WireGuardStanding,
        TunnelConfirmWaiting | TunnelConfirmSlow => Scene::Slow,
        TunnelConfirmFailed => Scene::Failing,
        TunnelConfirmInstalling => Scene::Installing,
        TunnelConfirmInstallFailed => Scene::Locked,
        TunnelList | TunnelListWireguard | TunnelStatesUninstall => Scene::WireGuard,
        TunnelStatesConnecting => Scene::Connecting,
        TunnelStatesUnreachable => Scene::Unreachable,
        TunnelStatesDiffers | TunnelStatesReapply => Scene::Differs,
        TunnelStatesService => Scene::NoService,
        TunnelStatesLimit => Scene::Limit,
        TunnelStatesOrphaned => Scene::Orphaned,
        TunnelStatesWireguardUnreachable => Scene::WireGuardUnreachable,
        TunnelStatesWireguardDown => Scene::WireGuardDown,
        TunnelStatesWireguardDiffers => Scene::WireGuardDiffers,
        TunnelStatesWireguardForwardless => Scene::WireGuardForwardless,
        page if page.name().starts_with("tunnel-form") || page.name().starts_with("tunnel-confirm") => Scene::Fresh,
        _ => Scene::List,
    }
}

fn shown_on(page: ShotPage) -> &'static str {
    if matches!(page, ShotPage::TunnelStatesTarget | ShotPage::TunnelStatesOrphaned) {
        DB
    } else {
        WEB
    }
}

fn leads_to(page: ShotPage) -> &'static str {
    use ShotPage::*;
    match page {
        TunnelFormUdp
        | TunnelFormPlain
        | TunnelFormWireguard
        | TunnelFormWireguardStanding
        | TunnelConfirmWireguard
        | TunnelConfirmInstalling
        | TunnelConfirmInstallFailed => OTHER,
        TunnelFormPrivate | TunnelConfirmReverse => NAS,
        TunnelFormOffline => "test-api-01",
        TunnelFormAbsent => "test-worker-01",
        TunnelFormOutdated => "pi-lab",
        _ => DB,
    }
}

struct Stage {
    page: ShotPage,
    shell: Entity<Shell>,
    store: Entity<Store>,
    core: Arc<Core>,
    tunnels: Arc<Tunnels>,
}

type Played = Result<(), String>;

impl Stage {
    fn id(&self, name: &str) -> String {
        let rows = self.core.hosts().rows(0, 100).rows;
        rows.into_iter().find(|row| row.name == name).unwrap().id
    }

    async fn until(&self, what: &str, cx: &mut AsyncWindowContext, held: impl Fn(&mut Window, &mut App) -> bool) -> Played {
        for _ in 0..9000 {
            if cx.update(&held).map_err(|error| error.to_string())? {
                return Ok(());
            }
            cx.background_executor().timer(Duration::from_millis(10)).await
        }
        Err(format!("timed out waiting for {what}"))
    }

    fn does(&self, cx: &mut AsyncWindowContext, act: impl FnOnce(&mut Window, &mut App)) -> Played {
        cx.update(act).map_err(|error| error.to_string())
    }

    fn dialog(&self, cx: &App) -> Option<Entity<dialog::Dialog>> {
        self.shell.read(cx).sheet.clone()?.downcast().ok()
    }

    fn edit(&self, changes: Vec<TunnelChange>, cx: &mut AsyncWindowContext) -> Played {
        self.does(cx, |w, cx| {
            if let Some(dialog) = self.dialog(cx) {
                dialog.update(cx, |dialog, cx| {
                    changes.into_iter().for_each(|change| dialog.edit(change, w, cx));
                    let form = dialog.shown.clone();
                    let texts = [&form.port, &form.source, &form.address, &form.to_port];
                    for (input, text) in dialog.inputs.iter().zip(texts) {
                        ui::fill_input(input, text.clone(), w, cx)
                    }
                })
            }
        })
    }

    async fn stage(&self, what: &str, cx: &mut AsyncWindowContext, held: fn(&TunnelStage) -> bool) -> Played {
        self.until(what, cx, |_, _| self.tunnels.form().is_some_and(|form| held(&form.stage))).await
    }

    async fn play(&self, cx: &mut AsyncWindowContext) -> Played {
        use ShotPage::*;
        let page = self.page;
        if !self.core.mock_tunnels(scene(page)).await {
            return Err("mock tunnels failed".into());
        }
        let form = page.name().starts_with("tunnel-form") || page.name().starts_with("tunnel-confirm");
        let hosts = match page {
            TunnelFormOffline => vec![WEB],
            TunnelStatesPart => vec![WEB, NAS],
            _ if form => vec![WEB, leads_to(page)],
            _ => vec![WEB, DB, NAS, OTHER],
        };
        hosts.iter().for_each(|name| {
            self.core.sessions().connect(self.id(name));
        });
        let connection = self.id(shown_on(page));
        self.until("the management page", cx, |_, cx| {
            let there = self.store.read(cx).boot().page == AppPage::Manage;
            if !there {
                self.core.navigate(AppPage::Manage)
            }
            there
        })
        .await?;
        let manage = cx
            .update(|_, cx| self.store.read(cx).features.manage.clone())
            .map_err(|error| error.to_string())?;
        self.does(cx, |_, cx| manage.update(cx, |m, cx| m.jump(connection.clone(), ManageSection::Firewall, cx)))?;
        self.until("the firewall", cx, |_, cx| {
            let m = manage.read(cx);
            m.snapshot.connection == connection && m.section() == ManageSection::Firewall && m.snapshot.status == ManageStatus::Available && m.model.settled()
        })
        .await?;
        self.core.manage().show_forwards(true);
        if form {
            self.form(connection, cx).await
        } else {
            self.list(connection, cx).await
        }
    }

    async fn form(&self, connection: String, cx: &mut AsyncWindowContext) -> Played {
        use ShotPage::*;
        use TunnelChange::*;
        let page = self.page;
        self.does(cx, |w, cx| open(&self.store, connection, w, cx))?;
        self.until("the dialog", cx, |_, cx| self.dialog(cx).is_some()).await?;
        let text = |text: &str| text.to_owned();
        if page == TunnelFormAddress {
            return self.edit(
                vec![
                    Target { target: TunnelTarget::Address },
                    Address { text: text("10.0.3.8") },
                    ToPort { text: text("22") },
                    Port { text: text("2201") },
                ],
                cx,
            );
        }
        let to = leads_to(page);
        let target = [Target { target: TunnelTarget::Host }, Host { connection: self.id(to) }];
        self.edit(target.into(), cx)?;
        let lacks = match page {
            TunnelFormOffline => Some(TunnelAction::Connect),
            TunnelFormAbsent => Some(TunnelAction::InstallAgent),
            TunnelFormOutdated => Some(TunnelAction::UpdateAgent),
            _ => None,
        };
        self.until("the target", cx, |_, _| {
            let Some(form) = self.tunnels.form() else { return false };
            match lacks {
                Some(_) => form.missing.and_then(|missing| missing.action) == lacks,
                None => !form.services.is_empty(),
            }
        })
        .await?;
        let service = |address: Option<&str>, port| Service {
            address: address.map(str::to_owned),
            port,
        };
        let postgres = || service(Some("127.0.0.1"), 5432);
        let changes = match page {
            TunnelFormUdp => vec![Protocol { udp: true }, Port { text: text("5353") }, service(Some("127.0.0.53"), 53)],
            TunnelFormPlain => vec![Port { text: text("8081") }, service(None, 8080), Via { via: TunnelVia::Plain }],
            TunnelFormWireguard | TunnelFormWireguardStanding | TunnelConfirmWireguard | TunnelConfirmInstalling | TunnelConfirmInstallFailed => {
                vec![Port { text: text("8081") }, service(None, 8080), Via { via: TunnelVia::WireGuard }]
            }
            TunnelFormPrivate | TunnelConfirmReverse => vec![Port { text: text("5001") }, service(None, 5000)],
            TunnelFormErrors => vec![Port { text: text("443") }, Source { text: text("10.0.0.0/33") }, postgres()],
            TunnelFormOffline | TunnelFormAbsent | TunnelFormOutdated => vec![Port { text: text("5432") }],
            _ => vec![Port { text: text("5432") }, Source { text: text("10.0.0.0/8") }, postgres()],
        };
        self.edit(changes, cx)?;
        match page {
            TunnelFormService => return self.menu("tunnel-service", cx).await,
            TunnelFormWay => return self.menu("tunnel-way", cx).await,
            page if page.name().starts_with("tunnel-form") => return Ok(()),
            _ => {}
        }
        self.until("a complete form", cx, |_, _| self.tunnels.form().is_some_and(|form| form.can_continue))
            .await?;
        self.tunnels.next();
        self.stage("the confirmation", cx, |stage| matches!(stage, TunnelStage::Confirm { .. })).await?;
        if matches!(page, TunnelConfirm | TunnelConfirmReverse | TunnelConfirmWireguard) {
            return Ok(());
        }
        if page == TunnelConfirmRunning {
            self.core.mock_hold("reachable".into());
        }
        self.tunnels.start();
        self.stage(
            page.name(),
            cx,
            match page {
                TunnelConfirmRunning => |stage| matches!(stage, TunnelStage::Running { steps, .. } if steps.iter().any(|step| step.deadline.is_some())),
                TunnelConfirmWaiting => |stage| matches!(stage, TunnelStage::Running { steps, .. } if steps[3].detail.is_some()),
                TunnelConfirmInstalling => |stage| matches!(stage, TunnelStage::Running { steps, .. } if steps[1].detail.is_some()),
                TunnelConfirmSlow => |stage| matches!(stage, TunnelStage::Running { slow: Some(_), .. }),
                TunnelConfirmFailed | TunnelConfirmInstallFailed => |stage| matches!(stage, TunnelStage::Failed { .. }),
                _ => |stage| matches!(stage, TunnelStage::Done { .. }),
            },
        )
        .await
    }

    async fn menu(&self, id: &'static str, cx: &mut AsyncWindowContext) -> Played {
        let menu = Rc::<ui::MenuSample>::default();
        self.does(cx, |_, cx| {
            if let Some(dialog) = self.dialog(cx) {
                dialog.update(cx, |dialog, cx| {
                    dialog.menu_sample = Some((id, menu.clone()));
                    cx.notify()
                })
            }
        })?;
        self.until("the menu", cx, |_, _| menu.ready.get()).await
    }

    async fn list(&self, connection: String, cx: &mut AsyncWindowContext) -> Played {
        use ShotPage::*;
        let page = self.page;
        let view = || self.tunnels.forwards(connection.clone());
        let row = |to: &str| view().rows.into_iter().find(|row| row.target == to);
        let to = match page {
            TunnelListFirewall => "10.0.3.8",
            TunnelStatesUnreachable => NAS,
            TunnelStatesDiffers
            | TunnelStatesReapply
            | TunnelListWireguard
            | TunnelStatesWireguardUnreachable
            | TunnelStatesWireguardDown
            | TunnelStatesWireguardDiffers
            | TunnelStatesWireguardForwardless => OTHER,
            _ => DB,
        };
        if shown_on(page) == DB {
            return self
                .until("the forwards from other hosts", cx, |_, _| {
                    let view = view();
                    !view.incoming.is_empty() && (page != TunnelStatesOrphaned || !view.banners.is_empty())
                })
                .await;
        }
        let stated = matches!(
            page,
            TunnelStatesConnecting
                | TunnelStatesUnreachable
                | TunnelStatesDiffers
                | TunnelStatesReapply
                | TunnelStatesService
                | TunnelStatesWireguardUnreachable
                | TunnelStatesWireguardDown
                | TunnelStatesWireguardDiffers
                | TunnelStatesWireguardForwardless
        );
        self.until("the forwards", cx, |_, _| row(to).is_some_and(|row| row.state.is_some() == stated))
            .await?;
        let picked = row(to).unwrap();
        let (store, viewed) = (&self.store, &connection);
        let ask = |button: Option<HostForwardButton>| {
            let action = button.ok_or("no button")?.action;
            Ok::<_, String>(move |w: &mut Window, cx: &mut App| act(store, viewed.clone(), action, w, cx))
        };
        match page {
            TunnelStatesUninstall => {
                let monitor = self.core.monitor();
                let web = self.id(WEB);
                self.until("the agent", cx, |_, _| {
                    monitor.agent(web.clone()).is_some_and(|agent| agent.state == MonitorAgentState::Running)
                })
                .await?;
                self.does(cx, |w, cx| crate::monitor::confirm_uninstall(web.clone(), w, cx))?;
                self.until("the question", cx, |_, cx| self.shell.read(cx).sheet.is_some()).await
            }
            TunnelStatesDelete | TunnelStatesPart => {
                self.does(cx, ask(picked.delete)?)?;
                self.stage("the question", cx, |stage| matches!(stage, TunnelStage::Question { .. })).await
            }
            _ => {
                self.core.manage().select_forward(Some(picked.key));
                self.until("the inspector", cx, |_, _| view().detail.is_some()).await?;
                if page != TunnelStatesReapply {
                    return Ok(());
                }
                self.does(cx, ask(view().detail.unwrap().banner.and_then(|banner| banner.button))?)?;
                self.stage("the confirmation", cx, |stage| matches!(stage, TunnelStage::Confirm { .. })).await
            }
        }
    }
}

pub(crate) fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    if page == ShotPage::TunnelFormNarrow {
        w.resize(size(px(960.), px(600.)))
    }
    let store = shell.read(cx).store.clone();
    let core = store.read(cx).core().clone();
    let motion = store.read(cx).theme().motion;
    let stage = Stage {
        page,
        shell,
        tunnels: core.tunnels(),
        store,
        core,
    };
    w.spawn(cx, async move |cx| match stage.play(cx).await {
        Ok(()) => {
            let _ = cx.update(|w, _| {
                w.refresh();
                page.after_transition(motion, w)
            });
        }
        Err(error) => eprintln!("SHOT {}: {error}", page.name()),
    })
    .detach()
}

#[cfg(test)]
crate::shot::shot_tests!(tunnel_shots:
    TunnelForm("tunnel-preview"),
    TunnelFormService("form-dialog"),
    TunnelFormWay("form-dialog"),
    TunnelFormErrors("field-error"),
    TunnelFormUdp("tunnel-preview"),
    TunnelFormPrivate("tunnel-preview"),
    TunnelFormPlain("tunnel-preview"),
    TunnelFormWireguard("tunnel-note"),
    TunnelFormStanding("tunnel-preview"),
    TunnelFormWireguardStanding("tunnel-preview"),
    TunnelFormOffline("form-dialog"),
    TunnelFormAbsent("form-dialog"),
    TunnelFormOutdated("form-dialog"),
    TunnelFormAddress("form-dialog"),
    TunnelFormNarrow("form-dialog"),
    TunnelConfirm("fact-value"),
    TunnelConfirmReverse("fact-below"),
    TunnelConfirmWireguard("fact-value"),
    TunnelConfirmRunning("step-time"),
    TunnelConfirmWaiting("step-detail"),
    TunnelConfirmInstalling("step-detail"),
    TunnelConfirmFailed("form-dialog"),
    TunnelConfirmInstallFailed("command-preview"),
    TunnelConfirmDone("tunnel-preview"),
    TunnelList("forward-title"),
    TunnelListFirewall("forward-title"),
    TunnelListWireguard("forward-title"),
    TunnelStatesConnecting("forward-state"),
    TunnelStatesUnreachable("forward-state"),
    TunnelStatesDiffers("forward-state"),
    TunnelStatesService("forward-state"),
    TunnelStatesLimit("forward-title"),
    TunnelStatesWireguardUnreachable("forward-state"),
    TunnelStatesWireguardDown("forward-state"),
    TunnelStatesWireguardDiffers("forward-state"),
    TunnelStatesWireguardForwardless("forward-state"),
    TunnelStatesTarget("forward-incoming"),
    TunnelStatesOrphaned("forward-incoming"),
    TunnelStatesReapply("fact-value"),
    TunnelStatesDelete("tunnel-box"),
    TunnelStatesPart("confirm-dialog"),
    TunnelStatesUninstall("agent-keep-0"),
);

#[cfg(test)]
fn tunnel_shots(cx: &mut gpui_kit::TestAppContext, page: ShotPage, area: &'static str) {
    use crate::shell::tests::{open, shutdown};
    let (root, shell, cx) = open(cx, rokan_app::backend::mock::MockScenario::Overview);
    let core = root.read_with(cx, |s, _| s.core().clone());
    let language = rokan_app::i18n::LanguageChoice::Tag { tag: "zh-Hans".into() };
    futures::executor::block_on(core.settings().set_language(language)).unwrap();
    if page == ShotPage::TunnelFormNarrow {
        cx.simulate_resize(size(px(960.), px(600.)));
    }
    cx.update(|w, cx| crate::shot::prepare(page, shell.clone(), w, cx));
    crate::shot::wait_ready(cx);
    assert!(cx.debug_bounds(area).is_some(), "{area}");
    if let Some(form) = core.tunnels().form().filter(|form| form.stage == TunnelStage::Form) {
        let dialog = shell.read_with(cx, |s, _| s.sheet.clone().unwrap().downcast::<dialog::Dialog>().ok().unwrap());
        let port = dialog.read_with(cx, |dialog, cx| ui::input_value(&dialog.inputs[0], cx).to_string());
        assert_eq!((port, form.missing.and_then(|missing| missing.failure)), (form.port, None));
    }
    core.mock_release("reachable".into());
    shutdown(&root, cx)
}
