//! Settings and themes shared by the app models. Load format 1 of `settings.json` before
//! accepting edits. Invalid fields fall back independently. Keep unset theme overrides absent,
//! reserve `system` for locale selection and retain valid language tags without translations.
//! Quick commands belong in the encrypted vault.
//!
//! The plugins of this computer add themes and read-only quick commands. A saved theme that is not here stays saved and
//! the built-in one is shown: the settings may come from a computer that has the plugin. Only `removed`, the plugin the
//! user has just removed here, changes the choice. The `group` of a theme is the name of its plugin.
//!
//! Edit and enqueue under one store lock, including partial table and limit updates. Apply
//! language and engine rate changes under that lock. Notify and await persistence outside it.
//! `MODELS` are all that show text of Rokan and are read again in another language. Register each
//! edit synchronously behind its table or the shared layout tail. Reset advances the generation
//! under that same lock. Runtime tasks own edits even if a waiter goes away.
//! The single writer holds `Busy` even if a caller stops waiting. Ordinary failed writes leave
//! the in-memory change for the next save. Pin preferences publish only on success, so other
//! jobs take committed pins at execution. Carry the pending recovery root in queued documents
//! but expose its acknowledgement only on success and only for the matching vault.
//!
//! Advance the session sequence even for unchanged lists. Keep the one-shot boot list separate
//! from later writes. Restore imports only `PORTABLE` fields (null unsets, absence preserves),
//! clears connection, pin and agent host IDs and drops recovery acknowledgement across roots.
//! `launch_language` answers before the app exists: the Mac app must name its language to macOS
//! before AppKit starts.
//! Listener settings stay local. Serialize listener changes with boot and reread before binding.

use crate::app::{AppError, Core, ModelId, SystemInfo, app_error, failed};
use crate::backend::real::storage;
use crate::backend::{BResult, Backend, BackendError, ThemeFile};
use crate::background::Background;
use crate::costs::{CostCurrency, CostPrefs, Currency, CurrencyChoice, currency_choices, offered_reminder};
use crate::errors::error_text;
use crate::hosts::ColumnDef;
use crate::i18n::{self, LanguageChoice, LanguageOption, Text};
use crate::layout::{LayoutEdit, PageLayout, PanelSlot, filled_in};
use crate::pins::{LIMIT, PinMetric, PinStyle, valid_metrics, valid_order};
use crate::plugins::official::Bundle;
use crate::plugins::text;
use crate::sessions::{Busy, Sessions, Working};
use crate::shortcuts::{self, Keys, Modifier, Overrides, Shortcut, ShortcutAction, ShortcutCheck};
use crate::theme::{self, Density, FontRole, Fonts, Theme, ThemeSnapshot};
use crate::transfers::ConflictPolicy;
use crate::update::{self, HiddenUpdate};
use rokan_core::vault::restore::settings_file;
use rokan_term::palette::Palette;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot, watch};
use unic_langid::LanguageIdentifier;
use uuid::Uuid;

mod presentation;
pub use presentation::*;

