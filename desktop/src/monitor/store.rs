//! Mirrors RokanKit/MonitorStore.swift. A keyed claim lives only while its dock view is mounted.
//! A missed usage version returns the whole publication, which replaces every row.
use crate::bridge::{Pulse, Store};
use gpui_kit::{App, Context, Entity, Window, prelude::*};
use rokan_app::{app::App as Core, monitor::*, sessions::SessionTarget};
use std::{collections::HashMap, sync::Arc};

pub struct MonitorStore {
    pub(super) settings: Arc<rokan_app::settings::SettingsModel>,
    pub(super) widgets: crate::settings::PickStatus,
    pub(crate) editing: bool,
    pub(super) expanded: std::collections::HashSet<String>,
    pub(super) error: Option<(String, String)>,
    pub local: String,
    pub summary: MonitorSummary,
    pub usage: HashMap<String, HostUsage>,
    version: Option<u64>,
    pub host: Option<HostMonitor>,
    pub tier: MonitorTier,
    pub points: Vec<MonitorPoint>,
    pub(super) cursor: Option<u64>,
    pub network: MonitorAxis,
    pub io: MonitorAxis,
    pub seeded: bool,
}

pub fn new(core: Arc<Core>, pulse: Entity<Pulse>, cx: &mut App) -> Entity<MonitorStore> {
    let model = core.monitor();
    cx.new(|cx| {
        let mut store = MonitorStore {
            settings: core.settings(),
            widgets: Default::default(),
            editing: false,
            expanded: Default::default(),
            error: None,
            local: model.local_id(),
            summary: model.summary(),
            usage: HashMap::new(),
            version: None,
            host: None,
            tier: MonitorTier::Live,
            points: vec![],
            cursor: None,
            network: model.axis(0),
            io: model.axis(0),
            seeded: false,
        };
        store.refresh(&model);
        cx.observe(&pulse, move |s: &mut MonitorStore, _, cx| {
            if s.refresh(&model) {
                cx.notify()
            }
        })
        .detach();
        store
    })
}

pub(super) fn merge(points: &mut Vec<MonitorPoint>, delta: MonitorDelta, drop_front: u32) {
    if delta.reset {
        *points = delta.points
    } else {
        points.drain(..drop_front as usize);
        points.extend(delta.points);
    }
}

impl MonitorStore {
    fn refresh(&mut self, model: &Monitor) -> bool {
        let summary = model.summary();
        let mut changed = self.summary != summary;
        if self.summary.dock != summary.dock || !summary.enabled {
            self.expanded.clear();
        }
        self.summary = summary;
        if self.version != Some(self.summary.usage_version) {
            self.refresh_usage(model);
            changed = true;
        }
        if !self.summary.enabled || self.summary.dock.is_none() {
            self.host = None;
            self.points.clear();
            self.cursor = None;
            self.seeded = false;
            return changed;
        }
        let d = model.detail(MonitorSlot::Dock, self.cursor);
        let samples = d.delta.reset || !d.delta.points.is_empty() || d.drop_front > 0;
        changed |= samples || self.host != d.host || self.tier != d.tier;
        self.host = d.host;
        self.tier = d.tier;
        self.cursor = Some(d.delta.cursor);
        if samples {
            self.seeded &= !d.delta.reset;
            merge(&mut self.points, d.delta, d.drop_front);
            if self.seeded {
                self.points.drain(..self.points.len().saturating_sub(monitor_live_seconds() as usize));
                self.seed_axes(model);
            } else {
                self.network = d.network;
                self.io = d.io;
            }
        }
        changed
    }

    fn refresh_usage(&mut self, model: &Monitor) {
        let delta = model.usage_since(self.version);
        if delta.reset {
            self.usage.clear();
        }
        for id in delta.removed {
            self.usage.remove(&id);
        }
        for u in delta.changed {
            self.usage.insert(u.connection.clone(), u);
        }
        self.version = Some(delta.version);
    }
}

pub fn focused(s: &Store) -> Option<&SessionTarget> {
    let sessions = s.sessions();
    let id = sessions.focused.as_ref()?;
    sessions.sessions.iter().find(|v| v.id == *id).map(|v| &v.target)
}

pub fn watch_local(s: &Store, visible: bool) {
    s.core().monitor().watch_local_visible(rokan_app::monitor::local_watch(
        visible,
        s.boot().screen.clone(),
        s.boot().page,
        matches!(focused(s), Some(SessionTarget::Local)),
        s.local_readings.get(),
    ));
}

pub fn target<'a>(s: &'a Store, monitor: &'a MonitorStore) -> Option<&'a str> {
    Some(match focused(s)? {
        SessionTarget::Local => &monitor.local,
        SessionTarget::Ssh { connection, .. } => connection,
    })
}

struct Claim {
    owner: String,
    core: Arc<Core>,
    connection: Option<String>,
    monitor: bool,
}
impl Claim {
    fn follow(&self, visible: bool) {
        let target = if visible { self.connection.clone() } else { None };
        if self.monitor {
            self.core.monitor().follow(MonitorSlot::Dock, self.owner.clone(), target.clone());
        }
        self.core.processes().follow(self.owner.clone(), target)
    }
}
impl Drop for Claim {
    fn drop(&mut self) {
        if self.monitor {
            self.core.monitor().release(MonitorSlot::Dock, self.owner.clone());
        }
        self.core.processes().release(self.owner.clone())
    }
}

pub fn mount(root: &Entity<Store>, terminal: bool, w: &mut Window, cx: &mut App) {
    claim(root, terminal, true, w, cx);
}
pub(crate) fn claim(root: &Entity<Store>, terminal: bool, monitor: bool, w: &mut Window, cx: &mut App) -> String {
    let s = root.read(cx);
    let m = s.features.monitor.read(cx);
    let target = if !m.summary.enabled {
        None
    } else if terminal {
        target(s, m).filter(|id| *id != m.local || s.core().settings().monitor_local())
    } else {
        s.hosts()
            .selected
            .as_ref()
            .filter(|r| matches!(r.status, rokan_app::hosts::HostStatus::Connected { .. }))
            .map(|r| r.id.as_str())
    };
    let connection = target.map(str::to_owned);
    let core = s.core().clone();
    let claim = w.use_keyed_state(if monitor { "monitor-claim" } else { "processes-claim" }, cx, |w, cx: &mut Context<Claim>| {
        let owner = cx.entity_id().to_string();
        let target = if w.visibility().is_visible() { connection.clone() } else { None };
        if monitor {
            core.monitor().claim(MonitorSlot::Dock, owner.clone(), target.clone());
        }
        core.processes().claim(owner.clone(), target);
        cx.observe_window_visibility(w, |s, _, w, _| s.follow(w.visibility().is_visible())).detach();
        Claim {
            owner,
            core,
            connection: connection.clone(),
            monitor,
        }
    });
    if claim.read(cx).connection != connection {
        claim.update(cx, |s, _| {
            s.connection = connection;
            s.follow(w.visibility().is_visible());
        })
    }
    claim.read(cx).owner.clone()
}
