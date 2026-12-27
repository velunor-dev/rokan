//! NoticePoster.swift consumes edit alerts before the completed batch. TerminalPage::sync
//! already reports watched sessions to Rust. Keep processing model events while hidden.
//! The core opens the target of a latency alert and its panel; the dock of the panel has to win its place here, and the
//! editing of the widgets, which hides the targets, ends.
//! Toast delivery is synchronous on the GPUI thread, with a fresh lock check before Show.
use crate::bridge::Models;
use rokan_app::{
    app::{App as Core, CloudNoticeChange, Delivery, ModelId, MonitorRoute, NoticeSource, SystemNotice},
    i18n::t,
};
use std::sync::Arc;

const LOCKED: &str = "rokan-locked";
const CLOUD: &str = "rokan-cloud-backup";
#[cfg(test)]
const BATCH: &str = "transfers-done";

const SOURCES: [(ModelId, Option<NoticeSource>); 7] = [
    (ModelId::Sessions, Some(NoticeSource::Session)),
    (ModelId::Transfers, Some(NoticeSource::Transfer)),
    (ModelId::Transfers, Some(NoticeSource::Batch)),
    (ModelId::CertAlerts, Some(NoticeSource::Cert)),
    (ModelId::Monitor, Some(NoticeSource::Monitor)),
    (ModelId::Costs, Some(NoticeSource::Cost)),
    (ModelId::Cloud, None),
];

pub(crate) trait Center {
    fn show(&mut self, notice: SystemNotice);
    fn remove(&mut self, id: &str);
    fn clear(&mut self) -> Vec<String>;
    fn sent(&self) -> Vec<String>;
    fn save(&self, sent: &[String]);
}

#[derive(Debug, PartialEq)]
enum Route {
    Ignore,
    Raise,
    Account,
    Session,
    Latency,
    Transfers,
    Certificates(String),
    Costs,
}

impl Route {
    fn open(self, w: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
        use rokan_app::{app::AppPage, manage::ManageSection};
        let Some(root) = crate::sheet::root(w, cx) else { return };
        let latency = self == Route::Latency;
        let page = match self {
            Route::Ignore => return,
            Route::Raise => None,
            Route::Account => {
                root.read(cx).settings.clone().update(cx, |s, cx| s.select("settings-account", cx));
                Some(AppPage::Settings)
            }
            Route::Session | Route::Latency => Some(AppPage::Terminal),
            Route::Transfers => Some(AppPage::Transfers),
            Route::Costs => Some(AppPage::Costs),
            Route::Certificates(host) => {
                root.read(cx)
                    .store
                    .read(cx)
                    .features
                    .manage
                    .clone()
                    .update(cx, |m, cx| m.jump(host, ManageSection::Certs, cx));
                Some(AppPage::Manage)
            }
        };
        crate::shell::raise(page, w, cx);
        if matches!(page, Some(AppPage::Terminal | AppPage::Costs))
            && let Some(dock) = root.read(cx).dock().cloned()
            && dock.read(cx).maximized
        {
            dock.update(cx, |d, cx| {
                d.maximized = false;
                d.focus.focus(w, cx);
                cx.notify()
            });
        }
        if latency {
            let monitor = root.read(cx).store.read(cx).features.monitor.clone();
            monitor.update(cx, |m, cx| {
                m.editing = false;
                cx.notify()
            });
            let area = root.read(cx).terminal_area.clone();
            area.update(cx, |d, cx| d.make_room("monitor", cx))
        }
    }
}

struct Poster<C> {
    core: Arc<Core>,
    center: C,
    epoch: u64,
    locked: bool,
    sent: Vec<String>,
}

impl<C: Center> Poster<C> {
    fn new(core: Arc<Core>, center: C) -> Self {
        Self {
            #[allow(clippy::disallowed_methods)]
            epoch: core.lock_epoch(),
            locked: core.state().lock.locked,
            sent: center.sent(),
            core,
            center,
        }
    }

    fn post(&mut self, notice: SystemNotice) {
        let hidden = self.core.submit_notice(notice.id.clone(), notice.serial);
        match self.core.notice_delivery(notice.id.clone(), notice.serial, hidden) {
            Delivery::Skip => (),
            Delivery::Show => self.center.show(notice),
            Delivery::Placeholder => self.center.show(SystemNotice {
                id: LOCKED.into(),
                serial: 0,
                title: t("ui-notice-locked-title"),
                subtitle: String::new(),
                body: t("ui-notice-locked-body"),
            }),
        }
    }