pub(crate) const FONT_SIZE: RangeInclusive<u32> = 8..=32;
const UI_SCALE: RangeInclusive<u32> = 80..=150;
const SCALE_STEP: u32 = 10;
const SCROLLBACK: RangeInclusive<u32> = 1_000..=100_000;
const DEFAULT_SCALE: u32 = 100;
const DEFAULT_FONT: &str = "JetBrains Mono";
const DEFAULT_FONT_SIZE: u32 = 13;
const DEFAULT_SCROLLBACK: u32 = 10_000;
const PARALLEL: RangeInclusive<u32> = 1..=6;
const DEFAULT_PARALLEL: u32 = 3;
const MAX_LIMIT: u32 = 99;
const DEFAULT_LIMIT: u32 = 85;
pub const IDLE_MINUTES: [u32; 6] = [0, 1, 5, 15, 30, 60];
pub const DESKTOP_REFRESH_SECONDS: [u32; 5] = [2, 5, 10, 30, 60];
const DEFAULT_DESKTOP_REFRESH: u32 = 5;
const PORTABLE: [&str; 38] = [
    "language",
    "ui_scale",
    "density",
    "theme",
    "ui_font",
    "reduce_motion",
    "auto_collapse",
    "terminal_font",
    "terminal_font_size",
    "scrollback",
    "osc52_write",
    "option_as_meta",
    "command_bar",
    "file_opener",
    "editor_advanced",
    "files_follow",
    "files_show_hidden",
    "transfer_parallel",
    "transfer_rate",
    "transfer_conflict",
    "transfer_notice",
    "cert_notice",
    "cost_reminder",
    "cost_lookup",
    "cost_currency",
    "monitor_enabled",
    "monitor_local",
    "monitor_cpu_limit",
    "monitor_memory_limit",
    "monitor_disk_limit",
    "desktop_refresh_seconds",
    "auto_connect",
    "restore_connections",
    "lock_idle_minutes",
    "lock_on_sleep",
    "tables",
    "layouts",
    "shortcuts",
];
pub(crate) const MODELS: [ModelId; 31] = [
    ModelId::Ai,
    ModelId::App,
    ModelId::Hosts,
    ModelId::Editor,
    ModelId::WindowsSetup,
    ModelId::Prompts,
    ModelId::Sessions,
    ModelId::Import,
    ModelId::Keys,
    ModelId::Latency,
    ModelId::Tunnels,
    ModelId::Settings,
    ModelId::Forwards,
    ModelId::Batch,
    ModelId::Commands,
    ModelId::Files,
    ModelId::Documents,
    ModelId::Transfers,
    ModelId::Monitor,
    ModelId::CertAlerts,
    ModelId::Processes,
    ModelId::Activity,
    ModelId::Pins,
    ModelId::Tray,
    ModelId::Containers,
    ModelId::Manage,
    ModelId::Plugins,
    ModelId::Cloud,
    ModelId::Costs,
    ModelId::Route,
    ModelId::Desktops,
];

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SettingsSnapshot {
    pub language: LanguageChoice,
    pub languages: Vec<LanguageOption>,
    pub ui_scale: u32,
    pub density: Density,
    pub theme: String,
    pub themes: Vec<ThemeOption>,
    pub ui_font: String,
    pub reduce_motion: ReduceMotion,
    pub auto_collapse: bool,
    pub terminal_font: String,
    pub terminal_font_size: u32,
    pub scrollback: u32,
    pub osc52_write: bool,
    pub option_as_meta: bool,
    pub local_shell: LocalShell,
    pub transfer_notice: bool,
    pub update_auto_download: bool,
    pub update_hidden: Option<HiddenUpdate>,
    pub cert_notice: bool,
    pub cost_reminder: Option<u16>,
    pub cost_lookup: bool,
    pub cost_currency: CostCurrency,
    pub command_bar: bool,
    pub file_opener: FileOpener,
    pub editor_app: String,
    pub editor_advanced: bool,
    pub auto_connect: bool,
    pub restore_connections: bool,
    pub desktop_refresh_seconds: u32,
    pub lock_idle_minutes: u32,
    pub lock_on_sleep: bool,
    pub recovery_saved: bool,
    pub themes_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ReduceMotion {
    System,
    On,
    Off,
}

/// What the overview shows the hosts as.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum OverviewMode {
    #[default]
    List,
    Matrix,
    Topology,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LocalShell {
    #[default]
    Auto,
    PowerShell,
    Cmd,
    Wsl,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum FileOpener {
    #[default]
    BuiltIn,
    External,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ThemeOption {
    pub name: String,
    pub title: String,
    pub valid: bool,
    pub group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TableState {
    pub columns: Vec<ColumnState>,
    pub sort: Option<SortState>,
    pub grouped: bool,
}

impl Default for TableState {
    fn default() -> TableState {
        TableState {
            columns: Vec::new(),
            sort: None,
            grouped: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ColumnState {
    pub id: String,
    pub visible: bool,
    pub user_set: bool,
    pub width: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SortState {
    pub column: String,
    pub ascending: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub cpu: u32,
    pub memory: u32,
    pub disk: u32,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn launch_language(home: Option<String>, development: bool, locale: &str) -> String {
    let file = home.and_then(|home| std::fs::read(settings_file(&storage(Path::new(&home), development).0)).ok());
    i18n::resolve(&Prefs::read(file.as_deref()).language, locale).to_owned()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn effective_motion(preference: ReduceMotion, system: bool) -> bool {
    match preference {
        ReduceMotion::System => system,
        ReduceMotion::On => true,
        ReduceMotion::Off => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ColumnsEdit {
    Visible { id: String, on: bool },
    Arrange { order: Vec<String>, resized: HashMap<String, u32> },
    Reset,
}

impl ColumnsEdit {
    fn apply(self, defs: Vec<ColumnDef>, stored: &[ColumnState]) -> Vec<ColumnState> {
        let mut columns = merged_columns(defs, stored.to_vec());
        match self {
            Self::Visible { id, on } => {
                if let Some(column) = columns.iter_mut().find(|c| c.id == id) {
                    column.visible = on;
                    column.user_set = true;
                }
                columns
            }
            Self::Arrange { order, resized } => order
                .into_iter()
                .filter_map(|id| {
                    let index = columns.iter().position(|c| c.id == id)?;
                    let mut column = columns.swap_remove(index);
                    if let Some(width) = resized.get(&id) {
                        column.width = Some(*width);
                    }
                    Some(column)
                })
                .collect(),
            Self::Reset => Vec::new(),
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn merged_columns(defs: Vec<ColumnDef>, stored: Vec<ColumnState>) -> Vec<ColumnState> {
    let defaults = defs.into_iter().map(|def| ColumnState {
        id: def.id,
        visible: def.default_visible,
        user_set: false,
        width: None,
    });
    filled_in(stored, defaults.collect(), |column| &column.id)
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct SettingsModel {
    edits: Arc<Mutex<Edits>>,
    monitor: Arc<crate::monitor::Monitor>,
    core: Arc<Core>,
    sessions: Arc<Sessions>,
    background: Arc<Background>,
}

#[derive(Default)]
struct Edits {
    tables: BTreeMap<String, Arc<SettingsWrite>>,
    layout: Option<Arc<SettingsWrite>>,
    generation: u64,
}

enum Queue {
    Table(String),
    Layout,
    Reset,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct SettingsWrite {
    result: watch::Receiver<Result<(), AppError>>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl SettingsWrite {
    pub async fn wait(&self) -> Result<(), AppError> {
        let mut result = self.result.clone();
        result.changed().await.map_err(|_| failed(&BackendError::Unavailable))?;
        result.borrow().clone()
    }
}

pub(crate) type Written = oneshot::Receiver<BResult<()>>;

#[derive(Clone, Copy)]
pub(crate) struct Servers {
    pub mcp_enabled: bool,
    pub cli_enabled: bool,
    pub mcp_port: u16,
}

pub(crate) struct Store {
    listeners: tokio::sync::Mutex<()>,
    backend: Arc<dyn Backend>,
    state: Arc<Mutex<State>>,
    writer: mpsc::UnboundedSender<Job>,
    busy: Arc<Busy>,
}

struct Job {
    document: Value,
    pins: Option<Pinned>,
    done: oneshot::Sender<BResult<()>>,
    working: Working,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Pinned {
    pub hosts: Vec<Uuid>,
    pub style: PinStyle,
    pub metrics: Vec<PinMetric>,
    pub metric_order: Vec<PinMetric>,
    pub show_names: bool,
    pub hide_when_locked: bool,
    pub hide_default: bool,
}

impl Pinned {
    fn read(doc: &Map<String, Value>) -> Self {
        let mut hosts = Vec::new();
        for id in doc
            .get("pinned_hosts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(|s| Uuid::parse_str(s).ok())
        {
            if !hosts.contains(&id) {
                hosts.push(id);
            }
            if hosts.len() == LIMIT {
                break;
            }
        }
        let all = [PinMetric::Cpu, PinMetric::Memory, PinMetric::Disk];
        let metrics = field::<Vec<PinMetric>>(doc, "pinned_metrics")
            .filter(|m| valid_metrics(m))
            .unwrap_or_else(|| all.to_vec());
        let metric_order = field::<Vec<PinMetric>>(doc, "pinned_metric_order")
            .filter(|m| valid_order(m))
            .unwrap_or_else(|| {
                let mut order = metrics.clone();
                order.extend(all.into_iter().filter(|m| !metrics.contains(m)));
                order
            });
        Self {
            hosts,
            style: field(doc, "pinned_style").unwrap_or(PinStyle::Bars),
            metrics: metric_order.iter().copied().filter(|m| metrics.contains(m)).collect(),
            metric_order,
            show_names: field(doc, "pinned_names").unwrap_or(true),
            hide_when_locked: field(doc, "pinned_hide_locked").unwrap_or(false),
            hide_default: field(doc, "pinned_hide_default").unwrap_or(true),
        }
    }

    fn write(&self, doc: &mut Value) {
        doc["pinned_hosts"] = json!(self.hosts);
        doc["pinned_style"] = json!(self.style);
        doc["pinned_metrics"] = json!(self.metrics);
        doc["pinned_metric_order"] = json!(self.metric_order);
        doc["pinned_names"] = json!(self.show_names);
        doc["pinned_hide_locked"] = json!(self.hide_when_locked);
        doc["pinned_hide_default"] = json!(self.hide_default);
    }
}

pub(crate) struct State {
    closed: bool,
    loaded: bool,
    prefs: Prefs,
    shortcuts: Vec<Shortcut>,
    shifted: shortcuts::Shifted,
    quick: Vec<QuickCommand>,
    quick_error: bool,
    themes: Vec<Theme>,
    themes_error: Option<Text>,
    plugins: Vec<Arc<Bundle>>,
    boot: Vec<Uuid>,
    recorded: u64,
    recovery_pending: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct QuickCommand {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub click: QuickClick,
    pub modified: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum QuickClick {
    #[default]
    Fill,
    Execute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum WidgetStyle {
    Bar,
    Ring,
    Line,
    Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorWidget {
    pub id: String,
    pub style: WidgetStyle,
}

fn default_widgets() -> Vec<MonitorWidget> {
    use WidgetStyle::{Bar, Line, Value};
    [
        ("cpu", Line),
        ("memory", Bar),
        ("network", Line),
        ("disk", Bar),
        ("io", Line),
        ("processes", Value),
    ]
    .into_iter()
    .map(|(id, style)| MonitorWidget { id: id.into(), style })
    .collect()
}

fn valid_widgets(widgets: &[MonitorWidget]) -> bool {
    widgets.iter().enumerate().all(|(i, widget)| {
        matches!(
            widget.id.as_str(),
            "cpu" | "memory" | "network" | "disk" | "io" | "swap" | "load" | "latency" | "forwards" | "processes"
        ) && !widgets[..i].iter().any(|item| item.id == widget.id)
    })
}

struct Prefs {
    monitor_widgets: Vec<MonitorWidget>,
    pins: Pinned,
    language: LanguageChoice,
    ui_scale: u32,
    density: Option<Density>,
    theme: String,
    ui_font: Option<String>,
    reduce_motion: ReduceMotion,
    auto_collapse: bool,
    terminal_font: Option<String>,
    terminal_font_size: Option<u32>,
    scrollback: u32,
    osc52_write: bool,
    option_as_meta: bool,
    local_shell: LocalShell,
    transfer_notice: bool,
    update_auto_download: bool,
    update_hidden: Option<HiddenUpdate>,
    dns_renewals: Vec<crate::manage::DnsRenewal>,
    cert_notice: bool,
    costs: CostPrefs,
    command_bar: bool,
    file_opener: FileOpener,
    editor_app: Option<String>,
    editor_advanced: bool,
    files_follow: bool,
    files_show_hidden: bool,
    transfer_parallel: u32,
    transfer_rate: u32,
    transfer_conflict: ConflictPolicy,
    servers: Servers,
    monitor_enabled: bool,
    monitor_local: bool,
    monitor_limits: Limits,
    welcome_done: bool,
    auto_connect: bool,
    agent_hosts: Vec<Uuid>,
    restore_connections: bool,
    last_connections: Vec<Uuid>,
    latency_sources: HashMap<Uuid, u32>,
    overview_mode: OverviewMode,
    desktop_cards: bool,
    desktop_refresh_seconds: u32,
    windows_setup_key: Option<Uuid>,
    lock_idle_minutes: u32,
    lock_on_sleep: bool,
    recovery_saved: Option<String>,
    tables: BTreeMap<String, TableState>,
    layouts: BTreeMap<String, PageLayout>,
    shortcuts: Overrides,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl SettingsModel {
    pub fn state(&self) -> SettingsSnapshot {
        let languages = i18n::languages();
        let root = self.core.root_id();
        let state = self.store().state.lock().unwrap();
        SettingsSnapshot {
            language: state.prefs.language.clone(),
            languages,
            ui_scale: state.prefs.ui_scale,
            density: state.density(),
            theme: state.prefs.theme.clone(),
            themes: state
                .themes
                .iter()
                .enumerate()
                .map(|(i, theme)| ThemeOption {
                    name: theme.name.clone(),
                    title: if i == 0 { i18n::t("theme-builtin-dark") } else { theme.title.clone() },
                    valid: theme.valid,
                    group: state.plugin_of(&theme.name).map(|b| text::name(&b.package.manifest, &i18n::current())),
                })
                .collect(),
            ui_font: state.prefs.ui_font.clone().unwrap_or_default(),
            reduce_motion: state.prefs.reduce_motion,
            auto_collapse: state.prefs.auto_collapse,
            terminal_font: state.terminal_font(),
            terminal_font_size: state.terminal_font_size(),
            scrollback: state.prefs.scrollback,
            osc52_write: state.prefs.osc52_write,
            option_as_meta: state.prefs.option_as_meta,
            local_shell: state.prefs.local_shell,
            transfer_notice: state.prefs.transfer_notice,
            update_auto_download: state.prefs.update_auto_download,
            update_hidden: state.prefs.update_hidden.clone(),
            cert_notice: state.prefs.cert_notice,
            cost_reminder: state.prefs.costs.reminder,
            cost_lookup: state.prefs.costs.lookup,
            cost_currency: state.prefs.costs.currency.clone(),
            command_bar: state.prefs.command_bar,
            file_opener: state.prefs.file_opener,
            editor_app: state.prefs.editor_app.clone().unwrap_or_default(),
            editor_advanced: state.prefs.editor_advanced,
            auto_connect: state.prefs.auto_connect,
            restore_connections: state.prefs.restore_connections,
            desktop_refresh_seconds: state.prefs.desktop_refresh_seconds,
            lock_idle_minutes: state.prefs.lock_idle_minutes,
            lock_on_sleep: state.prefs.lock_on_sleep,
            recovery_saved: root.is_some() && state.prefs.recovery_saved == root,
            themes_error: state.themes_error.as_ref().map(|text| text.render(&i18n::current())),
        }
    }

    pub fn theme(&self) -> ThemeSnapshot {
        let state = self.store().state.lock().unwrap();
        ThemeSnapshot {
            colors: state.theme().color_list(),
            motion: theme::MOTION,
            elevation: theme::ELEVATION,
            metrics: theme::metrics(state.density(), state.prefs.ui_scale),
            fonts: Fonts {
                ui: state.prefs.ui_font.clone().map_or(FontRole::System, |name| FontRole::Family { name }),
                terminal_family: state.terminal_font(),
                terminal_size: state.terminal_font_size() as f32,
            },
        }
    }

    pub fn table(&self, table: String) -> Option<TableState> {
        self.store().table(&table)
    }

    pub fn layout(&self, page: String) -> Option<PageLayout> {
        self.store().state.lock().unwrap().prefs.layouts.get(&page).cloned()
    }

    pub async fn set_language(&self, language: LanguageChoice) -> Result<(), AppError> {
        let locale = self.core.locale();
        self.update(&MODELS, |state| {
            if let LanguageChoice::Tag { tag } = &language
                && !well_formed(tag)
            {
                return Err(Text::new("settings-language-invalid"));
            }
            i18n::set_language(&language, &locale);
            state.prefs.language = language;
            Ok(())
        })
        .await
    }

    pub async fn set_ui_scale(&self, scale: u32) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.ui_scale = round_scale(scale)).await
    }

    pub async fn zoom_in(&self) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.ui_scale = (prefs.ui_scale + SCALE_STEP).min(*UI_SCALE.end())).await
    }

    pub async fn zoom_out(&self) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.ui_scale = prefs.ui_scale.saturating_sub(SCALE_STEP).max(*UI_SCALE.start()))
            .await
    }

    pub async fn zoom_reset(&self) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.ui_scale = DEFAULT_SCALE).await
    }

    pub async fn terminal_zoom_in(&self) -> Result<(), AppError> {
        self.font_size(|size| size + 1).await
    }

    pub async fn terminal_zoom_out(&self) -> Result<(), AppError> {
        self.font_size(|size| size.saturating_sub(1)).await
    }

    pub async fn terminal_zoom_reset(&self) -> Result<(), AppError> {
        self.font_size(|_| DEFAULT_FONT_SIZE).await
    }

    pub async fn set_density(&self, density: Density) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.density = Some(density)).await
    }

    pub async fn set_theme(&self, name: String) -> Result<(), AppError> {
        let written = self.store().change(|state| {
            let theme = state
                .themes
                .iter()
                .find(|theme| theme.name == name)
                .ok_or(Text::new("settings-theme-not-found"))?;
            if !theme.valid {
                return Err(Text::new("settings-theme-invalid"));
            }
            state.prefs.theme = name;
            Ok(())
        })?;
        self.core.notify(ModelId::Settings);
        self.sessions.repaint();
        wait(written).await
    }

    pub async fn set_ui_font(&self, font: String) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.ui_font = (!font.is_empty()).then_some(font)).await
    }

    pub async fn set_reduce_motion(&self, motion: ReduceMotion) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.reduce_motion = motion).await
    }

    pub async fn set_auto_collapse(&self, on: bool) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.auto_collapse = on).await
    }

    pub async fn set_terminal_font(&self, font: String) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.terminal_font = Some(font)).await
    }

    pub async fn set_terminal_font_size(&self, size: u32) -> Result<(), AppError> {
        self.font_size(|_| size).await
    }

    pub async fn set_scrollback(&self, lines: u32) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.scrollback = lines.clamp(*SCROLLBACK.start(), *SCROLLBACK.end())).await
    }

    pub async fn set_osc52_write(&self, allowed: bool) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.osc52_write = allowed).await
    }

    pub async fn set_option_as_meta(&self, on: bool) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.option_as_meta = on).await
    }

    pub async fn set_local_shell(&self, shell: LocalShell) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.local_shell = shell).await
    }

    pub async fn set_file_opener(&self, opener: FileOpener) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.file_opener = opener).await
    }

    pub async fn set_cert_notice(&self, on: bool) -> Result<(), AppError> {
        let written = self.store().change(|state| {
            state.prefs.cert_notice = on;
            Ok(())
        })?;
        if !on {
            self.core.cert_watch.lock().unwrap().clear();
            self.core.notify(ModelId::CertAlerts);
        }
        self.core.notify(ModelId::Settings);
        wait(written).await
    }

    pub async fn set_cost_reminder(&self, days: Option<u16>) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.costs.reminder = offered_reminder(days)).await
    }

    pub async fn set_cost_lookup(&self, on: bool) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.costs.lookup = on).await
    }

    pub async fn set_cost_currency(&self, currency: CostCurrency) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.costs.currency = currency.offered()).await
    }

    pub fn currency_choices(&self) -> Vec<CurrencyChoice> {
        currency_choices(self.store().cost_currencies(&self.core.locale()).1, |_| true, i18n::current_tag())
    }

    pub async fn set_transfer_notice(&self, on: bool) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.transfer_notice = on).await
    }

    pub async fn set_update_auto_download(&self, on: bool) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.update_auto_download = on).await
    }

    pub async fn hide_update(&self, version: String) -> Result<(), AppError> {
        let at = update::now();
        self.prefs(|prefs| prefs.update_hidden = Some(HiddenUpdate { version, at })).await
    }

    pub fn monitor_local(&self) -> bool {
        self.store().monitor_local()
    }

    pub async fn set_monitor_local(&self, enabled: bool) -> Result<(), AppError> {
        let written = self.store().change(|state| {
            state.prefs.monitor_local = enabled;
            Ok(())
        })?;
        if self.monitor.reconcile() {
            self.core.notify_only(ModelId::Monitor);
        }
        self.core.notify(ModelId::Settings);
        wait(written).await
    }

    pub fn overview_mode(&self) -> OverviewMode {
        self.store().overview_mode()
    }

    pub fn set_overview_mode(&self, mode: OverviewMode) {
        drop(self.store().change(|state| {
            state.prefs.overview_mode = mode;
            Ok(())
        }));
        self.core.notify(ModelId::Settings);
    }

    /// Whether the overview shows Windows hosts as cards.
    pub fn desktop_cards(&self) -> bool {
        self.store().desktop_cards()
    }

    pub fn set_desktop_cards(&self, on: bool) {
        drop(self.store().change(|state| {
            state.prefs.desktop_cards = on;
            Ok(())
        }));
        self.core.notify(ModelId::Settings);
    }

    pub async fn set_desktop_refresh_seconds(&self, seconds: u32) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.desktop_refresh_seconds = desktop_refresh(seconds)).await
    }

    pub fn monitor_widgets(&self) -> Vec<MonitorWidget> {
        self.store().state.lock().unwrap().prefs.monitor_widgets.clone()
    }

    pub async fn set_monitor_widgets(&self, widgets: Option<Vec<MonitorWidget>>) -> Result<(), AppError> {
        let widgets = widgets.unwrap_or_else(default_widgets);
        if !valid_widgets(&widgets) {
            return Err(app_error(&Text::new("widgets-invalid")));
        }
        self.prefs(|prefs| prefs.monitor_widgets = widgets).await
    }

    pub fn quick_commands_error(&self) -> Option<String> {
        self.store()
            .state
            .lock()
            .unwrap()
            .quick_error
            .then(|| Text::new("quick-read-error").render(&i18n::current()))
    }

    pub async fn save_quick_command(&self, id: Option<String>, name: String, command: String, group: String, click: QuickClick) -> Result<(), AppError> {
        self.core.admit_unlocked()?;
        let name = name.trim().to_string();
        if name.is_empty() || command.trim().is_empty() || command.contains('\0') {
            return Err(app_error(&Text::new("quick-invalid")));
        }
        let group = group.trim().to_string();
        self.edit_quick(|items| {
            let modified = jiff::Timestamp::now().as_millisecond();
            if let Some(id) = id {
                let item = items.iter_mut().find(|item| item.id == id).ok_or_else(|| Text::new("quick-missing"))?;
                *item = QuickCommand {
                    id,
                    name,
                    command,
                    group,
                    click,
                    modified,
                };
            } else {
                let id = rokan_core::vault::open::random_uuid()
                    .map_err(|e| error_text(&BackendError::Vault(e)))?
                    .to_string();
                items.push(QuickCommand {
                    id,
                    name,
                    command,
                    group,
                    click,
                    modified,
                });
            }
            Ok(())
        })
        .await
    }

    pub async fn delete_quick_command(&self, id: String) -> Result<(), AppError> {
        self.core.admit_unlocked()?;
        self.edit_quick(|items| {
            items.retain(|item| item.id != id);
            Ok(())
        })
        .await
    }

    pub async fn move_quick_command(&self, id: String, target: String) -> Result<(), AppError> {
        self.core.admit_unlocked()?;
        self.edit_quick(|items| {
            let index = |key: &str| items.iter().position(|item| item.id == key).ok_or_else(|| Text::new("quick-missing"));
            let (from, to) = (index(&id)?, index(&target)?);
            if items[from].group != items[to].group {
                return Err(Text::new("quick-group-mismatch"));
            }
            let mut current = from;
            for step in 1..=from.abs_diff(to) {
                let i = if from < to { from + step } else { from - step };
                if items[i].group == items[from].group {
                    items.swap(current, i);
                    current = i;
                }
            }
            Ok(())
        })
        .await
    }

    pub async fn set_command_bar(&self, on: bool) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.command_bar = on).await
    }

    pub async fn set_editor_advanced(&self, on: bool) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.editor_advanced = on).await
    }

    pub async fn set_auto_connect(&self, on: bool) -> Result<(), AppError> {
        let saved = self.prefs(|prefs| prefs.auto_connect = on).await;
        self.background.refresh().await?;
        saved
    }

    pub async fn set_restore_connections(&self, on: bool) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.restore_connections = on).await
    }

    pub async fn set_lock_idle_minutes(&self, minutes: u32) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.lock_idle_minutes = idle_minutes(minutes)).await
    }

    pub async fn set_lock_on_sleep(&self, on: bool) -> Result<(), AppError> {
        self.prefs(|prefs| prefs.lock_on_sleep = on).await
    }

    pub async fn set_recovery_saved(&self, root_id: String) -> Result<(), AppError> {
        self.core.save_current_recovery(root_id).await
    }

    pub async fn set_editor_app(&self, path: String) -> Result<(), AppError> {
        self.update(&[ModelId::Settings], |state| {
            state.prefs.editor_app = match path.is_empty() {
                true => None,
                false if Path::new(&path).is_absolute() => Some(path),
                false => return Err(Text::new("error-file-invalid")),
            };
            Ok(())
        })
        .await
    }

    pub fn set_columns(&self, table: String, columns: Vec<ColumnState>) -> Arc<SettingsWrite> {
        self.columns(table, |_| columns)
    }

    pub fn edit_columns(&self, table: String, defs: Vec<ColumnDef>, edit: ColumnsEdit) -> Arc<SettingsWrite> {
        self.columns(table, |stored| edit.apply(defs, stored))
    }

    pub fn set_layout(&self, page: String, layout: PageLayout) -> Arc<SettingsWrite> {
        self.edit_layout(page, Vec::new(), LayoutEdit::Replace { layout })
    }

    pub fn edit_layout(&self, page: String, panels: Vec<PanelSlot>, edit: LayoutEdit) -> Arc<SettingsWrite> {
        self.submit(Queue::Layout, move |prefs| {
            let stored = prefs.layouts.get(&page);
            let next = edit.apply(stored.cloned(), panels);
            let changed = stored != Some(&next);
            prefs.layouts.insert(page, next);
            changed
        })
    }

    pub fn reset_layouts(&self) -> Arc<SettingsWrite> {
        self.submit(Queue::Reset, |prefs| {
            let changed = !prefs.layouts.is_empty();
            prefs.layouts.clear();
            changed
        })
    }

    pub fn shortcuts(&self) -> Vec<Shortcut> {
        self.store().state.lock().unwrap().shortcuts.clone()
    }

    pub fn shortcut(&self, action: ShortcutAction) -> Option<Shortcut> {
        self.store()
            .state
            .lock()
            .unwrap()
            .shortcuts
            .iter()
            .find(|s| s.action == action && !s.key.is_empty())
            .cloned()
    }

    pub fn listed_shortcuts(&self, registered: Vec<ShortcutAction>, global_only: bool) -> Vec<Shortcut> {
        self.store()
            .state
            .lock()
            .unwrap()
            .shortcuts
            .iter()
            .filter(|s| (!global_only || s.context == shortcuts::ShortcutContext::Global) && registered.contains(&s.action))
            .cloned()
            .collect()
    }

    pub fn check_shortcut(&self, action: ShortcutAction, key: String, modifiers: Vec<Modifier>) -> ShortcutCheck {
        if key.is_empty() {
            return ShortcutCheck::Refused {
                reason: Text::new("settings-shortcut-key").render(&i18n::current()),
            };
        }
        let state = self.store().state.lock().unwrap();
        match shortcuts::check(&state.shortcuts, action, &Keys::new(key, modifiers), std::env::consts::OS, &state.shifted) {
            Err(reason) => ShortcutCheck::Refused {
                reason: reason.render(&i18n::current()),
            },
            Ok(actions) if actions.is_empty() => ShortcutCheck::Allowed,
            Ok(actions) => ShortcutCheck::Conflict { actions },
        }
    }

    pub fn check_shortcut_reset(&self, action: ShortcutAction) -> ShortcutCheck {
        let default = shortcuts::shortcuts().into_iter().find(|s| s.action == action).unwrap();
        if default.key.is_empty() {
            return ShortcutCheck::Allowed;
        }
        self.check_shortcut(action, default.key, default.modifiers)
    }

    pub async fn set_shortcut(&self, action: ShortcutAction, key: String, modifiers: Vec<Modifier>) -> Result<(), AppError> {
        let keys = Keys::new(key, modifiers);
        save_change(&self.core, |state| {
            let overrides = &mut state.prefs.shortcuts;
            for other in shortcuts::check(&state.shortcuts, action, &keys, std::env::consts::OS, &state.shifted)? {
                shortcuts::assign(overrides, other, None);
            }
            shortcuts::assign(overrides, action, (!keys.key.is_empty()).then_some(keys));
            let next = shortcuts::effective(overrides, std::env::consts::OS, &state.shifted);
            let changed = state.shortcuts != next;
            state.shortcuts = next;
            Ok(changed)
        })
        .await
    }

    pub async fn reset_shortcuts(&self) -> Result<(), AppError> {
        save_change(&self.core, |state| {
            state.prefs.shortcuts.clear();
            let next = shortcuts::effective(&state.prefs.shortcuts, std::env::consts::OS, &state.shifted);
            let changed = state.shortcuts != next;
            state.shortcuts = next;
            Ok(changed)
        })
        .await
    }
}

