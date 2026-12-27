//! What the system menu of the Linux tray says. It is compared before it is sent, so nothing goes out while nothing
//! changes. The counts take a full snapshot, which a reading of the monitor alone does not need.
use super::pins::{caption, sample};
use crate::bridge::{Models, Store};
use gpui_kit::App;
use rokan_app::{
    app::ModelId,
    i18n::{label_count, t},
    pins::{PinMetric, PinState},
    tray::{TrayCounts, TrayIcon},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Action {
    Open,
    Lock,
    Quit,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Row {
    Separator,
    Text(String),
    Item { action: Action, label: String, enabled: bool },
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Menu {
    pub icon: TrayIcon,
    pub light: bool,
    pub title: String,
    pub rows: Vec<Row>,
    counts: TrayCounts,
    busy: bool,
}

impl Menu {
    pub fn new(store: &Store, light: bool, cx: &App) -> Self {
        let tray = store.core().tray().state();
        Self::build(store, tray.icon, tray.counts, tray.busy, light, cx)
    }

    /// The menu after `models` changed, if that makes another one.
    pub fn next(&self, store: &Store, models: &Models, light: bool, cx: &App) -> Option<Self> {
        use ModelId::*;
        let counted = models
            .0
            .iter()
            .any(|m| matches!(m, App | Settings | Sessions | Forwards | Transfers | Batch | Tunnels | Documents | Pins));
        let tray = store.core().tray();
        let icon = super::icon_update(store, models).or_else(|| counted.then(|| tray.icon()))?;
        let (counts, busy) = if counted {
            let state = tray.state();
            (state.counts, state.busy)
        } else {
            (self.counts, self.busy)
        };
        Some(Self::build(store, icon, counts, busy, light, cx)).filter(|next| next != self)
    }

    fn build(store: &Store, icon: TrayIcon, mut counts: TrayCounts, mut busy: bool, light: bool, cx: &App) -> Self {
        if icon == TrayIcon::Locked {
            (counts, busy) = Default::default()
        }
        let item = |action, key: &str, enabled| Row::Item {
            action,
            label: t(key),
            enabled,
        };
        let mut rows = vec![item(Action::Open, "ui-tray-open", true), Row::Separator];
        if icon != TrayIcon::Locked {
            let running: Vec<_> = [
                ("tray-ssh-count", counts.ssh),
                ("tray-local-count", counts.local),
                ("tray-batches-count", counts.batches),
                ("tray-forwards-count", counts.forwards),
                ("tray-transfers-count", counts.transfers),
                ("tray-tunnels-count", counts.tunnels),
            ]
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .map(|(key, n)| Row::Text(label_count(key.into(), n)))
            .collect();
            if !busy {
                rows.push(Row::Text(t("ui-tray-idle")))
            }
            // Pinned hosts have their own lines, and open files keep the app busy without a count.
            if !busy || !running.is_empty() {
                rows.extend(running);
                rows.push(Row::Separator)
            }
            let usage = &store.features.monitor.read(cx).usage;
            for pin in &store.pins.rows {
                let usage = usage.get(&pin.connection).filter(|_| pin.state == PinState::Live);
                let samples = [PinMetric::Cpu, PinMetric::Memory].map(|m| (m, sample(m, usage).0));
                rows.push(Row::Text(caption(pin.name.clone(), pin.state, samples)))
            }
            if !store.pins.rows.is_empty() {
                rows.push(Row::Separator)
            }
            rows.push(item(Action::Lock, "ui-action-lock", store.boot().lock.password));
        }
        rows.push(item(Action::Quit, "ui-tray-quit", true));
        let title = t(super::label(icon));
        Self {
            icon,
            light,
            title,
            rows,
            counts,
            busy,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{loaded_hosts, wait_until};
    use futures::executor::block_on;
    use gpui_kit::TestAppContext;
    use rokan_app::{
        backend::mock::{MockScenario, SHOWCASE_HOSTS},
        format::percent,
    };

    #[gpui_kit::test]
    fn menu_lists_work_and_pinned_hosts_until_it_locks(cx: &mut TestAppContext) {
        let store = loaded_hosts(cx, MockScenario::Showcase);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let menu = |cx: &mut TestAppContext| store.read_with(cx, |s, cx| Menu::new(s, true, cx));
        let item = |action, key: &str, enabled| Row::Item {
            action,
            label: t(key),
            enabled,
        };
        let text = |key: &str, n| Row::Text(label_count(key.into(), n));
        let mut rows = vec![item(Action::Open, "ui-tray-open", true), Row::Separator];
        let end = [
            Row::Separator,
            item(Action::Lock, "ui-action-lock", false),
            item(Action::Quit, "ui-tray-quit", true),
        ];
        assert_eq!(menu(cx).rows, [&rows[..], &[Row::Text(t("ui-tray-idle"))], &end].concat());
        block_on(crate::shot::seed_pins(&core, 3)).unwrap();
        wait_until(cx, |cx| store.read_with(cx, |s, cx| s.pins.rows.len() == 3 && crate::tray::readings(s, cx, 3)));
        let pins = store.read_with(cx, |s, cx| {
            let usage = &s.features.monitor.read(cx).usage;
            let line = |name: &str, id: &String| {
                let of = |n: Option<u16>| percent(n.unwrap());
                Row::Text(format!(
                    "{name} · {} {} · {} {}",
                    t("ui-monitor-cpu"),
                    of(usage[id].cpu),
                    t("ui-monitor-memory"),
                    of(usage[id].memory)
                ))
            };
            s.pins.rows.iter().map(|pin| line(&pin.name, &pin.connection)).collect::<Vec<_>>()
        });
        rows.extend(pins);
        rows.extend(end);
        assert_eq!(menu(cx).rows, rows, "pinned hosts count as work");

        core.sessions().open_local();
        core.sessions().open_local();
        core.sessions().connect(SHOWCASE_HOSTS[0].to_string());
        wait_until(cx, |_| core.tray().state().counts.ssh == 1);
        let busy = menu(cx);
        assert_eq!(busy.rows[2..5], [text("tray-ssh-count", 1), text("tray-local-count", 2), Row::Separator]);

        block_on(core.set_password(None, "temporary-password".into())).unwrap();
        wait_until(cx, |cx| menu(cx).rows.contains(&item(Action::Lock, "ui-action-lock", true)));
        block_on(core.lock());
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().lock.locked));
        let locked = menu(cx);
        assert_eq!(locked.title, t("ui-tray-label-locked"));
        assert_eq!(
            locked.rows,
            [
                item(Action::Open, "ui-tray-open", true),
                Row::Separator,
                item(Action::Quit, "ui-tray-quit", true)
            ]
        );
        core.shutdown()
    }

    #[gpui_kit::test]
    fn a_batch_is_listed_instead_of_no_activity(cx: &mut TestAppContext) {
        let store = loaded_hosts(cx, MockScenario::Showcase);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let first = store.read_with(cx, |s, cx| Menu::new(s, true, cx));
        let batches = core.batches();
        let hosts = [0, 4].map(|n| SHOWCASE_HOSTS[n].to_string()).into();
        batches.start(batches.request(hosts, "sudo apt update".into()).unwrap()).unwrap();
        let models = Models([ModelId::Batch].into_iter().collect());
        let menu = store.read_with(cx, |s, cx| first.next(s, &models, true, cx)).unwrap();
        assert_eq!(menu.rows[2..4], [Row::Text(label_count("tray-batches-count".into(), 1)), Row::Separator]);
        core.shutdown()
    }

    #[gpui_kit::test]
    fn a_menu_that_stays_the_same_is_not_sent(cx: &mut TestAppContext) {
        let store = loaded_hosts(cx, MockScenario::Populated { connections: 3, groups: 1 });
        let core = store.read_with(cx, |s, _| s.core().clone());
        let first = store.read_with(cx, |s, cx| Menu::new(s, true, cx));
        let next = |models: &[ModelId], cx: &mut TestAppContext| {
            let models = Models(models.iter().copied().collect());
            store.read_with(cx, |s, cx| first.next(s, &models, true, cx))
        };
        for models in [&[ModelId::Tray][..], &[ModelId::Sessions, ModelId::Tray], &[ModelId::App], &[ModelId::Files]] {
            assert_eq!(next(models, cx), None, "{models:?}");
        }
        core.sessions().open_local();
        wait_until(cx, |_| core.tray().state().counts.local == 1);
        let before = core.tray().mock_snapshot_count();
        assert_eq!(next(&[ModelId::Monitor, ModelId::Tray], cx), None);
        assert_eq!(core.tray().mock_snapshot_count(), before);
        let changed = next(&[ModelId::Sessions], cx).unwrap();
        assert!(changed.rows.contains(&Row::Text(label_count("tray-local-count".into(), 1))));
        core.shutdown()
    }
}
