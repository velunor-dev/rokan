//! A slot cursor identifies a published chart, independent of the collector sequence.
//! Read host and history together. A replaced history, tier or target cannot reuse a cursor.
//! A missed usage version returns a complete publication under the same lock as its version.
use super::*;
use crate::claims::Claims;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MonitorSlot {
    Dock,
    Pin,
}

#[derive(Default)]
pub(super) struct Panel {
    claims: Claims,
    tier: MonitorTier,
    cursor: u64,
    chart: Option<Chart>,
}

struct Chart {
    instance: u64,
    seq: u64,
    count: usize,
    network: MonitorAxis,
    io: MonitorAxis,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorDetail {
    pub connection: Option<String>,
    pub tier: MonitorTier,
    pub host: Option<HostMonitor>,
    pub delta: MonitorDelta,
    pub drop_front: u32,
    pub network: MonitorAxis,
    pub io: MonitorAxis,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorLimits {
    pub cpu: u32,
    pub memory: u32,
    pub disk: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorSummary {
    pub enabled: bool,
    pub limits: MonitorLimits,
    pub alerts: Vec<MonitorAlert>,
    pub usage_version: u64,
    pub local_usage: Option<HostUsage>,
    pub info_version: u64,
    pub agent_version: u64,
    pub space_version: u64,
    pub language: String,
    pub dock: Option<String>,
    pub pin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct UsageDelta {
    pub version: u64,
    pub reset: bool,
    pub changed: Vec<HostUsage>,
    pub removed: Vec<String>,
}

#[derive(Default)]
pub(super) struct MonitorFeed {
    pub(super) membership_changed: bool,
    version: u64,
    lang: &'static str,
    rows: BTreeMap<Uuid, HostUsage>,
    changed: Vec<Uuid>,
    removed: Vec<String>,
    local: Option<HostUsage>,
    limits: Option<Limits>,
}

impl MonitorFeed {
    fn since(&self, version: Option<u64>) -> UsageDelta {
        let mut delta = UsageDelta {
            version: self.version,
            reset: false,
            changed: vec![],
            removed: vec![],
        };
        if version != Some(self.version) {
            if version.is_some() && version == self.version.checked_sub(1) {
                delta.changed = self.changed.iter().map(|id| self.rows[id].clone()).collect();
                delta.removed = self.removed.clone();
            } else {
                delta.reset = true;
                delta.changed = self.rows.values().cloned().collect();
            }
        }
        delta
    }
}

impl State {
    fn publish_usage(&mut self, lang: &'static str, limits: Limits) -> &MonitorFeed {
        let view = &mut self.overview;
        let mut changes = Vec::new();
        let mut removed = Vec::new();
        if mem::take(&mut view.membership_changed) {
            view.rows.retain(|id, row| {
                if self.rows.contains_key(id) {
                    return true;
                }
                removed.push(row.connection.clone());
                false
            });
            if !self.rows.contains_key(&LOCAL) {
                view.local = None;
            }
        }
        for (&id, row) in &mut self.rows {
            if !mem::take(&mut row.usage_dirty) && view.lang == lang && view.limits == Some(limits) {
                continue;
            }
            if id == LOCAL {
                let mut summary = row.usage(id, self.tick, lang);
                row.panel_status(id, &mut summary.usage);
                view.local = Some(summary.written(lang).displayed(limits));
                continue;
            }
            let usage = row.usage(id, self.tick, lang).written(lang).displayed(limits);
            if view.rows.get(&id) != Some(&usage) {
                view.rows.insert(id, usage);
                changes.push(id);
            }
        }
        if !changes.is_empty() || !removed.is_empty() {
            view.version += 1;
            view.changed = changes;
            view.removed = removed;
        }
        view.lang = lang;
        view.limits = Some(limits);
        view
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Monitor {
    pub fn claim(&self, slot: MonitorSlot, owner: String, connection: Option<String>) {
        self.edit_panel(slot, |p| p.claims.claim(owner, connection));
    }

    pub fn follow(&self, slot: MonitorSlot, owner: String, connection: Option<String>) {
        self.edit_panel(slot, |p| p.claims.follow(&owner, connection));
    }

    pub fn release(&self, slot: MonitorSlot, owner: String) {
        self.edit_panel(slot, |p| p.claims.release(&owner));
    }

    pub fn set_tier(&self, slot: MonitorSlot, tier: MonitorTier) {
        self.edit_panel(slot, |p| p.tier = tier);
    }

    pub fn summary(&self) -> MonitorSummary {
        let lang = i18n::current_tag();
        let mut state = self.inner.lock();
        let store = &self.inner.core.settings;
        let enabled = store.monitor_enabled();
        let limits = store.monitor_limits();
        let raised = state.raised(limits);
        let view = state.publish_usage(lang, limits);
        let mut summary = MonitorSummary {
            enabled,
            limits: MonitorLimits {
                cpu: limits.cpu,
                memory: limits.memory,
                disk: limits.disk,
            },
            alerts: vec![],
            usage_version: view.version,
            local_usage: view.local.clone(),
            info_version: self.inner.core.info_version.load(std::sync::atomic::Ordering::Relaxed),
            agent_version: state.versions.agent,
            space_version: state.versions.space,
            language: lang.into(),
            dock: state.panels[0].claims.target().map(str::to_owned),
            pin: state.panels[1].claims.target().map(str::to_owned),
        };
        drop(state);
        summary.alerts = self.alerts(raised, lang);
        summary
    }

    pub fn usage_since(&self, version: Option<u64>) -> UsageDelta {
        let mut state = self.inner.lock();
        let view = state.publish_usage(i18n::current_tag(), self.inner.core.settings.monitor_limits());
        view.since(version)
    }

    pub fn available_space(&self, connection: String, directory: String) -> Option<String> {
        if !directory.starts_with('/') {
            return None;
        }
        let state = self.inner.lock();
        let row = state.rows.get(&Uuid::parse_str(&connection).ok()?)?;
        let matches = |path: &str| path == "/" || directory.strip_prefix(path).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        let (available, total) = if let Some(panel) = &row.retained {
            let mount = panel.filesystems.iter().filter(|fs| matches(&fs.path)).max_by_key(|fs| fs.path.len())?;
            (mount.available, mount.total)
        } else {
            let mount = row.filesystems.iter().filter(|fs| matches(&fs.path)).max_by_key(|fs| fs.path.len())?;
            (mount.available, mount.total)
        };
        Some(format::short_size(available, total))
    }

    pub fn detail(&self, slot: MonitorSlot, cursor: Option<u64>) -> MonitorDetail {
        let lang = i18n::current_tag();
        let mut guard = self.inner.lock();
        let state = &mut *guard;
        let panel = &mut state.panels[slot as usize];
        let target = panel.target();
        let row = target.and_then(|id| Some((id, state.rows.get(&id)?)));
        let history = row.and_then(|(id, _)| state.histories.get(&id));
        let host = row.map(|(id, r)| {
            (
                r.monitor(id, history, state.tick, lang, state.benching.get(&id) == Some(&r.line)),
                r.agent.clone(),
            )
        });
        let limits = self.inner.core.settings.monitor_limits();
        let mut detail = panel.read(cursor, history);
        drop(guard);
        detail.host = host.map(|(h, agent)| self.written(h, limits.disk, agent, lang).displayed(limits));
        detail
    }
}

impl Monitor {
    fn edit_panel(&self, slot: MonitorSlot, edit: impl FnOnce(&mut Panel)) {
        let mut state = self.inner.lock();
        let panel = &mut state.panels[slot as usize];
        let before = (panel.claims.target().map(str::to_owned), panel.tier);
        edit(panel);
        if (before.0.as_deref(), before.1) == (panel.claims.target(), panel.tier) {
            return;
        }
        panel.chart = None;
        drop(state);
        self.inner.core.notify_only(ModelId::Monitor);
    }
}

impl Panel {
    pub(super) fn target(&self) -> Option<Uuid> {
        self.claims.target().and_then(|id| id.parse().ok())
    }

    fn read(&mut self, cursor: Option<u64>, history: Option<&History>) -> MonitorDetail {
        let seq = history.map_or(0, History::cursor);
        let instance = history.map_or(0, |h| h.instance);
        let previous = self.chart.as_ref().filter(|chart| cursor == Some(self.cursor) && chart.instance == instance);
        let mut reset = true;
        let mut drop_front = 0;
        let mut points = Vec::new();
        if previous.is_some_and(|c| c.seq == seq) {
            reset = false;
        } else {
            let (count, network, io) = if let Some(h) = history {
                if self.tier == MonitorTier::Live {
                    if let Some(c) = previous
                        && let Some(delta) = h.since(c.seq)
                    {
                        reset = false;
                        drop_front = (c.count + delta.len() - h.live_len()) as u32;
                        points = delta;
                    } else {
                        points = h.points(self.tier);
                    }
                    h.live_axes()
                } else {
                    points = h.closed(self.tier);
                    let (network, io) = peaks(points.iter().map(|p| (p.rx_max, p.tx_max, p.read_max, p.written_max)));
                    (points.len(), network, io)
                }
            } else {
                (0, axis(0), axis(0))
            };
            self.cursor += 1;
            self.chart = Some(Chart {
                instance,
                seq,
                count,
                network,
                io,
            });
        }
        let chart = self.chart.as_ref().unwrap();
        MonitorDetail {
            connection: self.claims.target().map(str::to_owned),
            tier: self.tier,
            host: None,
            delta: MonitorDelta {
                cursor: self.cursor,
                reset,
                points,
            },
            drop_front,
            network: chart.network.clone(),
            io: chart.io.clone(),
        }
    }
}

pub(super) fn peaks(values: impl Iterator<Item = (Option<u64>, Option<u64>, Option<u64>, Option<u64>)>) -> (MonitorAxis, MonitorAxis) {
    let (network, io) = values.fold((0, 0), |(net, io), (rx, tx, r, w)| {
        (net.max(rx.max(tx).unwrap_or_default()), io.max(r.max(w).unwrap_or_default()))
    });
    (axis(network), axis(io))
}