impl SettingsModel {
    pub fn quick_commands(&self) -> Vec<QuickCommand> {
        self.core.snapshot(|| self.store().quick_commands(), Vec::clear)
    }

    pub(crate) fn new(core: Arc<Core>, sessions: Arc<Sessions>, monitor: Arc<crate::monitor::Monitor>, background: Arc<Background>) -> SettingsModel {
        SettingsModel {
            core,
            background,
            sessions,
            monitor,
            edits: Default::default(),
        }
    }

    pub fn palette(&self) -> Palette {
        self.store().palette()
    }

    pub fn map_shifted_symbols(&self, candidate: Option<&str>, reset: bool, map: impl Fn(&str) -> Option<String>) {
        let mut state = self.store().state.lock().unwrap();
        let State { prefs, shifted, .. } = &mut *state;
        let mut changed = reset;
        if reset {
            shifted.clear();
            for c in ('!'..='~').filter(|c| !c.is_ascii_alphabetic()) {
                let key = c.to_string();
                if let Some(value) = map(&key) {
                    shifted.insert(key, value);
                }
            }
        }
        for key in prefs.shortcuts.values().flatten().map(|v| v.key.as_str()).chain(candidate) {
            if !key.is_ascii()
                && !shifted.contains_key(key)
                && let Some(value) = map(&key.to_lowercase())
            {
                shifted.insert(key.to_owned(), value);
                changed = true;
            }
        }
        if changed {
            state.shortcuts = shortcuts::effective(&state.prefs.shortcuts, std::env::consts::OS, &state.shifted);
        }
    }