    fn withdraw(&mut self, ids: Vec<String>) {
        for id in &ids {
            self.center.remove(id);
        }
        if self.core.withdraw_notices(ids) {
            self.center.remove(LOCKED);
        }
    }

    fn clear(&mut self) {
        self.core.clear_notices();
        self.center.clear();
    }

    fn update(&mut self, models: &Models, transfers_shown: bool) {
        #[allow(clippy::disallowed_methods)]
        let epoch = self.core.lock_epoch();
        if self.epoch != epoch || models.0.contains(&ModelId::App) {
            let locked = self.core.state().lock.locked;
            if !self.locked && (locked || epoch != self.epoch) {
                self.core.withdraw_notices(self.center.clear());
            }
            if self.locked && !locked {
                self.center.remove(LOCKED);
            }
            self.epoch = epoch;
            self.locked = locked;
        }
        for (model, source) in SOURCES {
            if !models.0.contains(&model) {
                continue;
            }
            if let Some(source) = source {
                let shown = source == NoticeSource::Batch && transfers_shown && !self.locked;
                let diff = self.core.notice_diff(source, shown);
                for notice in diff.post {
                    self.post(notice)
                }
                if !diff.withdraw.is_empty() {
                    self.withdraw(diff.withdraw);
                }
            } else {
                match self.core.cloud_notice(self.sent.clone()) {
                    CloudNoticeChange::Keep => (),
                    CloudNoticeChange::Clear { withdraw } => {
                        if !self.sent.is_empty() {
                            self.sent.clear();
                            self.center.save(&self.sent);
                        }
                        if withdraw {
                            self.withdraw(vec![CLOUD.into()])
                        }
                    }
                    CloudNoticeChange::Post { code, notice } => {
                        self.sent.push(code);
                        self.center.save(&self.sent);
                        self.post(notice);
                    }
                }
            }
        }
    }

    fn route(&mut self, id: &str) -> Route {
        use rokan_app::app::NoticeRoute;
        match self.core.notice_route(id.into()) {
            NoticeRoute::Raise => return Route::Raise,
            NoticeRoute::Account => {
                self.withdraw(vec![id.into()]);
                return Route::Account;
            }
            NoticeRoute::Batch => {
                self.withdraw(vec![id.into()]);
                return Route::Transfers;
            }
            NoticeRoute::Transfer => return Route::Transfers,
            NoticeRoute::Session => {
                self.core.sessions().focus(id.into());
                return Route::Session;
            }
            NoticeRoute::Certificates { connection } => return Route::Certificates(connection),
            NoticeRoute::Cost => return Route::Costs,
            NoticeRoute::Monitor => {}
        }
        match self.core.open_monitor_notice(id.into()) {
            MonitorRoute::Unknown => Route::Ignore,
            MonitorRoute::Raise => Route::Raise,
            _ if id.starts_with("latency-") => Route::Latency,
            MonitorRoute::Terminal { .. } | MonitorRoute::Connect { .. } => Route::Session,
        }
    }
}
#[cfg(not(target_os = "macos"))]
pub(crate) use native::{clear, install};

#[cfg(not(target_os = "macos"))]
mod native {
    use super::*;
    #[cfg(target_os = "linux")]
    use crate::os::notifications::Toasts;
    #[cfg(windows)]
    use crate::os::toast::Toasts;
    use crate::{bridge::Store, main_window};
    use futures::{StreamExt as _, channel::mpsc};
    use gpui_kit::{App, Entity};
    use rokan_app::app::AppPage;

    impl gpui_kit::Global for Poster<Toasts> {}

    pub(crate) fn clear(cx: &mut App) {
        if cx.try_global::<Poster<Toasts>>().is_some() {
            cx.global_mut::<Poster<Toasts>>().clear();
        }
    }

