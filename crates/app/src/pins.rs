//! The hosts pinned to the menu bar or tray and how they are shown. `Background` holds their connections.
//! The pins are committed under its edit lock, so that its rows follow them.

use crate::app::{AppError, Core, ModelId, app_error, failed};
use crate::backend::BackendError;
use crate::background::Background;
use crate::i18n::{self, Text};
use crate::settings::{self, Pinned};
use rokan_core::connections::{ConnectionError, ConnectionProfile};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;
use uuid::Uuid;

pub(crate) const LIMIT: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PinStyle {
    Bars,
    Rings,
    Number,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PinMetric {
    Cpu,
    Memory,
    Disk,
}

pub(crate) fn valid_order(order: &[PinMetric]) -> bool {
    order.len() == 3 && valid_metrics(order)
}

pub(crate) fn valid_metrics(metrics: &[PinMetric]) -> bool {
    (1..=3).contains(&metrics.len()) && metrics.iter().enumerate().all(|(i, m)| !metrics[..i].contains(m))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PinState {
    Connecting,
    Live,
    Reconnecting,
    NeedsTrust,
    Failed,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PinRow {
    pub connection: String,
    pub name: String,
    pub address: String,
    pub state: PinState,
    pub reason: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PinsSnapshot {
    pub rows: Vec<PinRow>,
    pub style: PinStyle,
    pub metrics: Vec<PinMetric>,
    pub metric_order: Vec<PinMetric>,
    pub show_names: bool,
    pub hide_when_locked: bool,
    pub hide_default: bool,
    pub limit: u32,
}

impl fmt::Debug for PinRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinRow").field("state", &self.state).finish_non_exhaustive()
    }
}

impl fmt::Debug for PinsSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinsSnapshot")
            .field("rows", &self.rows)
            .field("style", &self.style)
            .field("metrics", &self.metrics)
            .field("metric_order", &self.metric_order)
            .field("show_names", &self.show_names)
            .field("hide_when_locked", &self.hide_when_locked)
            .field("hide_default", &self.hide_default)
            .field("limit", &self.limit)
            .finish()
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Pins {
    core: Arc<Core>,
    background: Arc<Background>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Pins {
    pub fn state(&self) -> PinsSnapshot {
        self.core.snapshot(
            || {
                let prefs = self.core.settings.pinned();
                PinsSnapshot {
                    rows: self.background.rows(&prefs.hosts, &i18n::current()),
                    style: prefs.style,
                    metrics: prefs.metrics,
                    metric_order: prefs.metric_order,
                    show_names: prefs.show_names,
                    hide_when_locked: prefs.hide_when_locked,
                    hide_default: prefs.hide_default,
                    limit: LIMIT as u32,
                }
            },
            |snapshot| {
                for row in &mut snapshot.rows {
                    row.name.clear();
                    row.address.clear();
                    row.reason = None;
                }
            },
        )
    }

    pub async fn pin(&self, connection: String) -> Result<(), AppError> {
        let id = parse(&connection)?;
        let (core, background) = (self.core.clone(), self.background.clone());
        self.core
            .exec(async move {
                let edit = background.catalog_edit().await;
                core.admit()?;
                let catalog = core.backend.connections().await.map_err(|e| failed(&e))?;
                complete_profile(&catalog, id).map_err(|e| failed(&BackendError::Connection(e)))?;
                persist(&core, |p| {
                    if !p.hosts.contains(&id) {
                        if p.hosts.len() == LIMIT {
                            return Err(Text::new("pin-limit"));
                        }
                        p.hosts.push(id);
                    }
                    Ok(())
                })
                .await?;
                background.fill(&catalog, edit)
            })
            .await
    }

    pub async fn unpin(&self, connection: String) -> Result<(), AppError> {
        let id = parse(&connection)?;
        let (core, background) = (self.core.clone(), self.background.clone());
        self.core
            .exec(async move {
                let edit = background.catalog_edit().await;
                core.admit()?;
                persist(&core, |p| {
                    p.hosts.retain(|host| *host != id);
                    Ok(())
                })
                .await?;
                background.sync(edit).await
            })
            .await
    }

    pub async fn move_pin(&self, connection: String, to: u32) -> Result<(), AppError> {
        let id = parse(&connection)?;
        self.edit(move |prefs| {
            if let Some(from) = prefs.hosts.iter().position(|i| *i == id) {
                prefs.hosts.remove(from);
                prefs.hosts.insert((to as usize).min(prefs.hosts.len()), id);
            }
            Ok(())
        })
        .await
    }

    pub async fn set_style(&self, style: PinStyle) -> Result<(), AppError> {
        self.edit(move |p| {
            p.style = style;
            Ok(())
        })
        .await
    }

    pub async fn set_metrics(&self, metrics: Vec<PinMetric>) -> Result<(), AppError> {
        if !valid_metrics(&metrics) {
            return Err(app_error(&Text::new("pin-metrics")));
        }
        self.edit(move |p| {
            p.metrics = p.metric_order.iter().copied().filter(|m| metrics.contains(m)).collect();
            Ok(())
        })
        .await
    }

    pub async fn set_metric_order(&self, order: Vec<PinMetric>) -> Result<(), AppError> {
        if !valid_order(&order) {
            return Err(app_error(&Text::new("pin-metrics")));
        }
        self.edit(move |p| {
            p.metric_order = order;
            p.metrics = p.metric_order.iter().copied().filter(|m| p.metrics.contains(m)).collect();
            Ok(())
        })
        .await
    }

    pub async fn set_show_names(&self, show: bool) -> Result<(), AppError> {
        self.edit(move |p| {
            p.show_names = show;
            Ok(())
        })
        .await
    }

    pub async fn set_hide_when_locked(&self, hide: bool) -> Result<(), AppError> {
        self.edit(move |p| {
            p.hide_when_locked = hide;
            Ok(())
        })
        .await
    }

    pub async fn set_hide_default(&self, hide: bool) -> Result<(), AppError> {
        self.edit(move |p| {
            p.hide_default = hide;
            Ok(())
        })
        .await
    }
}

impl Pins {
    pub(crate) fn new(core: Arc<Core>, background: Arc<Background>) -> Self {
        Self { core, background }
    }

    async fn edit(&self, change: impl FnOnce(&mut Pinned) -> Result<(), Text> + Send + 'static) -> Result<(), AppError> {
        let (core, background) = (self.core.clone(), self.background.clone());
        self.core
            .exec(async move {
                let edit = background.catalog_edit().await;
                core.admit()?;
                persist(&core, change).await?;
                drop(edit);
                core.notify(ModelId::Pins);
                Ok(())
            })
            .await
    }

    pub(crate) fn count(&self) -> u32 {
        self.state().rows.len() as u32
    }
}

pub(crate) async fn persist(core: &Core, edit: impl FnOnce(&mut Pinned) -> Result<(), Text>) -> Result<(), AppError> {
    if let Some(written) = core.settings.edit_pins(edit).map_err(|text| app_error(&text))? {
        settings::wait(written).await?;
    }
    Ok(())
}

pub(crate) fn route<'a>(profile: &ConnectionProfile, lookup: impl Fn(Uuid) -> Option<&'a ConnectionProfile>) -> Vec<(Uuid, u64)> {
    profile
        .jump
        .iter()
        .filter_map(|&id| lookup(id).map(|hop| (id, hop.revision)))
        .chain([(profile.id, profile.revision)])
        .collect()
}

pub(crate) fn complete_profile(catalog: &[ConnectionProfile], id: Uuid) -> Result<&ConnectionProfile, ConnectionError> {
    let lookup = |id| catalog.iter().find(|p| p.id == id).ok_or(ConnectionError::NotFound);
    let profile = lookup(id)?;
    check_route(profile, |id| catalog.iter().find(|p| p.id == id))?;
    Ok(profile)
}

pub(crate) fn check_route<'a>(profile: &ConnectionProfile, lookup: impl Fn(Uuid) -> Option<&'a ConnectionProfile>) -> Result<(), ConnectionError> {
    if !profile.incomplete.is_empty() {
        return Err(ConnectionError::Incomplete { connection: profile.id });
    }
    for &id in &profile.jump {
        if !lookup(id).ok_or(ConnectionError::NotFound)?.incomplete.is_empty() {
            return Err(ConnectionError::Incomplete { connection: id });
        }
    }
    Ok(())
}

pub(crate) fn parse(id: &str) -> Result<Uuid, AppError> {
    Uuid::parse_str(id).map_err(|_| failed(&BackendError::Connection(ConnectionError::NotFound)))
}

#[cfg(test)]
pub(crate) mod tests;