    fn store(&self) -> &Store {
        &self.core.settings
    }

    fn columns(&self, table: String, edit: impl FnOnce(&[ColumnState]) -> Vec<ColumnState> + Send + 'static) -> Arc<SettingsWrite> {
        self.submit(Queue::Table(table.clone()), move |prefs| {
            let new = !prefs.tables.contains_key(&table);
            let state = prefs.tables.entry(table).or_default();
            let columns = edit(&state.columns);
            let changed = new || state.columns != columns;
            state.columns = columns;
            changed
        })
    }

    fn submit(&self, queue: Queue, edit: impl FnOnce(&mut Prefs) -> bool + Send + 'static) -> Arc<SettingsWrite> {
        let (done, result) = watch::channel(Ok(()));
        let write = Arc::new(SettingsWrite { result });
        let edits = self.edits.clone();
        let (previous, generation) = {
            let mut queues = edits.lock().unwrap();
            match queue {
                Queue::Table(table) => (queues.tables.insert(table, write.clone()), None),
                Queue::Layout => (queues.layout.replace(write.clone()), Some(queues.generation)),
                Queue::Reset => {
                    queues.generation += 1;
                    (queues.layout.replace(write.clone()), None)
                }
            }
        };
        let core = self.core.clone();
        self.core.spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.wait().await;
            }
            let result = if generation.is_some_and(|g| g != edits.lock().unwrap().generation) {
                Ok(())
            } else {
                save_change(&core, |state| Ok(edit(&mut state.prefs))).await
            };
            let _ = done.send(result);
        });
        write
    }

    async fn edit_quick(&self, edit: impl FnOnce(&mut Vec<QuickCommand>) -> Result<(), Text>) -> Result<(), AppError> {
        let _commit = self.core.root_commit().await;
        self.core.admit_unlocked()?;
        let _working = self.core.busy.start();
        let mut items = {
            let state = self.store().state.lock().unwrap();
            if state.quick_error {
                return Err(app_error(&Text::new("quick-read-error")));
            }
            state.quick.clone()
        };
        edit(&mut items).map_err(|e| app_error(&e))?;
        self.core
            .backend
            .save_quick_commands(json!(items).to_string().into_bytes())
            .await
            .map_err(|e| failed(&e))?;
        self.store().state.lock().unwrap().quick = items;
        self.core.notify(ModelId::Settings);
        Ok(())
    }

    async fn update(&self, models: &[ModelId], edit: impl FnOnce(&mut State) -> Result<(), Text>) -> Result<(), AppError> {
        let written = self.store().change(edit)?;
        self.core.notify_many(models);
        wait(written).await
    }

    async fn prefs(&self, edit: impl FnOnce(&mut Prefs)) -> Result<(), AppError> {
        self.update(&[ModelId::Settings], |state| {
            edit(&mut state.prefs);
            Ok(())
        })
        .await
    }

    async fn font_size(&self, size: impl FnOnce(u32) -> u32) -> Result<(), AppError> {
        self.update(&[ModelId::Settings], |state| {
            state.prefs.terminal_font_size = Some(size(state.terminal_font_size()).clamp(*FONT_SIZE.start(), *FONT_SIZE.end()));
            Ok(())
        })
        .await
    }
}