    pub(crate) fn install(store: &Entity<Store>, cx: &mut App) {
        let (tx, mut rx) = mpsc::unbounded();
        #[cfg(windows)]
        let toasts = Toasts::new(tx);
        #[cfg(target_os = "linux")]
        let toasts = Toasts::new(tx, cx);
        let mut poster = Poster::new(store.read(cx).core().clone(), toasts);
        poster.clear();
        cx.set_global(poster);
        let update = move |store: Entity<Store>, models: &Models, cx: &mut App| {
            let shown = models.0.contains(&ModelId::Transfers)
                && store.read(cx).boot().page == AppPage::Transfers
                && main_window::current(cx).is_some_and(|main| main.update(cx, |_, w, _| w.is_window_active() && w.visibility().is_visible()).unwrap_or(false));
            cx.global_mut::<Poster<Toasts>>().update(models, shown);
        };
        update(store.clone(), &Models(SOURCES.map(|(model, _)| model).into()), cx);
        cx.subscribe(store, update).detach();
        cx.spawn(async move |cx| {
            while let Some(id) = rx.next().await {
                cx.update(|cx| main_window::with(cx, move |w, cx| cx.global_mut::<Poster<Toasts>>().route(&id).open(w, cx)));
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::wait_until,
        shell::tests::shutdown,
        terminal::page::tests::{fixture, ready},
    };
    use futures::executor::block_on;
    use gpui_kit::TestAppContext;

    #[derive(Default)]
    struct Fake(Vec<SystemNotice>);
    impl Center for Fake {
        fn show(&mut self, n: SystemNotice) {
            self.0.push(n)
        }
        fn remove(&mut self, id: &str) {
            self.0.retain(|n| n.id != id)
        }
        fn clear(&mut self) -> Vec<String> {
            self.0.drain(..).map(|n| n.id).collect()
        }
        fn sent(&self) -> Vec<String> {
            vec![]
        }
        fn save(&self, _: &[String]) {}
    }
    fn notice(id: &str) -> SystemNotice {
        SystemNotice {
            id: id.into(),
            serial: 1,
            title: "host".into(),
            subtitle: "user".into(),
            body: "private".into(),
        }
    }

    #[test]
    fn notice_poster_mirrors_mac_sources() {
        use NoticeSource::*;
        assert_eq!(
            SOURCES,
            [
                (ModelId::Sessions, Some(Session)),
                (ModelId::Transfers, Some(Transfer)),
                (ModelId::Transfers, Some(Batch)),
                (ModelId::CertAlerts, Some(Cert)),
                (ModelId::Monitor, Some(Monitor)),
                (ModelId::Costs, Some(Cost)),
                (ModelId::Cloud, None)
            ]
        );
    }

    #[gpui_kit::test]
    fn foreground_suppresses_session_notices(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let id = core.sessions().open_local();
        ready(&page, &id, cx);
        let mut poster = Poster::new(core.clone(), Fake::default());
        let models = Models([ModelId::Sessions].into());
        assert!(core.mock_feed(id.clone(), vec![7]));
        poster.update(&models, false);
        assert!(poster.center.0.is_empty());
        let other = core.sessions().open_local();
        ready(&page, &other, cx);
        assert!(core.mock_feed(id.clone(), vec![7]));
        wait_until(cx, |_| {
            poster.update(&models, false);
            !poster.center.0.is_empty()
        });
        assert_eq!(poster.center.0.len(), 1);
        assert_eq!(poster.center.0[0].id, id);
        assert_eq!(poster.center.0[0].serial, 1);
        core.sessions().focus(id);
        wait_until(cx, |_| {
            poster.update(&models, false);
            poster.center.0.is_empty()
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn locked_delivers_placeholder_and_withdraws_on_lock(cx: &mut TestAppContext) {
        let (store, _, core, cx) = fixture(cx);
        block_on(core.set_password(None, "temporary-password".into())).unwrap();
        let mut poster = Poster::new(core.clone(), Fake::default());
        poster.post(notice("host"));
        assert_eq!(poster.center.0, [notice("host")]);
        crate::bridge::lock_hidden(&store, cx);
        poster.update(&Models([ModelId::App].into()), false);
        assert!(poster.center.0.is_empty() && !core.has_notices());
        poster.post(notice("another"));
        assert!(
            poster
                .center
                .0
                .iter()
                .all(|n| n.id == LOCKED && n.title == t("ui-notice-locked-title") && n.subtitle.is_empty() && n.body == t("ui-notice-locked-body"))
        );
        assert!(!poster.center.0.is_empty());
        assert_eq!(poster.route(CLOUD), Route::Raise);
        poster.withdraw(vec!["another".into()]);
        assert!(poster.center.0.is_empty());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn click_routes_like_mac_open_notice(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let id = core.sessions().open_local();
        ready(&page, &id, cx);
        let mut poster = Poster::new(core.clone(), Fake::default());
        use rokan_app::{app::AppPage, backend::mock::SHOWCASE_HOSTS, manage::ManageSection};
        let other = core.sessions().open_local();
        ready(&page, &other, cx);
        for (key, route, expected) in [
            (CLOUD, Route::Account, AppPage::Settings),
            (&*id, Route::Session, AppPage::Terminal),
            (BATCH, Route::Transfers, AppPage::Transfers),
            ("cert-expired", Route::Raise, AppPage::Transfers),
            ("cpu-expired", Route::Raise, AppPage::Transfers),
            ("unknown", Route::Ignore, AppPage::Transfers),
            ("cost-due", Route::Costs, AppPage::Costs),
        ] {
            let actual = poster.route(key);
            assert_eq!(actual, route);
            cx.update(|w, cx| actual.open(w, cx));
            assert_eq!(core.state().page, expected);
        }
        assert_eq!(core.sessions().state().focused, Some(id));
        let dock = cx.update(|w, cx| crate::sheet::root(w, cx).unwrap().read(cx).dock().unwrap().clone());
        dock.update(cx, |dock, _| dock.maximized = true);
        core.navigate(AppPage::Overview);
        let route = poster.route("cost-due");
        cx.update(|w, cx| route.open(w, cx));
        assert!(!dock.read_with(cx, |dock, _| dock.maximized), "the table is not covered");
        let host = SHOWCASE_HOSTS[0].to_string();
        cx.update(|w, cx| Route::Certificates(host.clone()).open(w, cx));
        assert_eq!(core.state().page, AppPage::Manage);
        wait_until(cx, |cx| {
            store.read_with(cx, |s, cx| {
                let m = s.features.manage.read(cx);
                m.section() == ManageSection::Certs && m.snapshot.connection == host
            })
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_latency_alert_shows_the_monitor_in_its_dock(cx: &mut TestAppContext) {
        use gpui_kit::{px, size};
        use rokan_app::{
            app::AppPage,
            backend::mock::{MockLatencyScene, MockScenario},
            layout::{Dock, LayoutEdit, PanelSlot},
        };
        let (store, _, cx) = crate::shell::tests::open(cx, MockScenario::Overview);
        cx.update(|w, _| w.activate_window());
        cx.simulate_resize(size(px(1100.), px(900.)));
        let core = store.read_with(cx, |s, _| s.core().clone());
        assert!(block_on(core.mock_latency(MockLatencyScene::Alerts)));
        let rows = core.hosts().rows(0, 100).rows;
        core.sessions().connect(rows.into_iter().find(|row| row.name == "prod-web-01").unwrap().id);
        let mut alert = None;
        wait_until(cx, |_| {
            let alerts = core.monitor().summary().alerts;
            alert = alerts.into_iter().map(|alert| alert.id).find(|id| id.starts_with("latency-"));
            alert.is_some()
        });
        let monitor = store.read_with(cx, |s, _| s.features.monitor.clone());
        let mut poster = Poster::new(core.clone(), Fake::default());
        let shown = |cx: &mut gpui_kit::VisualTestContext| {
            crate::shot::finish_frames(cx);
            (cx.debug_bounds("monitor-panel").is_some(), monitor.read_with(cx, |m, _| m.editing))
        };
        let mut open = |id: &str, cx: &mut gpui_kit::VisualTestContext| {
            let route = poster.route(id);
            cx.update(|w, cx| route.open(w, cx));
            for _ in 0..2 {
                crate::shot::finish_frames(cx)
            }
            shown(cx)
        };
        let session = core.sessions().state().sessions[0].id.clone();
        for dock in [Dock::Trailing, Dock::Leading, Dock::Bottom] {
            let slot = PanelSlot {
                id: "monitor".into(),
                dock: Dock::Trailing,
            };
            for edit in [
                LayoutEdit::Move { panel: "monitor".into(), dock },
                LayoutEdit::Activate { panel: "monitor".into() },
                LayoutEdit::Toggle { dock },
            ] {
                block_on(core.settings().edit_layout("terminal".into(), vec![slot.clone()], edit).wait()).unwrap();
            }
            monitor.update(cx, |m, _| m.editing = true);
            assert_eq!(open(&session, cx), (false, true), "{dock:?}");
            assert_eq!(open("latency-expired", cx), (false, true), "{dock:?}");
            core.navigate(AppPage::Overview);
            open(alert.as_ref().unwrap(), cx);
            crate::bridge::poll_until(|| shown(cx) == (true, false));
            assert_eq!(core.state().page, AppPage::Terminal);
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn quit_clears_notices(cx: &mut TestAppContext) {
        let (store, _, core, cx) = fixture(cx);
        let mut poster = Poster::new(core.clone(), Fake::default());
        poster.post(notice("active"));
        poster.clear();
        assert!(!core.has_notices() && poster.center.0.is_empty());
        shutdown(&store, cx);
    }
}
