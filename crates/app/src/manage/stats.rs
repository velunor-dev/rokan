use super::{ManageFailure, ManageModel, ManageRequest, Page, Scope};
use rokan_core::collect::stats::SiteStatsQuery;
pub use rokan_core::collect::stats::{
    CountryRow, GeoState, SiteStats, SlowRow, StatsError, StatsKey, StatsPoint, StatsRange, StatsRow, StatsSettings, StatsTotals,
};

impl ManageModel {
    pub(super) async fn site_stats(&self, site: Option<String>, range: StatsRange) -> Result<SiteStats, ManageFailure> {
        self.request(ManageRequest::SiteStats {
            query: SiteStatsQuery { site, range },
        })
        .await
        .map(|v| v.0)
    }
    pub(super) async fn site_stats_errors(&self, site: Option<String>) -> Result<Vec<StatsError>, ManageFailure> {
        self.request(ManageRequest::SiteStatsErrors { site, limit: 200 }).await.map(|v| v.0)
    }
    pub(super) async fn site_stats_settings(&self) -> Result<StatsSettings, ManageFailure> {
        self.request(ManageRequest::SiteStatsSettings).await.map(|v| v.0)
    }
    pub(super) async fn site_stats_settings_save(&self, settings: StatsSettings) -> Result<(), ManageFailure> {
        self.request(ManageRequest::SiteStatsSettingsSave { settings }).await.map(|v| v.0)
    }
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum StatsRange {
    Today,
    Yesterday,
    Last7,
    Last30,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SiteStats {
    pub from: String,
    pub to: String,
    pub hourly: bool,
    pub totals: StatsTotals,
    pub series: Vec<StatsPoint>,
    pub countries: Vec<CountryRow>,
    pub geo: GeoState,
    pub paths: Vec<StatsRow>,
    pub referrers: Vec<StatsRow>,
    pub ips: Vec<StatsRow>,
    pub clients: Vec<StatsRow>,
    pub spiders: Vec<StatsRow>,
    pub statuses: Vec<StatsRow>,
    pub slow: Vec<SlowRow>,
    pub dropped: u64,
    pub earliest: Option<String>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct StatsTotals {
    pub requests: u64,
    pub pv: u64,
    pub uv: u64,
    pub ips: u64,
    pub bytes_out: u64,
    pub bytes_in: u64,
    pub s2xx: u64,
    pub s3xx: u64,
    pub s4xx: u64,
    pub s5xx: u64,
    pub spiders: u64,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct StatsPoint {
    pub label: String,
    pub requests: u64,
    pub pv: u64,
    pub uv: u64,
    pub ips: u64,
    pub bytes_out: u64,
    pub errors: u64,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct StatsRow {
    pub key: StatsKey,
    pub count: u64,
    pub bytes: u64,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum StatsKey {
    Value { text: String },
    Direct,
    Other,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct CountryRow {
    pub code: Option<String>,
    pub visitors: u64,
    pub pv: u64,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum GeoState {
    Ready { month: String },
    Pending,
    Failed,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SlowRow {
    pub path: String,
    pub count: u64,
    pub avg_ms: u32,
    pub max_ms: u32,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct StatsError {
    pub at_ms: i64,
    pub ip: String,
    pub method: String,
    pub path: String,
    pub status: u16,
    pub ua: String,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct StatsSettings {
    pub retention_days: u16,
}

use super::{ManageAction, ManageIssue, ManageSection, ManageWork, SiteItem, State, manage_issue};
use crate::format::{count_in, decimal, file_bytes};
use crate::i18n::{current_tag, t};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum StatsDetail {
    #[default]
    Paths,
    Referrers,
    Ips,
    Countries,
    Clients,
    Statuses,
    Errors,
    Slow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StatsPane {
    pub visible: bool,
    pub row: Option<SiteItem>,
    pub range: StatsRange,
    pub detail: StatsDetail,
    pub disabled: bool,
    pub message: Option<String>,
    pub failure: Option<ManageIssue>,
    pub editing: bool,
    pub retention: String,
    pub save_error: Option<String>,
    pub report_version: u64,
    pub errors_version: u64,
}
impl Default for StatsPane {
    fn default() -> Self {
        Self {
            visible: false,
            row: None,
            range: StatsRange::Last7,
            detail: StatsDetail::Paths,
            disabled: false,
            message: None,
            failure: None,
            editing: false,
            retention: String::new(),
            save_error: None,
            report_version: 0,
            errors_version: 0,
        }
    }
}

struct Cached<T> {
    at: u64,
    site: Option<String>,
    value: Arc<T>,
}
#[derive(Default)]
pub(super) struct Statistics {
    pub(super) pane: StatsPane,
    cache: Vec<(StatsRange, bool, Cached<SiteStats>)>,
    recent: Vec<Cached<Vec<StatsError>>>,
    report: Option<Arc<SiteStats>>,
    errors: Option<Arc<Vec<StatsError>>>,
}
impl Page {
    pub(super) fn stats_changed(&mut self, before: Option<StatsPane>) -> bool {
        let changed = before.is_some_and(|p| p != self.stats.pane);
        self.stats_version += u64::from(changed);
        changed
    }
    pub(super) fn relabel_stats(&mut self) {
        self.stats.pane.report_version += 1;
        self.stats.pane.errors_version += 1;
        self.stats_version += 1;
    }
    pub(super) fn invalidate_stats(&mut self, rows: &[SiteItem]) {
        self.reads[Scope::Report as usize] += 1;
        self.reads[Scope::Errors as usize] += 1;
        let before = self.stats.pane.clone();
        self.stats.invalidate(rows);
        self.stats_changed(Some(before));
    }
}
impl Statistics {
    fn invalidate(&mut self, rows: &[SiteItem]) {
        self.cache.clear();
        self.recent.clear();
        if let Some(row) = &self.pane.row {
            self.pane.row = rows
                .iter()
                .find(|r| r.name == row.name && (row.name.is_some() || r.file == row.file && r.line == row.line))
                .cloned()
        }
    }
    fn report(&mut self, value: Option<Arc<SiteStats>>, disabled: bool) {
        self.pane.disabled = disabled;
        if self.report != value {
            self.report = value;
            self.pane.report_version += 1
        }
    }
    fn errors(&mut self, value: Option<Arc<Vec<StatsError>>>) {
        if self.errors != value {
            self.errors = value;
            self.pane.errors_version += 1
        }
    }
    fn name(&self) -> Option<String> {
        self.pane.row.as_ref()?.name.clone()
    }
}
impl State {
    fn stats_now(&self) -> u64 {
        #[cfg(any(test, feature = "mock"))]
        if let Some(time) = self.page.logs.sample_time {
            return time * 1000;
        }
        crate::monitor::now()
    }
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn check_retention(text: String) -> Option<StatsSettings> {
    let retention_days = text.parse::<u16>().ok()?;
    (1..=365).contains(&retention_days).then_some(StatsSettings { retention_days })
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn stats_message(failed: bool, manual: bool, empty: bool, disabled: bool) -> Option<String> {
    Some(t(if failed {
        "ui-stats-unavailable"
    } else if manual {
        "ui-stats-manual"
    } else if empty {
        "ui-stats-empty"
    } else if disabled {
        "ui-stats-disabled"
    } else {
        return None;
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum StatsMetric {
    Pv,
    Uv,
    Ips,
    Bytes,
    Requests,
    ErrorRate,
}
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StatsMetricView {
    pub metric: StatsMetric,
    pub title: String,
    pub total: String,
    pub values: Vec<f64>,
    pub ceiling: f64,
    pub ticks: Vec<String>,
}

pub fn fraction(part: u64, total: u64) -> f64 {
    if total == 0 { 0. } else { part as f64 / total as f64 }
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn stats_share(part: u64, total: u64) -> String {
    percent_in(fraction(part, total), false, current_tag())
}
pub(super) fn percent_in(value: f64, precise: bool, lang: &str) -> String {
    let whole = value == 0. || !precise && (value * 1000.).round() % 10. == 0.;
    let text = decimal(format!("{:.*}", usize::from(!whole), value * 100.), lang);
    text + if lang == "ru" { "\u{a0}%" } else { "%" }
}
fn ceiling(peak: f64, min: f64) -> f64 {
    let half = (peak / 2.).max(min);
    let magnitude = 10f64.powf(half.log10().floor());
    let step = [0.2, 0.5, 1.].into_iter().find(|n| n * magnitude * 10. >= half).unwrap_or(1.) * magnitude;
    let step = step.max(min);
    (half / step).ceil() * step * 2.
}
impl StatsMetric {
    pub(super) fn text(self, n: f64, lang: &str) -> String {
        match self {
            Self::Bytes => file_bytes(n as u64),
            Self::ErrorRate => percent_in(n, true, lang),
            _ => {
                let tenths = (n * 10.).round() as u64;
                let whole = count_in(tenths / 10, lang);
                match tenths % 10 {
                    0 => whole,
                    tenth => whole + &decimal(format!(".{tenth}"), lang),
                }
            }
        }
    }
    fn view(self, title: &str, total: f64, values: impl Iterator<Item = f64>) -> StatsMetricView {
        let values: Vec<_> = values.collect();
        let min = if self == Self::ErrorRate { 0.001 } else { 1. };
        let ceiling = ceiling(values.iter().copied().fold(0., f64::max), min);
        StatsMetricView {
            metric: self,
            title: t(title),
            total: self.text(total, current_tag()),
            values,
            ceiling,
            ticks: [ceiling, ceiling / 2., 0.].map(|n| self.text(n, current_tag())).into(),
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn stats_metrics(totals: &StatsTotals, series: &[StatsPoint]) -> Vec<StatsMetricView> {
    use StatsMetric::*;
    let errors = fraction(totals.s4xx + totals.s5xx, totals.requests);
    vec![
        Pv.view("ui-stats-pv", totals.pv as f64, series.iter().map(|p| p.pv as f64)),
        Uv.view("ui-stats-uv", totals.uv as f64, series.iter().map(|p| p.uv as f64)),
        Ips.view("ui-stats-ips", totals.ips as f64, series.iter().map(|p| p.ips as f64)),
        Bytes.view("ui-stats-bytes", totals.bytes_out as f64, series.iter().map(|p| p.bytes_out as f64)),
        Requests.view("ui-stats-requests", totals.requests as f64, series.iter().map(|p| p.requests as f64)),
        ErrorRate.view("ui-stats-error-rate", errors, series.iter().map(|p| fraction(p.errors, p.requests))),
    ]
}

impl ManageModel {
    pub(super) async fn reload_stats(&self) {
        let mut open = None;
        self.change(|s| {
            let stats = &mut s.page.stats;
            stats.cache.clear();
            stats.recent.clear();
            open = stats.pane.visible.then(|| (stats.pane.row.clone(), stats.pane.range));
            false
        });
        if let Some((row, range)) = open {
            self.show_stats(row, range).wait().await
        }
    }
    async fn load_errors(&self) {
        let Some(site) = self.inspect(|s| s.page.stats.name()) else { return };
        let result = self.site_stats_errors(site.clone()).await;
        self.change(|s| {
            let at = s.stats_now();
            let stats = &mut s.page.stats;
            if !stats.pane.visible || stats.pane.detail != StatsDetail::Errors || stats.name() != site {
                return false;
            }
            match result {
                Ok(rows) => {
                    let value = Arc::new(rows);
                    stats.errors(Some(value.clone()));
                    stats.recent.push(Cached { site, at, value })
                }
                Err(e) => stats.pane.failure = Some(e.into()),
            }
            false
        })
    }
}
impl Statistics {
    fn needs_errors(&mut self, now: u64) -> bool {
        if !self.pane.visible || self.pane.detail != StatsDetail::Errors || !self.report.as_ref().is_some_and(|v| v.totals.requests > 0) {
            return false;
        }
        self.recent.retain(|q| now.saturating_sub(q.at) < 30000);
        let site = self.name();
        let value = self.recent.iter().find(|q| q.site == site).map(|q| q.value.clone());
        self.errors(value);
        self.errors.is_none()
    }
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn stats_state(&self) -> StatsPane {
        self.visible(|s| {
            let stats = &s.page.stats;
            let mut p = stats.pane.clone();
            p.message = stats_message(
                p.failure.is_some(),
                p.row.as_ref().is_some_and(|r| r.name.is_none()),
                stats.report.as_ref().is_some_and(|r| r.totals.requests == 0),
                p.disabled,
            );
            p
        })
    }
    pub fn current_report(&self) -> Option<SiteStats> {
        self.visible(|s| s.page.stats.report.as_deref().cloned())
    }
    pub fn current_errors(&self) -> Option<Vec<StatsError>> {
        self.visible(|s| s.page.stats.errors.as_deref().cloned())
    }
    pub fn hide_stats(&self) {
        self.change(|s| {
            if !s.page.stats.pane.visible {
                return false;
            }
            s.page.reads[Scope::Report as usize] += 1;
            s.page.reads[Scope::Errors as usize] += 1;
            s.page.stats.pane.visible = false;
            s.page.stats_version += 1;
            true
        })
    }
    pub fn show_stats(&self, row: Option<SiteItem>, range: StatsRange) -> Arc<ManageWork> {
        let site = row.as_ref().and_then(|r| r.name.clone());
        self.read(
            Scope::Report,
            |s| {
                let list = &s.sites.as_ref()?.sites;
                if s.page.section != ManageSection::Sites || row.as_ref().is_some_and(|r| !list.contains(r)) {
                    return None;
                }
                let now = s.stats_now();
                let stats = &mut s.page.stats;
                s.page.reads[Scope::Errors as usize] += 1;
                let manual = row.is_some() && site.is_none();
                stats.pane.visible = true;
                stats.pane.range = range;
                stats.pane.row = row.clone();
                stats.pane.failure = None;
                stats.cache.retain(|(_, _, q)| now.saturating_sub(q.at) < 30000);
                if manual || !list.iter().any(|r| r.name.is_some()) {
                    stats.report(None, false);
                    stats.errors(None);
                    return Some(false);
                }
                if let Some((_, disabled, q)) = stats.cache.iter().find(|(r, _, q)| *r == range && q.site == site) {
                    stats.report(Some(q.value.clone()), *disabled)
                } else {
                    stats.report(None, false)
                }
                if stats.pane.detail != StatsDetail::Errors || stats.report.is_none() {
                    stats.errors(None)
                }
                Some(false)
            },
            |m| {
                let site = site.clone();
                let row = row.clone();
                async move {
                    let Some((fetch, disabled)) = m.inspect(|s| {
                        let edit = &s.page.editing;
                        let disabled = edit
                            .detail
                            .as_ref()
                            .filter(|d| Some(&d.settings.name) == site.as_ref() && row.as_ref().and_then(|r| r.revision) == Some(d.revision))
                            .map(|d| !d.settings.stats);
                        (
                            s.page.stats.report.is_none()
                                && !(row.is_some() && site.is_none())
                                && s.sites.as_ref().is_some_and(|v| v.sites.iter().any(|r| r.name.is_some())),
                            disabled,
                        )
                    }) else {
                        return;
                    };
                    if fetch {
                        let result = async {
                            let disabled = match (disabled, site.as_ref()) {
                                (Some(value), _) => value,
                                (_, Some(name)) => !m.site(name.clone()).await?.settings.stats,
                                _ => false,
                            };
                            m.site_stats(site.clone(), range).await.map(|r| (r, disabled))
                        }
                        .await;
                        m.change(|s| {
                            let at = s.stats_now();
                            let stats = &mut s.page.stats;
                            if !stats.pane.visible {
                                return false;
                            }
                            match result {
                                Ok((r, disabled)) => {
                                    let value = Arc::new(r);
                                    stats.report(Some(value.clone()), disabled);
                                    stats.cache.push((range, disabled, Cached { at, site, value }));
                                }
                                Err(e) => stats.pane.failure = Some(e.into()),
                            }
                            false
                        })
                    }
                    if m.inspect(|s| s.page.stats.pane.detail) == Some(StatsDetail::Errors) {
                        m.show_stats_detail(StatsDetail::Errors).wait().await
                    }
                }
            },
        )
    }
    pub fn show_stats_detail(&self, detail: StatsDetail) -> Arc<ManageWork> {
        let load = std::cell::Cell::new(false);
        self.read(
            Scope::Errors,
            |s| {
                let now = s.stats_now();
                let stats = &mut s.page.stats;
                if !stats.pane.visible {
                    return None;
                }
                stats.pane.detail = detail;
                load.set(stats.needs_errors(now));
                Some(false)
            },
            |m| {
                let fetch = load.get();
                async move {
                    if fetch {
                        m.load_errors().await
                    }
                }
            },
        )
    }
    pub fn open_stats_settings(&self) -> Arc<ManageWork> {
        self.read(
            Scope::Settings,
            |s| (s.page.section == ManageSection::Sites).then_some(false),
            |m| async move {
                let result = m.site_stats_settings().await;
                m.change(|s| match result {
                    Ok(settings) => {
                        let p = &mut s.page.stats.pane;
                        p.retention = settings.retention_days.to_string();
                        p.save_error = None;
                        p.editing = true;
                        false
                    }
                    Err(e) => s.page.error(e),
                })
            },
        )
    }
    pub fn save_stats_settings(&self, text: String) -> Arc<ManageWork> {
        let Some(settings) = check_retention(text) else { return ManageWork::empty() };
        self.write(
            ManageAction::Statistics,
            String::new(),
            |s| {
                s.page.reads[Scope::Settings as usize] += 1;
                s.page.stats.pane.editing.then_some(())
            },
            |m| async move {
                let result = m.site_stats_settings_save(settings).await;
                m.finish(|s| {
                    if !s.page.stats.pane.editing {
                        if let Err(e) = result {
                            s.page.issue = Some(manage_issue(e, t("manage-stats-settings-save")));
                        }
                        return;
                    }
                    let before = s.page.stats.pane.clone();
                    let p = &mut s.page.stats.pane;
                    match result {
                        Ok(()) => {
                            p.editing = false;
                            p.save_error = None
                        }
                        Err(e) => p.save_error = Some(e.to_string()),
                    }
                    s.page.stats_changed(Some(before));
                })
            },
        )
    }
}