impl Store {
    pub(crate) fn dns_renewals(&self) -> Vec<crate::manage::DnsRenewal> {
        self.state.lock().unwrap().prefs.dns_renewals.clone()
    }
    pub(crate) async fn edit_dns(&self, edit: impl FnOnce(&mut Vec<crate::manage::DnsRenewal>)) -> Result<(), AppError> {
        let written = self.change(|state| {
            edit(&mut state.prefs.dns_renewals);
            Ok(())
        })?;
        wait(written).await
    }

    pub(crate) fn new(backend: Arc<dyn Backend>, runtime: &Handle, busy: Arc<Busy>) -> Store {
        let (writer, mut queue) = mpsc::unbounded_channel::<Job>();
        let state = Arc::new(Mutex::new(State {
            closed: false,
            loaded: false,
            prefs: Prefs::read(None),
            shortcuts: shortcuts::shortcuts(),
            shifted: Default::default(),
            quick: Vec::new(),
            quick_error: true,
            themes: vec![Theme::builtin()],
            themes_error: None,
            plugins: Vec::new(),
            boot: Vec::new(),
            recorded: 0,
            recovery_pending: None,
        }));
        let committed = state.clone();
        let saver = backend.clone();
        runtime.spawn(async move {
            while let Some(mut job) = queue.recv().await {
                match &job.pins {
                    Some(pins) => pins.write(&mut job.document),
                    None => committed.lock().unwrap().prefs.pins.write(&mut job.document),
                }
                let saved = saver.save_settings(job.document.to_string().into_bytes()).await;
                if saved.is_ok()
                    && let Some(pins) = job.pins
                {
                    committed.lock().unwrap().prefs.pins = pins;
                }
                drop(job.working);
                let _ = job.done.send(saved);
            }
        });
        Store {
            listeners: Default::default(),
            backend,
            busy,
            state,
            writer,
        }
    }

    pub(crate) fn quick_commands(&self) -> Vec<QuickCommand> {
        self.state.lock().unwrap().quick.clone()
    }

    pub(crate) fn clear_quick(&self) {
        let mut state = self.state.lock().unwrap();
        state.quick.clear();
        state.quick_error = true;
    }

    pub(crate) async fn load_quick(&self) {
        let mut items = Vec::new();
        let mut ids = std::collections::HashSet::new();
        let mut error = false;
        let records = match self.backend.quick_commands().await {
            Ok(Some(bytes)) => serde_json::from_slice::<Vec<Value>>(&bytes).ok(),
            Ok(None) => Some(Vec::new()),
            Err(_) => None,
        };
        if let Some(records) = records {
            for raw in records {
                match serde_json::from_value::<QuickCommand>(raw) {
                    Ok(item)
                        if Uuid::parse_str(&item.id).is_ok()
                            && !item.name.trim().is_empty()
                            && !item.command.trim().is_empty()
                            && !item.command.contains('\0')
                            && ids.insert(item.id.clone()) =>
                    {
                        items.push(item)
                    }
                    _ => error = true,
                }
            }
        } else {
            error = true;
        }
        let mut state = self.state.lock().unwrap();
        state.quick = items;
        state.quick_error = error;
    }

    pub(crate) fn loaded(&self) -> bool {
        self.state.lock().unwrap().loaded
    }

    pub(crate) fn load(&self, bytes: Option<Vec<u8>>, files: BResult<Vec<ThemeFile>>, plugins: Vec<Arc<Bundle>>, system: &SystemInfo) {
        let (files, themes_error) = match files {
            Ok(files) => (files, None),
            Err(e) => (Vec::new(), Some(error_text(&e))),
        };
        let builtin = Theme::builtin();
        let users: Vec<Theme> = files
            .iter()
            .filter(|file| file.name != builtin.name)
            .map(|file| Theme::parse(&file.name, file.bytes.as_deref().unwrap_or_default(), &builtin.colors))
            .collect();
        let mut themes: Vec<Theme> = std::iter::once(builtin).chain(users).collect();
        add_themes(&mut themes, &plugins);
        let prefs = Prefs::read(bytes.as_deref());
        let mut state = self.state.lock().unwrap();
        let _language = i18n::set_language(&prefs.language, &system.locale);
        #[cfg(any(test, feature = "mock"))]
        self.backend.mock_language(_language);
        self.backend.limit_transfers(per_second(prefs.transfer_rate));
        *state = State {
            quick: Vec::new(),
            quick_error: true,
            closed: state.closed,
            loaded: true,
            boot: prefs.last_connections.clone(),
            recorded: state.recorded,
            recovery_pending: None,
            shortcuts: shortcuts::effective(&prefs.shortcuts, std::env::consts::OS, &state.shifted),
            shifted: std::mem::take(&mut state.shifted),
            prefs,
            themes,
            themes_error,
            plugins,
        };
    }

    pub(crate) fn theme_name(&self) -> String {
        self.state.lock().unwrap().theme().name.clone()
    }

    pub(crate) fn use_plugins(&self, plugins: Vec<Arc<Bundle>>, removed: Option<&str>) -> Option<Written> {
        let mut state = self.state.lock().unwrap();
        state.themes.retain(|theme| !theme.name.contains('/'));
        add_themes(&mut state.themes, &plugins);
        state.plugins = plugins;
        let chosen = state.prefs.theme.split_once('/').map(|(plugin, _)| plugin);
        if !state.loaded || state.closed || chosen.is_none() || chosen != removed {
            return None;
        }
        state.prefs.theme = state.themes[0].name.clone();
        Some(self.queue(&state))
    }

    pub(crate) fn plugin_groups(&self) -> Vec<QuickGroup> {
        let lang = i18n::current();
        let state = self.state.lock().unwrap();
        let group = |b: &Arc<Bundle>| {
            let m = &b.package.manifest;
            let title = text::name(m, &lang);
            let items = m.commands.iter().enumerate().map(|(i, c)| QuickCommand {
                id: format!("{}/{i}", m.id),
                name: text::local(&c.name, &lang),
                command: c.command.clone(),
                group: title.clone(),
                click: QuickClick::Fill,
                modified: 0,
            });
            QuickGroup {
                name: format!("plugin:{}", m.id),
                items: items.collect(),
                title,
                plugin: true,
            }
        };
        state.plugins.iter().map(group).filter(|group| !group.items.is_empty()).collect()
    }

    pub(crate) fn palette(&self) -> Palette {
        self.state.lock().unwrap().theme().palette
    }

    pub(crate) fn scrollback(&self) -> u32 {
        self.state.lock().unwrap().prefs.scrollback
    }

    pub(crate) fn osc52_write(&self) -> bool {
        self.state.lock().unwrap().prefs.osc52_write
    }

    pub(crate) fn local_shell(&self) -> LocalShell {
        self.state.lock().unwrap().prefs.local_shell
    }

    pub(crate) fn file_opener(&self) -> FileOpener {
        self.state.lock().unwrap().prefs.file_opener
    }

    pub(crate) fn files_follow(&self) -> bool {
        self.state.lock().unwrap().prefs.files_follow
    }

    pub(crate) fn set_files_follow(&self, on: bool) -> Result<Written, AppError> {
        self.change(|state| {
            state.prefs.files_follow = on;
            Ok(())
        })
    }

    pub(crate) fn files_show_hidden(&self) -> bool {
        self.state.lock().unwrap().prefs.files_show_hidden
    }

    pub(crate) fn set_files_show_hidden(&self, on: bool) -> Result<Written, AppError> {
        self.change(|state| {
            state.prefs.files_show_hidden = on;
            Ok(())
        })
    }

    pub(crate) fn transfer_parallel(&self) -> u32 {
        self.state.lock().unwrap().prefs.transfer_parallel
    }

    pub(crate) fn set_transfer_parallel(&self, files: u32) -> Result<Written, AppError> {
        self.change(|state| {
            state.prefs.transfer_parallel = files.clamp(*PARALLEL.start(), *PARALLEL.end());
            Ok(())
        })
    }

    pub(crate) fn transfer_rate(&self) -> u32 {
        self.state.lock().unwrap().prefs.transfer_rate
    }

    pub(crate) fn set_transfer_rate(&self, megabytes: u32) -> Result<Written, AppError> {
        self.change(|state| {
            state.prefs.transfer_rate = megabytes;
            self.backend.limit_transfers(per_second(megabytes));
            Ok(())
        })
    }

    pub(crate) fn transfer_conflict(&self) -> ConflictPolicy {
        self.state.lock().unwrap().prefs.transfer_conflict
    }

    pub(crate) fn set_transfer_conflict(&self, policy: ConflictPolicy) -> Result<Written, AppError> {
        self.change(|state| {
            state.prefs.transfer_conflict = policy;
            Ok(())
        })
    }

    pub(crate) fn servers(&self) -> Servers {
        self.state.lock().unwrap().prefs.servers
    }

    pub(crate) fn edit_servers(&self, edit: impl FnOnce(&mut Servers)) -> Result<Written, AppError> {
        self.change(|state| {
            edit(&mut state.prefs.servers);
            Ok(())
        })
    }

    pub(crate) async fn apply_servers(&self) -> Result<(), AppError> {
        let _guard = self.listeners.lock().await;
        let s = self.servers();
        self.backend
            .configure_servers(s.mcp_enabled.then_some(s.mcp_port), s.cli_enabled)
            .await
            .map_err(|e| failed(&e))
    }

    pub(crate) fn recovery_saved(&self, root: &str) -> bool {
        self.state.lock().unwrap().prefs.recovery_saved.as_deref() == Some(root)
    }

    pub(crate) fn monitor_local(&self) -> bool {
        self.state.lock().unwrap().prefs.monitor_local
    }

    pub(crate) fn windows_setup_key(&self) -> Option<Uuid> {
        self.state.lock().unwrap().prefs.windows_setup_key
    }

    pub(crate) fn set_windows_setup_key(&self, key: Option<Uuid>) {
        drop(self.change(|state| {
            state.prefs.windows_setup_key = key;
            Ok(())
        }));
    }

    pub(crate) fn overview_mode(&self) -> OverviewMode {
        self.state.lock().unwrap().prefs.overview_mode
    }

    pub(crate) fn desktop_cards(&self) -> bool {
        self.state.lock().unwrap().prefs.desktop_cards
    }

    pub(crate) fn desktop_refresh_seconds(&self) -> u32 {
        self.state.lock().unwrap().prefs.desktop_refresh_seconds
    }

    pub(crate) fn transfer_notice(&self) -> bool {
        self.state.lock().unwrap().prefs.transfer_notice
    }

    pub(crate) fn cert_notice(&self) -> bool {
        self.state.lock().unwrap().prefs.cert_notice
    }

    pub(crate) fn cost_reminder(&self) -> Option<u16> {
        self.state.lock().unwrap().prefs.costs.reminder
    }

    pub(crate) fn cost_lookup(&self) -> bool {
        self.state.lock().unwrap().prefs.costs.lookup
    }

    pub(crate) fn cost_currencies(&self, locale: &str) -> (&'static str, Option<&'static Currency>) {
        let prefs = &self.state.lock().unwrap().prefs;
        prefs.costs.currencies(&prefs.language, locale)
    }

    pub(crate) fn monitor_enabled(&self) -> bool {
        self.state.lock().unwrap().prefs.monitor_enabled
    }

    pub(crate) fn set_monitor_enabled(&self, enabled: bool) -> Result<(bool, Written), AppError> {
        self.change_with(|state| Ok(std::mem::replace(&mut state.prefs.monitor_enabled, enabled) != enabled))
            .map_err(|text| app_error(&text))
    }

    pub(crate) fn monitor_limits(&self) -> Limits {
        self.state.lock().unwrap().prefs.monitor_limits
    }

    pub(crate) fn edit_monitor_limits(&self, edit: impl FnOnce(&mut Limits)) -> Result<(Limits, Limits, Written), Text> {
        let ((before, after), written) = self.change_with(|state| {
            let before = state.prefs.monitor_limits;
            let mut limits = before;
            edit(&mut limits);
            state.prefs.monitor_limits = Limits {
                cpu: limits.cpu.min(MAX_LIMIT),
                memory: limits.memory.min(MAX_LIMIT),
                disk: limits.disk.min(MAX_LIMIT),
            };
            Ok((before, state.prefs.monitor_limits))
        })?;
        Ok((before, after, written))
    }

    pub(crate) fn pinned(&self) -> Pinned {
        self.state.lock().unwrap().prefs.pins.clone()
    }

    pub(crate) fn edit_pins(&self, edit: impl FnOnce(&mut Pinned) -> Result<(), Text>) -> Result<Option<Written>, Text> {
        let state = self.state.lock().unwrap();
        if !state.loaded || state.closed {
            return Err(error_text(&BackendError::Unavailable));
        }
        let mut next = state.prefs.pins.clone();
        edit(&mut next)?;
        Ok((next != state.prefs.pins).then(|| self.enqueue(&state, Some(next))))
    }

    pub(crate) fn welcome_done(&self) -> bool {
        self.state.lock().unwrap().prefs.welcome_done
    }

    pub(crate) fn finish_welcome(&self) -> Result<Written, AppError> {
        self.change(|state| {
            state.prefs.welcome_done = true;
            Ok(())
        })
    }

    pub(crate) fn record_connections(&self, seq: u64, connections: Vec<Uuid>) {
        let mut state = self.state.lock().unwrap();
        if !state.loaded || state.closed || seq <= state.recorded {
            return;
        }
        state.recorded = seq;
        if state.prefs.last_connections == connections {
            return;
        }
        state.prefs.last_connections = connections;
        drop(self.queue(&state));
    }

    /// The hosts that connect automatically.
    pub(crate) fn auto_connected(&self) -> Vec<Uuid> {
        let state = self.state.lock().unwrap();
        if state.prefs.auto_connect {
            state.prefs.agent_hosts.clone()
        } else {
            Vec::new()
        }
    }

    pub(crate) fn record_agents(&self, hosts: &[Uuid], installed: bool) {
        let mut state = self.state.lock().unwrap();
        if !state.loaded || state.closed {
            return;
        }
        let known = &mut state.prefs.agent_hosts;
        let before = known.len();
        known.retain(|id| !hosts.contains(id));
        if installed {
            known.extend(hosts);
        }
        if known.len() != before {
            drop(self.queue(&state));
        }
    }

    pub(crate) fn latency_source(&self, host: Uuid) -> Option<u32> {
        self.state.lock().unwrap().prefs.latency_sources.get(&host).copied()
    }

    pub(crate) fn set_latency_source(&self, host: Uuid, target: Option<u32>) {
        drop(self.change(|state| {
            let sources = &mut state.prefs.latency_sources;
            match target {
                Some(id) => sources.insert(host, id),
                None => sources.remove(&host),
            };
            Ok(())
        }));
    }

    pub(crate) async fn acknowledge(&self, root_id: String) -> BResult<()> {
        let written = {
            let mut state = self.state.lock().unwrap();
            if !state.loaded || state.closed {
                return Err(BackendError::Unavailable);
            }
            if state.recovery_pending.is_none() && state.prefs.recovery_saved.as_ref() == Some(&root_id) {
                return Ok(());
            }
            state.recovery_pending = Some(root_id.clone());
            self.queue(&state)
        };
        let result = written.await.unwrap_or(Err(BackendError::Unavailable));
        let mut state = self.state.lock().unwrap();
        if state.recovery_pending.as_ref() == Some(&root_id) {
            state.recovery_pending = None;
            if result.is_ok() {
                state.prefs.recovery_saved = Some(root_id);
            }
        }
        result
    }

    pub(crate) fn take_restore(&self) -> Vec<Uuid> {
        let mut state = self.state.lock().unwrap();
        let boot = std::mem::take(&mut state.boot);
        if state.prefs.restore_connections { boot } else { Vec::new() }
    }

    pub(crate) fn table(&self, table: &str) -> Option<TableState> {
        self.state.lock().unwrap().prefs.tables.get(table).cloned()
    }

    pub(crate) fn edit_table(&self, table: &str, edit: impl FnOnce(&mut TableState)) -> Result<Written, AppError> {
        self.change(|state| {
            edit(state.prefs.tables.entry(table.to_owned()).or_default());
            Ok(())
        })
    }

    fn change(&self, edit: impl FnOnce(&mut State) -> Result<(), Text>) -> Result<Written, AppError> {
        self.change_with(edit).map(|((), written)| written).map_err(|text| app_error(&text))
    }

    fn change_with<T>(&self, edit: impl FnOnce(&mut State) -> Result<T, Text>) -> Result<(T, Written), Text> {
        let mut state = self.state.lock().unwrap();
        if !state.loaded || state.closed {
            return Err(error_text(&BackendError::Unavailable));
        }
        let value = edit(&mut state)?;
        Ok((value, self.queue(&state)))
    }

    fn queue(&self, state: &State) -> Written {
        self.enqueue(state, None)
    }

    fn enqueue(&self, state: &State, pins: Option<Pinned>) -> Written {
        let (done, written) = oneshot::channel();
        let _ = self.writer.send(Job {
            document: state.prefs.base_document(state.recovery_pending.as_ref()),
            pins,
            done,
            working: self.busy.start(),
        });
        written
    }

    pub(crate) fn close(&self) {
        self.state.lock().unwrap().closed = true;
    }

    pub(crate) fn has_custom_prefs(&self) -> bool {
        let doc = self.document();
        let defaults = Prefs::read(None).document(None);
        PORTABLE.iter().any(|key| doc.get(*key) != defaults.get(*key))
    }

    pub(crate) fn portable_prefs(&self) -> Vec<u8> {
        let doc = self.document();
        let portable: Map<String, Value> = PORTABLE
            .iter()
            .map(|key| ((*key).to_owned(), doc.get(*key).cloned().unwrap_or(Value::Null)))
            .collect();
        Value::Object(portable).to_string().into_bytes()
    }

    pub(crate) fn merged_for_restore(&self, portable: &[u8], same_root: bool) -> Result<Vec<u8>, AppError> {
        let Ok(portable) = serde_json::from_slice::<Map<String, Value>>(portable) else {
            return Err(app_error(&Text::new("error-backup-damaged")));
        };
        let mut doc = self.document();
        for key in PORTABLE {
            match portable.get(key) {
                Some(Value::Null) => {
                    doc.remove(key);
                }
                Some(value) => {
                    doc.insert(key.to_owned(), value.clone());
                }
                None => {}
            }
        }
        doc.insert("welcome_done".into(), Value::Bool(true));
        doc.insert("last_connections".into(), json!([]));
        doc.insert("pinned_hosts".into(), json!([]));
        doc.insert("agent_hosts".into(), json!([]));
        if !same_root {
            doc.remove("dns_renewals");
            doc.remove("recovery_saved");
        }
        Ok(Value::Object(doc).to_string().into_bytes())
    }

    fn document(&self) -> Map<String, Value> {
        let state = self.state.lock().unwrap();
        state.prefs.document(state.recovery_pending.as_ref())
    }
}

async fn save_change(core: &Core, edit: impl FnOnce(&mut State) -> Result<bool, Text>) -> Result<(), AppError> {
    let (changed, written) = core.settings.change_with(edit).map_err(|text| app_error(&text))?;
    if changed {
        core.notify(ModelId::Settings);
    }
    wait(written).await
}

pub(crate) async fn wait(written: Written) -> Result<(), AppError> {
    written.await.unwrap_or(Err(BackendError::Unavailable)).map_err(|e| failed(&e))
}

fn add_themes(themes: &mut Vec<Theme>, plugins: &[Arc<Bundle>]) {
    let base = themes[0].colors;
    themes.extend(plugins.iter().flat_map(|b| Theme::of_plugin(b, &base)));
}

impl State {
    fn plugin_of(&self, theme: &str) -> Option<&Arc<Bundle>> {
        let (id, _) = theme.split_once('/')?;
        self.plugins.iter().find(|b| b.package.manifest.id == id)
    }

    fn theme(&self) -> &Theme {
        self.themes
            .iter()
            .find(|theme| theme.valid && theme.name == self.prefs.theme)
            .unwrap_or(&self.themes[0])
    }

    fn density(&self) -> Density {
        self.prefs.density.or(self.theme().density).unwrap_or(Density::Compact)
    }

    fn terminal_font(&self) -> String {
        self.prefs
            .terminal_font
            .clone()
            .or_else(|| self.theme().terminal_font.clone())
            .unwrap_or_else(|| DEFAULT_FONT.to_owned())
    }

    fn terminal_font_size(&self) -> u32 {
        self.prefs.terminal_font_size.or(self.theme().terminal_font_size).unwrap_or(DEFAULT_FONT_SIZE)
    }
}

impl Prefs {
    fn read(bytes: Option<&[u8]>) -> Prefs {
        let doc = bytes
            .and_then(|bytes| serde_json::from_slice::<Map<String, Value>>(bytes).ok())
            .filter(|doc| doc.get("format").and_then(Value::as_u64) == Some(1))
            .unwrap_or_default();
        Prefs {
            pins: Pinned::read(&doc),
            language: field::<String>(&doc, "language")
                .filter(|tag| well_formed(tag))
                .map_or(LanguageChoice::System, |tag| LanguageChoice::Tag { tag }),
            ui_scale: field(&doc, "ui_scale")
                .filter(|scale| UI_SCALE.contains(scale))
                .map_or(DEFAULT_SCALE, round_scale),
            density: field(&doc, "density"),
            theme: field(&doc, "theme").unwrap_or_else(|| "dark".to_owned()),
            ui_font: field::<String>(&doc, "ui_font").filter(|font| !font.is_empty()),
            reduce_motion: field(&doc, "reduce_motion").unwrap_or(ReduceMotion::System),
            auto_collapse: field(&doc, "auto_collapse").unwrap_or(true),
            terminal_font: field(&doc, "terminal_font"),
            terminal_font_size: field(&doc, "terminal_font_size").filter(|size| FONT_SIZE.contains(size)),
            scrollback: field(&doc, "scrollback")
                .filter(|lines| SCROLLBACK.contains(lines))
                .unwrap_or(DEFAULT_SCROLLBACK),
            osc52_write: field(&doc, "osc52_write").unwrap_or(true),
            option_as_meta: field(&doc, "option_as_meta").unwrap_or(false),
            local_shell: field(&doc, "local_shell").unwrap_or_default(),
            transfer_notice: field(&doc, "transfer_notice").unwrap_or(true),
            update_auto_download: field(&doc, "update_auto_download").unwrap_or(false),
            update_hidden: field(&doc, "update_hidden"),
            dns_renewals: field(&doc, "dns_renewals").unwrap_or_default(),
            cert_notice: field(&doc, "cert_notice").unwrap_or(true),
            costs: CostPrefs::read(&doc),
            monitor_widgets: field::<Vec<MonitorWidget>>(&doc, "monitor_widgets")
                .filter(|items| valid_widgets(items))
                .unwrap_or_else(default_widgets),
            command_bar: field(&doc, "command_bar").unwrap_or(true),
            file_opener: field(&doc, "file_opener").unwrap_or_default(),
            editor_app: field::<String>(&doc, "editor_app").filter(|path| Path::new(path).is_absolute()),
            editor_advanced: field(&doc, "editor_advanced").unwrap_or(false),
            files_follow: field(&doc, "files_follow").unwrap_or(true),
            files_show_hidden: field(&doc, "files_show_hidden").unwrap_or(false),
            transfer_parallel: field(&doc, "transfer_parallel").map_or(DEFAULT_PARALLEL, |files: u32| files.clamp(*PARALLEL.start(), *PARALLEL.end())),
            transfer_rate: field(&doc, "transfer_rate").unwrap_or(0),
            transfer_conflict: field(&doc, "transfer_conflict").unwrap_or(ConflictPolicy::Ask),
            servers: Servers {
                mcp_enabled: field(&doc, "mcp_enabled").unwrap_or(false),
                cli_enabled: field(&doc, "cli_enabled").unwrap_or(false),
                mcp_port: field(&doc, "mcp_port").unwrap_or(47181),
            },
            monitor_local: field(&doc, "monitor_local").unwrap_or(true),
            monitor_enabled: field(&doc, "monitor_enabled").unwrap_or(true),
            monitor_limits: Limits {
                cpu: limit(&doc, "monitor_cpu_limit"),
                memory: limit(&doc, "monitor_memory_limit"),
                disk: limit(&doc, "monitor_disk_limit"),
            },
            welcome_done: field(&doc, "welcome_done").unwrap_or(false),
            auto_connect: field(&doc, "auto_connect").unwrap_or(true),
            agent_hosts: field(&doc, "agent_hosts").unwrap_or_default(),
            restore_connections: field(&doc, "restore_connections").unwrap_or(false),
            last_connections: field(&doc, "last_connections").unwrap_or_default(),
            latency_sources: field(&doc, "latency_sources").unwrap_or_default(),
            overview_mode: field(&doc, "overview_mode").unwrap_or_default(),
            desktop_cards: field(&doc, "desktop_cards").unwrap_or(true),
            desktop_refresh_seconds: field(&doc, "desktop_refresh_seconds").map_or(DEFAULT_DESKTOP_REFRESH, desktop_refresh),
            windows_setup_key: field(&doc, "windows_setup_key"),
            lock_idle_minutes: field(&doc, "lock_idle_minutes").map_or(0, idle_minutes),
            lock_on_sleep: field(&doc, "lock_on_sleep").unwrap_or(true),
            recovery_saved: field(&doc, "recovery_saved"),
            tables: entries(&doc, "tables"),
            layouts: entries(&doc, "layouts"),
            shortcuts: entries::<Option<Keys>>(&doc, "shortcuts")
                .into_iter()
                .filter_map(|(action, keys)| {
                    let action = ShortcutAction::deserialize(Value::String(action)).ok()?;
                    Some((action, keys.map(|keys| Keys::new(keys.key, keys.modifiers))))
                })
                .collect(),
        }
    }

    fn document(&self, recovery_pending: Option<&String>) -> Map<String, Value> {
        let mut doc = self.base_document(recovery_pending);
        self.pins.write(&mut doc);
        match doc {
            Value::Object(map) => map,
            _ => unreachable!(),
        }
    }

    fn base_document(&self, recovery_pending: Option<&String>) -> Value {
        let language = match &self.language {
            LanguageChoice::System => "system",
            LanguageChoice::Tag { tag } => tag,
        };
        let mut doc = json!({
            "format": 1,
            "language": language,
            "ui_scale": self.ui_scale,
            "theme": self.theme,
            "reduce_motion": self.reduce_motion,
            "auto_collapse": self.auto_collapse,
            "scrollback": self.scrollback,
            "osc52_write": self.osc52_write,
            "option_as_meta": self.option_as_meta,
            "local_shell": self.local_shell,
            "transfer_notice": self.transfer_notice,
            "update_auto_download": self.update_auto_download,
            "dns_renewals": self.dns_renewals, "cert_notice": self.cert_notice,
            "monitor_widgets": self.monitor_widgets,
            "command_bar": self.command_bar,
            "editor_advanced": self.editor_advanced,
            "files_follow": self.files_follow,
            "files_show_hidden": self.files_show_hidden,
            "transfer_parallel": self.transfer_parallel,
            "transfer_rate": self.transfer_rate,
            "transfer_conflict": self.transfer_conflict,
            "mcp_enabled": self.servers.mcp_enabled,
            "mcp_port": self.servers.mcp_port,
            "cli_enabled": self.servers.cli_enabled,
            "monitor_enabled": self.monitor_enabled,
            "monitor_local": self.monitor_local,
            "monitor_cpu_limit": self.monitor_limits.cpu,
            "monitor_memory_limit": self.monitor_limits.memory,
            "monitor_disk_limit": self.monitor_limits.disk,
            "welcome_done": self.welcome_done,
            "restore_connections": self.restore_connections,
            "last_connections": self.last_connections,
            "latency_sources": self.latency_sources,
            "overview_mode": self.overview_mode,
            "desktop_cards": self.desktop_cards,
            "lock_idle_minutes": self.lock_idle_minutes,
            "lock_on_sleep": self.lock_on_sleep,
            "tables": self.tables,
            "layouts": self.layouts,
            "shortcuts": self.shortcuts,
        });
        // One more key in the json! above exceeds the recursion limit of the compiler.
        doc["file_opener"] = json!(self.file_opener);
        doc["auto_connect"] = self.auto_connect.into();
        doc["agent_hosts"] = json!(self.agent_hosts);
        doc["desktop_refresh_seconds"] = self.desktop_refresh_seconds.into();
        let chosen = [
            ("density", self.density.map(|density| json!(density))),
            ("ui_font", self.ui_font.clone().map(Value::from)),
            ("terminal_font", self.terminal_font.clone().map(Value::from)),
            ("terminal_font_size", self.terminal_font_size.map(Value::from)),
            ("windows_setup_key", self.windows_setup_key.map(|id| json!(id))),
            ("editor_app", self.editor_app.clone().map(Value::from)),
            ("update_hidden", self.update_hidden.as_ref().map(|hidden| json!(hidden))),
            ("recovery_saved", recovery_pending.or(self.recovery_saved.as_ref()).cloned().map(Value::from)),
        ];
        for (key, value) in chosen {
            if let Some(value) = value {
                doc[key] = value;
            }
        }
        self.costs.write(&mut doc);
        doc
    }
}

fn well_formed(tag: &str) -> bool {
    tag != "system"
        && tag
            .parse::<LanguageIdentifier>()
            .is_ok_and(|id| !id.language.is_empty() && id.to_string().eq_ignore_ascii_case(tag))
}

fn idle_minutes(minutes: u32) -> u32 {
    if IDLE_MINUTES.contains(&minutes) { minutes } else { 0 }
}

fn desktop_refresh(seconds: u32) -> u32 {
    if DESKTOP_REFRESH_SECONDS.contains(&seconds) {
        seconds
    } else {
        DEFAULT_DESKTOP_REFRESH
    }
}

fn round_scale(scale: u32) -> u32 {
    (scale.clamp(*UI_SCALE.start(), *UI_SCALE.end()) + SCALE_STEP / 2) / SCALE_STEP * SCALE_STEP
}

fn field<T: DeserializeOwned>(doc: &Map<String, Value>, key: &str) -> Option<T> {
    doc.get(key).and_then(|value| T::deserialize(value).ok())
}

fn per_second(megabytes: u32) -> u64 {
    u64::from(megabytes) * 1024 * 1024
}

fn limit(doc: &Map<String, Value>, key: &str) -> u32 {
    field(doc, key).filter(|percent| *percent <= MAX_LIMIT).unwrap_or(DEFAULT_LIMIT)
}

fn entries<T: DeserializeOwned>(doc: &Map<String, Value>, key: &str) -> BTreeMap<String, T> {
    let entries = doc.get(key).and_then(Value::as_object).into_iter().flatten();
    entries.filter_map(|(name, value)| Some((name.clone(), T::deserialize(value).ok()?))).collect()
}

#[cfg(test)]
mod tests;
