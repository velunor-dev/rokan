//! The page of an installed plugin, built from its manifest and what was read for it.
//! Names a script reports are checked again here with the rules the agent applies, and what the agent marked invalid
//! stays so: such a service or log is left out and named in `issue`, such a row has no key and so no actions.
//! shortcut: a row whose name is over 256 characters has no actions, because the name could not be shown whole; show
//! such names in full if a plugin turns up that has them.
//! A status column named as a secret field of an action on it is dropped, so a reported password is neither shown nor kept.
//! A port row and its manual rule use the last successful report. Automatic opening requires a fresh report.
//! `plugin_columns` is the one place for the column widths of the plugin tables, for both clients.

use std::collections::{BTreeMap, BTreeSet};

use rokan_core::collect::manage::{Scope, Service, ServiceAction};
use rokan_core::collect::plugins::PluginRows;
use rokan_core::collect::sites::Installer;
use rokan_plugin_core::call::{MAX_ROWS, MAX_STRING};
use rokan_plugin_core::manifest::{Action, Column, ColumnKind, FieldKind, Manifest, Port, Query, QueryKind, Source, chars, check_row, in_set, log_file, unit};
use serde_json::{Map, Value};

use super::form::readable;
use super::ports::{PortState, open_text, port_name, port_state};
use super::text::{line, local, paragraph};
use super::{PluginText, manager_name, say};
use crate::format;
use crate::i18n::list;
use crate::manage::{FirewallView, ManageDot, log_name, service_dot, service_running};

/// `read_at`: when the oldest result shown was read.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginPage {
    pub id: String,
    pub name: String,
    pub version: String,
    pub read_at: Option<i64>,
    pub blocks: Vec<PluginBlock>,
}

/// `Actions` are those that belong to no query. `Ports.current`: whether the ports in use have a column.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginBlock {
    Services {
        rows: Vec<PluginServiceRow>,
        issue: Option<PluginText>,
    },
    Actions {
        actions: Vec<PluginAct>,
    },
    Status {
        query: String,
        title: String,
        load: PluginLoad,
        values: Vec<PluginFact>,
        actions: Vec<PluginAct>,
    },
    Table {
        query: String,
        title: String,
        load: PluginLoad,
        columns: Vec<PluginColumn>,
        count: u32,
        version: u64,
        actions: Vec<PluginAct>,
        row_actions: Vec<PluginAct>,
    },
    Ports {
        rows: Vec<PluginPortRow>,
        current: bool,
    },
    Logs {
        rows: Vec<PluginLogRow>,
        issue: Option<PluginText>,
    },
}

/// `loaded`: there is a result, maybe from before `failure`. `truncated` is set by `page`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginLoad {
    pub loading: bool,
    pub loaded: bool,
    pub failure: Option<PluginText>,
    pub truncated: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginCell {
    pub text: String,
    pub quiet: bool,
}

/// `Id`: the first column of a table, which identifies the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginColumnKind {
    Id,
    Text,
    Number,
    Bytes,
    Bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginFact {
    pub id: String,
    pub label: String,
    pub kind: PluginColumnKind,
    pub value: PluginCell,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginColumn {
    pub id: String,
    pub label: String,
    pub kind: PluginColumnKind,
}

/// `form`: a dialog opens first, which `title` says with «…». `busy`: that dialog waits for a fresh read.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginAct {
    pub id: String,
    pub title: String,
    pub danger: bool,
    pub form: bool,
    pub blocked: Option<String>,
    pub busy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginServiceRow {
    pub unit: String,
    pub description: String,
    pub state: String,
    pub state_note: Option<String>,
    pub dot: ManageDot,
    pub commands: Vec<ServiceAction>,
}

/// `index` is that of the port in the manifest. `port` is the declared one; `state` and `open` are about `current`
/// when it is known. `in_firewall`: the rule that lets others in can be seen in the firewall section.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginPortRow {
    pub index: u32,
    pub port: String,
    pub label: String,
    pub current: Option<String>,
    pub state: String,
    pub busy: bool,
    pub open: Option<PluginAct>,
    pub in_firewall: bool,
}

/// `title` is the unit or path itself.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginLogRow {
    pub index: u32,
    pub title: String,
    pub blocked: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginRowBlock {
    pub version: u64,
    pub rows: Vec<PluginTableRow>,
}

/// `key` is what a row action is sent with; without one there is none, and `note` says why.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginTableRow {
    pub key: Option<String>,
    pub cells: Vec<PluginCell>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct QueryData {
    pub rows: Vec<Map<String, Value>>,
    pub truncated: bool,
    pub invalid: Vec<usize>,
    pub version: u64,
    pub read_at: i64,
}

impl QueryData {
    pub(crate) fn new(m: &Manifest, q: &Query, answer: PluginRows, version: u64, read_at: i64) -> Self {
        let secret = |id: &str| {
            let on_it = m.actions.iter().filter(|a| a.on.as_ref() == Some(&q.id));
            on_it.flat_map(|a| &a.fields).any(|f| f.kind == FieldKind::Secret && f.id == id)
        };
        let mut rows = answer.rows;
        if q.kind == QueryKind::Status {
            rows.iter_mut().for_each(|row| row.retain(|id, _| !secret(id)));
        }
        Self {
            rows,
            truncated: answer.truncated,
            invalid: answer.invalid,
            version,
            read_at,
        }
    }
}

pub(crate) struct PageInput<'a> {
    pub manifest: &'a Manifest,
    pub manager: Option<Installer>,
    pub source_version: Option<&'a str>,
    pub data: &'a BTreeMap<String, QueryData>,
    pub load: &'a BTreeMap<String, PluginLoad>,
    pub services: &'a [Service],
    pub system_complete: bool,
    pub firewall: Option<&'a FirewallView>,
    pub blocked: &'a dyn Fn(&str) -> Option<String>,
    pub waiting: Option<&'a str>,
    pub opening: Option<u32>,
    pub lang: &'a str,
}

/// `List` has the name, the summary, where the plugin runs, its source, its status and the button. `Ports.current`: the
/// ports in use have a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginTable {
    List,
    Services,
    Ports { current: bool },
    Data { row_actions: bool },
}

pub(crate) fn page(input: &PageInput) -> PluginPage {
    let (m, lang) = (input.manifest, input.lang);
    let mut blocks = Vec::new();

    let manager = input.manager.map_or("", manager_name);
    let (units, issue) = input.names(m.units(manager, input.source_version), &m.services, unit);
    if !units.is_empty() || issue.is_some() {
        blocks.push(PluginBlock::Services {
            rows: units
                .into_iter()
                .map(|unit| service_row(unit, input.services, input.system_complete, lang))
                .collect(),
            issue,
        });
    }
    let actions: Vec<_> = m.actions.iter().filter(|a| a.on.is_none()).map(|a| input.act(a, false)).collect();
    if !actions.is_empty() {
        blocks.push(PluginBlock::Actions { actions });
    }
    let named = |q: &Query| m.services.iter().chain(&m.logs).any(|s| s.from.as_ref() == Some(&q.id));
    blocks.extend(m.queries.iter().filter(|q| !named(q)).map(|q| input.query(q)));
    if !m.ports.is_empty() {
        blocks.push(PluginBlock::Ports {
            rows: m.ports.iter().enumerate().map(|(index, port)| input.port(index as u32, port)).collect(),
            current: m.ports.iter().any(|port| port.current.is_some()),
        });
    }
    let fixed = |log: &Source| log.unit.as_ref().or(log.file.as_ref())?.get(manager).map(str::to_owned);
    let (logs, issue) = input.names(m.logs.iter().filter_map(fixed).collect(), &m.logs, |name| unit(name) || log_file(name));
    if !logs.is_empty() || issue.is_some() {
        let rows = logs.into_iter().enumerate().map(|(index, title)| PluginLogRow {
            index: index as u32,
            blocked: (!unit(&title) && log_name(&title).is_none()).then(|| say("plugin-page-log-unavailable", &[], lang)),
            title,
        });
        blocks.push(PluginBlock::Logs { rows: rows.collect(), issue });
    }
    PluginPage {
        id: m.id.clone(),
        name: crate::plugins::text::name(m, lang),
        version: line(&m.version),
        read_at: m.queries.iter().filter_map(|q| input.data.get(&q.id)).map(|d| d.read_at).min(),
        blocks,
    }
}

pub(crate) fn current_port<'a>(port: &Port, data: impl FnOnce(&str) -> Option<&'a QueryData>) -> Option<u16> {
    let (query, column) = port.current.as_ref()?.split_once('.')?;
    let value = data(query)?.rows.first()?.get(column)?.as_u64()?;
    u16::try_from(value).ok().filter(|n| *n > 0)
}

impl PageInput<'_> {
    fn load(&self, query: &str) -> PluginLoad {
        self.load.get(query).cloned().unwrap_or_default()
    }

    fn names(&self, fixed: Vec<String>, sources: &[Source], valid: fn(&str) -> bool) -> (Vec<String>, Option<PluginText>) {
        let lang = self.lang;
        let (mut names, mut seen, mut invalid, mut unread) = (Vec::new(), BTreeSet::new(), Vec::new(), None);
        names.extend(fixed.iter().filter(|name| seen.insert(name.as_str())).cloned());
        for from in sources.iter().filter_map(|source| source.from.as_ref()) {
            unread = unread.or(self.load(from).failure);
            let Some((q, data)) = self.manifest.query(from).zip(self.data.get(from)) else {
                continue;
            };
            for (i, row) in data.rows.iter().enumerate() {
                match key(q, data, i).filter(|name| valid(name)) {
                    Some(name) => names.extend(seen.insert(name).then(|| name.to_owned())),
                    None => invalid.push(line(row.get(&q.columns[0].id).and_then(Value::as_str).unwrap_or("—"))),
                }
            }
        }
        let issue = match unread {
            Some(failure) => Some(PluginText {
                message: say("plugin-page-names-unread", &[], lang),
                detail: Some([Some(failure.message), failure.detail].into_iter().flatten().collect::<Vec<_>>().join("\n")),
            }),
            None => (!invalid.is_empty()).then(|| PluginText {
                message: say("plugin-page-names-invalid", &[], lang),
                detail: Some(paragraph(&list(&invalid, lang))),
            }),
        };
        (names, issue)
    }

    fn act(&self, a: &Action, unread: bool) -> PluginAct {
        let form = a.danger || !a.fields.is_empty();
        let title = local(&a.label, self.lang);
        PluginAct {
            id: a.id.clone(),
            title: if form { title + "…" } else { title },
            danger: a.danger,
            form,
            blocked: (self.blocked)(&a.id).or_else(|| unread.then(|| say("plugin-page-unread", &[], self.lang))),
            busy: self.waiting == Some(&a.id),
        }
    }

    fn query(&self, q: &Query) -> PluginBlock {
        let lang = self.lang;
        let data = self.data.get(&q.id);
        let mut load = self.load(&q.id);
        load.truncated = data.is_some_and(|d| d.truncated).then(|| {
            let limits = [("rows", &*MAX_ROWS.to_string()), ("bytes", &*MAX_STRING.to_string())];
            say("plugin-page-truncated", &limits, lang)
        });
        let actions = |row: bool| {
            let acts = self.manifest.actions.iter().filter(|a| a.on.as_ref() == Some(&q.id) && a.row == row);
            let unread = |a: &Action| match q.kind {
                QueryKind::Status if !a.fields.is_empty() => !load.loaded || load.failure.is_some() || !readable(q, a, data),
                QueryKind::Status | QueryKind::Table => !load.loaded && load.failure.is_some(),
            };
            acts.map(|a| self.act(a, unread(a))).collect()
        };
        let (query, title) = (q.id.clone(), local(&q.label, lang));
        match q.kind {
            QueryKind::Status => PluginBlock::Status {
                query,
                title,
                actions: actions(false),
                load,
                values: data.and_then(|d| d.rows.first()).map_or(vec![], |row| {
                    let fact = |c: &Column| PluginFact {
                        id: c.id.clone(),
                        label: local(&c.label, lang),
                        kind: kind(c.kind),
                        value: cell(c, row, lang),
                    };
                    q.columns.iter().map(fact).collect()
                }),
            },
            QueryKind::Table => PluginBlock::Table {
                query,
                title,
                actions: actions(false),
                row_actions: actions(true),
                load,
                columns: q
                    .columns
                    .iter()
                    .enumerate()
                    .map(|(i, c)| PluginColumn {
                        id: c.id.clone(),
                        label: local(&c.label, lang),
                        kind: if i == 0 { PluginColumnKind::Id } else { kind(c.kind) },
                    })
                    .collect(),
                count: data.map_or(0, |d| d.rows.len() as u32),
                version: data.map_or(0, |d| d.version),
            },
        }
    }

    fn port(&self, index: u32, port: &Port) -> PluginPortRow {
        let lang = self.lang;
        let current = current_port(port, |query| self.data.get(query));
        let used = current.unwrap_or(port.port);
        let found = self.firewall.map(|f| (f, port_state(f, used, port.protocol)));
        let state = match &found {
            None => "—".into(),
            Some((firewall, (state, rule))) => open_text(*state, rule.as_ref(), lang).unwrap_or_else(|| {
                let id = match state {
                    PortState::NoFirewall if firewall.kind.is_none() => "plugin-page-port-none",
                    PortState::NoFirewall => "plugin-page-port-off",
                    _ => "plugin-page-port-closed",
                };
                say(id, &[], lang)
            }),
        };
        let name = port_name(used, port.protocol);
        let open = found.as_ref().filter(|(_, (state, _))| matches!(state, PortState::Closed | PortState::Unknown));
        PluginPortRow {
            index,
            port: port_name(port.port, port.protocol),
            label: local(&port.label, lang),
            current: current.map(|n| n.to_string()),
            state,
            busy: self.opening == Some(index),
            open: open.map(|(firewall, _)| {
                let title = if used == port.port {
                    say("plugin-page-open", &[], lang)
                } else {
                    say("plugin-page-open-port", &[("port", &name)], lang)
                };
                PluginAct {
                    id: name,
                    title: title + "…",
                    danger: false,
                    form: true,
                    blocked: (!firewall.can_edit_rules).then(|| say("plugin-page-rules-locked", &[], lang)),
                    busy: false,
                }
            }),
            in_firewall: found.is_some_and(|(_, (state, _))| matches!(state, PortState::Open | PortState::Limited | PortState::Unknown)),
        }
    }
}

fn service_row(unit: String, services: &[Service], complete: bool, lang: &str) -> PluginServiceRow {
    let Some(service) = services.iter().find(|s| s.scope == Scope::System && s.unit == unit) else {
        return PluginServiceRow {
            unit,
            description: String::new(),
            state: if complete { say("plugin-page-not-found", &[], lang) } else { "—".into() },
            state_note: None,
            dot: ManageDot::Offline,
            commands: Vec::new(),
        };
    };
    let resting = service.active == "active" && service.sub == "exited";
    let state = match service.active.as_str() {
        "active" if resting => say("plugin-page-started", &[], lang),
        "active" if service_running(service) => say("ui-manage-running", &[], lang),
        "inactive" => say("ui-manage-stopped", &[], lang),
        "failed" => say("ui-manage-failed", &[], lang),
        other => line(other),
    };
    PluginServiceRow {
        description: line(&service.description),
        state,
        state_note: resting.then(|| say("plugin-page-oneshot", &[], lang)),
        dot: if resting { ManageDot::Ok } else { service_dot(service) },
        commands: match service.active.as_str() {
            "active" | "activating" | "reloading" => vec![ServiceAction::Restart, ServiceAction::Stop],
            _ => vec![ServiceAction::Start],
        },
        unit,
    }
}

fn kind(kind: ColumnKind) -> PluginColumnKind {
    match kind {
        ColumnKind::Text => PluginColumnKind::Text,
        ColumnKind::Number => PluginColumnKind::Number,
        ColumnKind::Bytes => PluginColumnKind::Bytes,
        ColumnKind::Bool => PluginColumnKind::Bool,
    }
}

fn cell(c: &Column, row: &Map<String, Value>, lang: &str) -> PluginCell {
    let (text, quiet) = match (c.kind, row.get(&c.id)) {
        (_, None | Some(Value::Null)) => ("—".into(), true),
        (_, Some(Value::String(text))) if text.is_empty() => ("—".into(), true),
        (_, Some(Value::String(text))) => (line(text), false),
        (_, Some(Value::Bool(yes))) => (say(if *yes { "monitor-info-yes" } else { "monitor-info-no" }, &[], lang), !yes),
        (ColumnKind::Bytes, Some(n)) => {
            let size = n.as_u64().or_else(|| n.as_f64().filter(|n| *n >= 0.0).map(|n| n as u64));
            (size.map_or_else(|| n.to_string(), format::bytes), false)
        }
        (_, Some(value)) => (value.to_string(), false),
    };
    PluginCell { text, quiet }
}

pub(crate) fn table_rows(m: &Manifest, q: &Query, data: &QueryData, offset: u32, limit: u32, lang: &str) -> PluginRowBlock {
    let acts = m.actions.iter().any(|a| a.row && a.on.as_ref() == Some(&q.id));
    let set = chars(q.columns[0].chars.as_deref().unwrap_or_default()).unwrap_or(0);
    let rows = data.rows.iter().enumerate().skip(offset as usize).take(limit as usize).map(|(i, row)| {
        let key = key(q, data, i);
        let name = row.get(&q.columns[0].id).and_then(Value::as_str).unwrap_or_default();
        let note = if in_set(set, name) { "plugin-page-row-name" } else { "plugin-page-row-chars" };
        PluginTableRow {
            key: key.map(Into::into),
            cells: q.columns.iter().map(|c| cell(c, row, lang)).collect(),
            note: (acts && key.is_none()).then(|| say(note, &[], lang)),
        }
    });
    PluginRowBlock {
        version: data.version,
        rows: rows.collect(),
    }
}

fn key<'a>(q: &Query, data: &'a QueryData, row: usize) -> Option<&'a str> {
    let key = data.rows[row].get(&q.columns[0].id)?.as_str()?;
    (!data.invalid.contains(&row) && check_row(q, key).is_ok() && line(key) == key).then_some(key)
}

pub(crate) fn keys<'a>(q: &'a Query, data: &'a QueryData) -> impl Iterator<Item = &'a str> {
    (0..data.rows.len()).filter_map(|row| key(q, data, row))
}

const GAP: f32 = 8.0;
const PADDING: f32 = 12.0;
const LEAST: f32 = 48.0;
const ROW_ACTIONS: f32 = 160.0;

/// The widths of the columns of `table` in a list `width` wide, 0 for a hidden one. `kinds` are the columns of a
/// `Data` table; the others have fixed columns.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn plugin_columns(table: PluginTable, kinds: &[PluginColumnKind], width: f32, scale: f32) -> Vec<f32> {
    let width = width / scale - 2.0 * PADDING;
    let mut widths = match table {
        PluginTable::List => {
            let whole = with_rest([184.0, 208.0, 96.0, 88.0, 0.0, 104.0], 4, width);
            if whole[4] < 144.0 {
                with_rest([184.0, 0.0, 96.0, 88.0, 0.0, 104.0], 4, width)
            } else {
                whole
            }
        }
        PluginTable::Services => with_rest([264.0, 208.0, 0.0, 208.0], 2, width),
        PluginTable::Ports { current } => with_rest([128.0, 136.0, if current { 104.0 } else { 0.0 }, 0.0, 184.0], 3, width),
        PluginTable::Data { row_actions } => {
            let wanted = kinds.iter().enumerate().map(|(i, kind)| match (i, kind) {
                (0, _) => 264.0,
                (1, _) | (_, PluginColumnKind::Id | PluginColumnKind::Text) => 208.0,
                (_, PluginColumnKind::Number | PluginColumnKind::Bytes | PluginColumnKind::Bool) => 96.0,
            });
            let wanted: Vec<f32> = wanted.collect();
            let kept = if row_actions { ROW_ACTIONS + GAP } else { 0.0 };
            let room = width - kept - GAP * kinds.len().saturating_sub(1) as f32;
            let part = (room / wanted.iter().sum::<f32>()).min(1.0);
            wanted.into_iter().map(|w| (w * part).max(LEAST)).collect()
        }
    };
    widths.iter_mut().for_each(|w| *w *= scale);
    widths
}

fn with_rest<const N: usize>(mut widths: [f32; N], rest: usize, width: f32) -> Vec<f32> {
    let taken: f32 = widths.iter().filter(|w| **w > 0.0).map(|w| w + GAP).sum();
    widths[rest] = (width - taken).max(LEAST);
    widths.into()
}

#[cfg(test)]
mod tests {
    use super::super::official::official;
    use super::super::ports::tests::{rule, view};
    use super::super::testing::manifest;
    use super::*;
    use PluginColumnKind as K;
    use rokan_core::collect::manage::{FirewallEntry, FirewallKind, RuleAction, RuleProtocol};
    use serde_json::json;

    fn parsed(more: Value) -> Manifest {
        let m: Manifest = serde_json::from_value(manifest(more)).unwrap();
        assert_eq!(m.validate(), Vec::<String>::new());
        m
    }

    fn data(rows: Value) -> QueryData {
        QueryData {
            rows: rows.as_array().unwrap().iter().map(|r| r.as_object().unwrap().clone()).collect(),
            ..QueryData::default()
        }
    }

    fn loaded() -> PluginLoad {
        PluginLoad {
            loaded: true,
            ..PluginLoad::default()
        }
    }

    fn failed(loaded: bool) -> PluginLoad {
        PluginLoad {
            loaded,
            failure: Some(PluginText {
                message: "Redis is not running.".into(),
                detail: None,
            }),
            ..PluginLoad::default()
        }
    }

    fn service(unit: &str, active: &str, sub: &str) -> Service {
        Service {
            scope: Scope::System,
            unit: unit.into(),
            active: active.into(),
            sub: sub.into(),
            unit_file_state: "enabled".into(),
            description: format!("About\u{202e} {unit}"),
        }
    }

    #[derive(Default)]
    struct Read {
        data: BTreeMap<String, QueryData>,
        load: BTreeMap<String, PluginLoad>,
        services: Option<Vec<Service>>,
        firewall: Option<FirewallView>,
        manager: Option<Installer>,
    }

    impl Read {
        fn query(mut self, id: &str, rows: Value, load: PluginLoad) -> Self {
            self.data.insert(id.into(), data(rows));
            self.load.insert(id.into(), load);
            self
        }

        fn page(&self, m: &Manifest) -> PluginPage {
            page(&PageInput {
                manifest: m,
                manager: self.manager,
                source_version: None,
                data: &self.data,
                load: &self.load,
                services: self.services.as_deref().unwrap_or_default(),
                system_complete: self.services.is_some(),
                firewall: self.firewall.as_ref(),
                blocked: &|_| None,
                waiting: None,
                opening: None,
                lang: "zh-Hans",
            })
        }
    }

    fn carried(id: &str) -> &'static Manifest {
        &official().iter().find(|b| b.package.manifest.id == id).unwrap().package.manifest
    }

    fn titles(actions: &[PluginAct]) -> Vec<&str> {
        actions.iter().map(|a| a.title.as_str()).collect()
    }

    fn outline(page: &PluginPage) -> Vec<String> {
        let acts = |actions: &[PluginAct]| titles(actions).join(" ");
        page.blocks
            .iter()
            .map(|block| match block {
                PluginBlock::Services { rows, .. } => format!("services {}", rows.iter().map(|r| r.unit.as_str()).collect::<Vec<_>>().join(" ")),
                PluginBlock::Actions { actions } => format!("actions {}", acts(actions)),
                PluginBlock::Status { title, actions, .. } => format!("status {title} [{}]", acts(actions)),
                PluginBlock::Table {
                    title,
                    columns,
                    actions,
                    row_actions,
                    ..
                } => {
                    let kinds: Vec<_> = columns.iter().map(|c| c.kind).collect();
                    format!("table {title} {kinds:?} [{}] [{}]", acts(actions), acts(row_actions))
                }
                PluginBlock::Ports { rows, current } => {
                    format!("ports {current} {}", rows.iter().map(|r| r.port.as_str()).collect::<Vec<_>>().join(" "))
                }
                PluginBlock::Logs { rows, .. } => format!("logs {}", rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>().join(" ")),
            })
            .collect()
    }

    #[test]
    fn official_pages_have_the_documented_blocks() {
        let cluster = "postgresql@15-main.service";
        let log = "/var/log/postgresql/postgresql-15-main.log";
        let mut read = Read::default()
            .query("units", json!([{"unit": cluster}]), loaded())
            .query("logs", json!([{"source": log}]), loaded());
        read.data.get_mut("logs").unwrap().read_at = 7;
        read.data.get_mut("units").unwrap().read_at = 5;
        read.manager = Some(Installer::Apt);
        let page = read.page(carried("postgresql"));
        assert_eq!(
            (&*page.id, &*page.name, &*page.version, page.read_at),
            ("postgresql", "PostgreSQL", "1.1.0", Some(5))
        );
        assert_eq!(
            outline(&page),
            [
                "services postgresql.service postgresql@15-main.service",
                "table 数据库 [Id, Text, Bytes] [新建数据库…] [删除…]",
                "table 角色 [Id, Bool, Bool] [新建角色…] [更改密码… 删除…]",
                "ports false 5432/TCP",
                "logs /var/log/postgresql/postgresql-15-main.log",
            ]
        );
        for (manager, unit) in [
            (Some(Installer::Apt), "services redis-server.service"),
            (Some(Installer::Pacman), "services valkey.service"),
            (None, ""),
        ] {
            let read = Read { manager, ..Read::default() };
            let page = outline(&read.page(carried("redis")));
            let rest = ["status 状态 []", "status 设置 [内存上限… 访问设置…]", "ports true 6379/TCP"];
            assert_eq!(
                page,
                [unit].into_iter().filter(|s| !s.is_empty()).chain(rest).collect::<Vec<_>>(),
                "{manager:?}"
            );
        }
    }

    #[test]
    fn actions_say_whether_a_dialog_follows() {
        let act = |id: &str, more: Value| {
            let mut act = json!({"id": id, "label": {"en": id}});
            act.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            act
        };
        let field = json!([{"id": "a", "kind": "bool", "label": {"en": "A"}}]);
        let m = parsed(json!({"actions": [act("plain", json!({})), act("risky", json!({"danger": true})), act("asks", json!({"fields": field}))]}));
        let read = Read::default();
        let input = PageInput {
            manifest: &m,
            manager: None,
            source_version: None,
            data: &read.data,
            load: &read.load,
            services: &[],
            system_complete: false,
            firewall: None,
            blocked: &|id| (id == "risky").then(|| "why".into()),
            waiting: Some("asks"),
            opening: None,
            lang: "en",
        };
        let page = page(&input);
        let [PluginBlock::Actions { actions }] = &page.blocks[..] else {
            panic!("{page:?}")
        };
        let shown: Vec<_> = actions.iter().map(|a| (&*a.title, a.danger, a.form, a.blocked.as_deref(), a.busy)).collect();
        assert_eq!(
            shown,
            [
                ("plain", false, false, None, false),
                ("risky…", true, true, Some("why"), false),
                ("asks…", false, true, None, true)
            ]
        );
        assert_eq!(page.read_at, None);
    }

    #[test]
    fn service_rows() {
        use ServiceAction::*;
        let m = parsed(json!({"services": [{"unit": "a.service"}]}));
        let mut user = service("a.service", "failed", "failed");
        user.scope = Scope::User;
        let stop = vec![Restart, Stop];
        for (services, state, note, dot, commands) in [
            (
                Some(vec![user, service("a.service", "active", "running")]),
                "运行中",
                None,
                ManageDot::Ok,
                stop.clone(),
            ),
            (
                Some(vec![service("a.service", "active", "exited")]),
                "已启动",
                Some("无常驻进程"),
                ManageDot::Ok,
                stop.clone(),
            ),
            (
                Some(vec![service("a.service", "inactive", "dead")]),
                "已停止",
                None,
                ManageDot::Offline,
                vec![Start],
            ),
            (
                Some(vec![service("a.service", "failed", "failed")]),
                "已失败",
                None,
                ManageDot::Alert,
                vec![Start],
            ),
            (
                Some(vec![service("a.service", "activating", "start")]),
                "activating",
                None,
                ManageDot::Offline,
                stop.clone(),
            ),
            (
                Some(vec![service("b.service", "active", "running")]),
                "未找到",
                None,
                ManageDot::Offline,
                vec![],
            ),
            (None, "—", None, ManageDot::Offline, vec![]),
        ] {
            let found = services.as_ref().is_some_and(|s| s[0].unit == "a.service");
            let page = Read { services, ..Read::default() }.page(&m);
            let [PluginBlock::Services { rows, issue: None }] = &page.blocks[..] else {
                panic!("{page:?}")
            };
            let row = PluginServiceRow {
                unit: "a.service".into(),
                description: if found { "About a.service".into() } else { String::new() },
                state: state.into(),
                state_note: note.map(Into::into),
                dot,
                commands,
            };
            assert_eq!(rows, &[row]);
        }
    }

    #[test]
    fn from_rows_are_checked() {
        let column = |chars: &str| json!([{"id": "n", "label": {"en": "N"}, "chars": chars, "max": 99}]);
        let m = parsed(json!({
            "services": [{"unit": "a.service"}, {"from": "u"}],
            "logs": [{"file": "/var/log/a.log"}, {"from": "l"}],
            "queries": [{"id": "u", "label": {"en": "U"}, "columns": column(" -~")}, {"id": "l", "label": {"en": "L"}, "columns": column(" -~")}]
        }));
        let units = json!([{"n": "b.service"}, {"n": "a.service"}, {"n": "-x.service"}, {"n": "x.socket"}, {}, {"n": "c.service"}]);
        let logs = json!([{"n": "/var/log/b/b.log"}, {"n": "c.service"}, {"n": "/var/log/../etc/shadow"}]);
        let mut read = Read::default().query("u", units, loaded()).query("l", logs, loaded());
        read.data.get_mut("u").unwrap().invalid = vec![5];
        let page = read.page(&m);
        let [
            PluginBlock::Services {
                rows,
                issue: Some(units_issue),
            },
            PluginBlock::Logs {
                rows: logs,
                issue: Some(logs_issue),
            },
        ] = &page.blocks[..]
        else {
            panic!("{page:?}")
        };
        assert_eq!(rows.iter().map(|r| &*r.unit).collect::<Vec<_>>(), ["a.service", "b.service"]);
        assert_eq!(
            (&*units_issue.message, units_issue.detail.as_deref()),
            ("名称无效或重复的条目未显示。", Some("-x.service、x.socket、—、c.service"))
        );
        let shown: Vec<_> = logs.iter().map(|r| (r.index, &*r.title)).collect();
        assert_eq!(shown, [(0, "/var/log/a.log"), (1, "/var/log/b/b.log"), (2, "c.service")]);
        assert_eq!(logs_issue.detail.as_deref(), Some("/var/log/../etc/shadow"));

        let page = Read::default().query("u", json!([]), failed(false)).page(&m);
        let PluginBlock::Services { rows, issue: Some(issue) } = &page.blocks[0] else {
            panic!("{page:?}")
        };
        assert_eq!(
            (rows.len(), &*issue.message, issue.detail.as_deref()),
            (1, "无法读取部分条目。", Some("Redis is not running."))
        );
        assert_eq!(outline(&page).last().unwrap(), "logs /var/log/a.log");
    }

    #[test]
    fn deep_log_paths_are_blocked() {
        let files = ["/var/log/a.log", "/var/log/a/b.log", "/var/log/a/b/c.log", "/srv/a.log", "/var/log/a.gz"];
        let mut logs: Vec<_> = files.iter().map(|f| json!({"file": f})).collect();
        logs.push(json!({"unit": "a.service"}));
        let page = Read::default().page(&parsed(json!({"logs": logs})));
        let [PluginBlock::Logs { rows, issue: None }] = &page.blocks[..] else {
            panic!("{page:?}")
        };
        assert_eq!(
            rows.iter().map(|r| r.blocked.is_some()).collect::<Vec<_>>(),
            [false, false, true, true, true, false]
        );
        assert_eq!(rows[2].blocked.as_deref(), Some("日志中只能查看 /var/log 及其一级子目录中的未压缩文件。"));
    }

    #[test]
    fn status_form_waits_for_its_values() {
        let settings = || json!([{"bind": "0.0.0.0", "port": 6380, "max_memory": "0", "password_required": true}]);
        let blocked = Some("需先读取当前数据。");
        let loading = || PluginLoad {
            loading: true,
            ..PluginLoad::default()
        };
        for (name, read, expected) in [
            ("nothing read", Read::default(), blocked),
            ("first read", Read::default().query("settings", json!([]), loading()), blocked),
            ("read", Read::default().query("settings", settings(), loaded()), None),
            (
                "a text that is not set",
                Read::default().query("settings", json!([{"port": 1, "password_required": true}]), loaded()),
                None,
            ),
            (
                "reading again",
                Read::default().query("settings", settings(), PluginLoad { loading: true, ..loaded() }),
                None,
            ),
            ("old values", Read::default().query("settings", settings(), failed(true)), blocked),
            ("no row", Read::default().query("settings", json!([]), loaded()), blocked),
            ("unknown switch", Read::default().query("settings", json!([{"port": 1}]), loaded()), blocked),
        ] {
            let page = read.page(carried("redis"));
            let access = page.blocks.iter().find_map(|b| match b {
                PluginBlock::Status { query, actions, .. } if query == "settings" => actions.iter().find(|a| a.id == "access"),
                _ => None,
            });
            assert_eq!(access.unwrap().blocked.as_deref(), expected, "{name}");
        }
        for (load, expected) in [(failed(false), blocked), (failed(true), None), (PluginLoad::default(), None)] {
            let page = Read::default().query("databases", json!([]), load).page(carried("postgresql"));
            let PluginBlock::Table { actions, row_actions, .. } = &page.blocks[1] else {
                panic!("{page:?}")
            };
            assert_eq!([actions[0].blocked.as_deref(), row_actions[0].blocked.as_deref()], [expected; 2]);
        }
    }

    fn table() -> Manifest {
        let column = |id: &str, kind: &str| json!({"id": id, "label": {"en": id}, "kind": kind});
        let id = json!({"id": "id", "label": {"en": "id"}, "chars": "a-z0-9", "max": 4});
        let label = json!({"en": "T"});
        parsed(json!({
            "queries": [
                {"id": "t", "label": label, "columns": [id, column("text", "text"), column("number", "number"), column("bytes", "bytes"), column("bool", "bool")]},
                {"id": "quiet", "label": label, "columns": [id]},
                {"id": "s", "label": label, "kind": "status", "columns": [column("text", "text"), column("bytes", "bytes")]}],
            "actions": [{"id": "drop", "label": {"en": "Drop"}, "on": "t", "row": true}]
        }))
    }

    #[test]
    fn cells_by_kind() {
        let m = table();
        let rows = data(json!([
            {"id": "a", "text": "a\u{202e}b", "number": 1234567, "bytes": 1536, "bool": true},
            {"id": "b", "text": "", "number": 1.5, "bytes": 0, "bool": false},
            {"id": "c", "bytes": -1},
            {"id": "d", "bytes": 2048.0}
        ]));
        let block = table_rows(&m, m.query("t").unwrap(), &rows, 0, 9, "zh-Hans");
        let cells: Vec<Vec<_>> = block.rows.iter().map(|r| r.cells.iter().map(|c| (&*c.text, c.quiet)).collect()).collect();
        let none = ("—", true);
        assert_eq!(
            cells,
            [
                vec![("a", false), ("ab", false), ("1234567", false), ("1.5 KB", false), ("是", false)],
                vec![("b", false), none, ("1.5", false), ("0 B", false), ("否", true)],
                vec![("c", false), none, none, ("-1", false), none],
                vec![("d", false), none, none, ("2.0 KB", false), none],
            ]
        );
        let page = Read::default().query("s", json!([{"bytes": 1536}]), loaded()).page(&m);
        let PluginBlock::Status { values, .. } = &page.blocks[2] else {
            panic!("{page:?}")
        };
        let values: Vec<_> = values.iter().map(|f| (&*f.id, f.kind, &*f.value.text)).collect();
        assert_eq!(values, [("text", K::Text, "—"), ("bytes", K::Bytes, "1.5 KB")]);
        let PluginBlock::Status { values, .. } = &Read::default().query("s", json!([]), loaded()).page(&m).blocks[2] else {
            panic!()
        };
        assert!(values.is_empty(), "no row is not a row of missing values");
    }

    #[test]
    fn invalid_rows_have_no_key() {
        let m = table();
        let mut rows = data(json!([{"id": "a"}, {"id": "b"}, {"id": "a b"}, {"id": "abcde"}, {}, {"id": "c\u{202e}"}]));
        (rows.invalid, rows.version) = (vec![1], 4);
        let of = |query: &str, offset, limit| table_rows(&m, m.query(query).unwrap(), &rows, offset, limit, "zh-Hans");
        let block = of("t", 0, 9);
        let (chars, other) = (Some("名称含不支持的字符，不能在此操作"), Some("名称缺失、过长或重复，不能在此操作"));
        let shown: Vec<_> = block.rows.iter().map(|r| (r.key.as_deref(), r.note.as_deref())).collect();
        assert_eq!(
            shown,
            [(Some("a"), None), (None, other), (None, chars), (None, other), (None, other), (None, chars)]
        );
        assert_eq!(
            (block.version, of("t", 4, 9).rows.len(), of("t", 1, 2).rows, of("t", 9, 9).rows.len()),
            (4, 2, block.rows[1..3].to_vec(), 0)
        );
        assert!(
            of("quiet", 0, 9).rows.iter().all(|r| r.note.is_none()),
            "nothing to explain without row actions"
        );
    }

    #[test]
    fn a_name_that_is_not_shown_whole_has_no_key() {
        let mut m = table();
        m.queries[0].columns[0].max = Some(1024);
        let name = |n: usize, end: &str| json!({"id": "a".repeat(n) + end});
        let rows = data(json!([name(255, "b"), name(256, "b"), name(256, "c")]));
        let q = &m.queries[0];
        let block = table_rows(&m, q, &rows, 0, 9, "zh-Hans");
        let keys: Vec<_> = block.rows.iter().map(|r| (r.key.is_some(), r.note.as_deref())).collect();
        let note = Some("名称缺失、过长或重复，不能在此操作");
        assert_eq!(keys, [(true, None), (false, note), (false, note)]);
        assert_eq!(block.rows[0].key.as_deref(), Some(&*block.rows[0].cells[0].text));
        assert_eq!(super::keys(q, &rows).count(), 1);
    }

    #[test]
    fn a_status_column_named_as_a_secret_field_is_dropped() {
        let column = |id: &str| json!({"id": id, "label": {"en": id}, "chars": null});
        let field = json!([{"id": "password", "kind": "secret", "label": {"en": "P"}, "max": 9}]);
        let m = parsed(json!({
            "queries": [
                {"id": "s", "kind": "status", "label": {"en": "S"}, "columns": [column("password"), column("port")]},
                {"id": "other", "kind": "status", "label": {"en": "O"}, "columns": [column("password")]}],
            "actions": [{"id": "set", "on": "s", "label": {"en": "Set"}, "fields": field}]
        }));
        let answer = |rows| PluginRows {
            rows: data(rows).rows,
            truncated: true,
            invalid: vec![],
        };
        let other = QueryData::new(&m, &m.queries[1], answer(json!([{"password": "off"}])), 1, 1);
        assert_eq!(Value::from(other.rows), json!([{"password": "off"}]), "no action on it has the secret field");
        let data = QueryData::new(&m, &m.queries[0], answer(json!([{"password": "hunter2", "port": "1"}])), 3, 4);
        assert_eq!(
            (Value::from(data.rows.clone()), data.truncated, data.version, data.read_at),
            (json!([{"port": "1"}]), true, 3, 4)
        );
        let mut read = Read::default();
        read.data.insert("s".into(), data);
        read.load.insert("s".into(), loaded());
        assert!(!format!("{:?}", read.page(&m)).contains("hunter2"));
    }

    #[test]
    fn cut_results_say_so() {
        let mut read = Read::default().query("t", json!([{"id": "a"}]), loaded());
        read.data.get_mut("t").unwrap().truncated = true;
        let page = read.page(&table());
        let PluginBlock::Table { load, count, .. } = &page.blocks[0] else {
            panic!("{page:?}")
        };
        assert_eq!(
            (load.truncated.as_deref(), *count),
            (Some("结果已截断：最多显示 1000 行，每个值最多 1024 字节。"), 1)
        );
    }

    #[test]
    fn port_rows() {
        let tcp = Some(RuleProtocol::Tcp);
        let on = |entries| Some(view(Some(FirewallKind::Ufw), entries));
        let allow = |port, source| rule(RuleAction::Allow, &[(port, port)], tcp, source);
        let mut off = view(Some(FirewallKind::Ufw), vec![]);
        off.enabled = false;
        let mut locked = view(Some(FirewallKind::Ufw), vec![]);
        locked.can_edit_rules = false;
        let port = |port: Value, load| Read::default().query("settings", json!([{"port": port}]), load);
        let raw = FirewallEntry::Raw { text: "?".into() };
        for (name, read, firewall, current, state, open, in_firewall) in [
            ("not read", Read::default(), None, None, "—", None, false),
            (
                "no firewall",
                Read::default(),
                Some(view(None, vec![])),
                None,
                "没有可由 Rokan 管理的防火墙",
                None,
                false,
            ),
            ("off", Read::default(), Some(off), None, "防火墙未启用", None, false),
            ("closed", Read::default(), on(vec![]), None, "未放行", Some("放行…"), false),
            ("open", Read::default(), on(vec![allow(6379, None)]), None, "已放行", None, true),
            (
                "limited",
                Read::default(),
                on(vec![allow(6379, Some("10.0.0.0/8"))]),
                None,
                "已对 10.0.0.0/8 放行",
                None,
                true,
            ),
            ("raw rules", Read::default(), on(vec![raw]), None, "无法确定", Some("放行…"), true),
            (
                "same port",
                port(json!(6379), loaded()),
                on(vec![]),
                Some("6379"),
                "未放行",
                Some("放行…"),
                false,
            ),
            (
                "other port",
                port(json!(6380), loaded()),
                on(vec![allow(6379, None)]),
                Some("6380"),
                "未放行",
                Some("放行 6380/TCP…"),
                false,
            ),
            (
                "other port open",
                port(json!(6380), loaded()),
                on(vec![allow(6380, None)]),
                Some("6380"),
                "已放行",
                None,
                true,
            ),
            ("out of range", port(json!(65536), loaded()), on(vec![]), None, "未放行", Some("放行…"), false),
            ("zero", port(json!(0), loaded()), on(vec![]), None, "未放行", Some("放行…"), false),
            (
                "old report",
                port(json!(6380), failed(true)),
                on(vec![]),
                Some("6380"),
                "未放行",
                Some("放行 6380/TCP…"),
                false,
            ),
        ] {
            let page = Read { firewall, ..read }.page(carried("redis"));
            let Some(PluginBlock::Ports { rows, current: true }) = page.blocks.last() else {
                panic!("{page:?}")
            };
            let row = &rows[0];
            assert_eq!((row.index, &*row.port, &*row.label, row.busy), (0, "6379/TCP", "Redis", false), "{name}");
            assert_eq!((row.current.as_deref(), &*row.state, row.in_firewall), (current, state, in_firewall), "{name}");
            assert_eq!(row.open.as_ref().map(|a| &*a.title), open, "{name}");
            assert!(row.open.iter().all(|a| a.blocked.is_none() && a.form), "{name}");
        }
        let read = Read {
            firewall: Some(locked),
            ..Read::default()
        };
        let page = page(&PageInput {
            manifest: carried("redis"),
            manager: None,
            source_version: None,
            data: &read.data,
            load: &read.load,
            services: &[],
            system_complete: false,
            firewall: read.firewall.as_ref(),
            blocked: &|_| None,
            waiting: None,
            opening: Some(0),
            lang: "zh-Hans",
        });
        let Some(PluginBlock::Ports { rows, .. }) = page.blocks.last() else {
            panic!("{page:?}")
        };
        assert_eq!(
            (rows[0].busy, rows[0].open.as_ref().unwrap().blocked.as_deref()),
            (true, Some("当前无法修改防火墙规则。"))
        );
    }

    #[test]
    fn column_widths() {
        use PluginTable::*;
        let data = |row_actions, kinds: &[K], width, scale| plugin_columns(Data { row_actions }, kinds, width, scale);
        for (table, width, expected) in [
            (List, 896.0, vec![184.0, 208.0, 96.0, 88.0, 152.0, 104.0]),
            (List, 888.0, vec![184.0, 208.0, 96.0, 88.0, 144.0, 104.0]),
            (List, 887.0, vec![184.0, 0.0, 96.0, 88.0, 359.0, 104.0]),
            (Services, 1000.0, vec![264.0, 208.0, 272.0, 208.0]),
            (Ports { current: true }, 1000.0, vec![128.0, 136.0, 104.0, 392.0, 184.0]),
            (Ports { current: false }, 1000.0, vec![128.0, 136.0, 0.0, 504.0, 184.0]),
        ] {
            assert_eq!(plugin_columns(table, &[], width, 1.0), expected, "{table:?} {width}");
            let doubled: Vec<_> = expected.iter().map(|w| w * 2.0).collect();
            assert_eq!(plugin_columns(table, &[], width * 2.0, 2.0), doubled, "{table:?} {width}");
        }
        assert_eq!(plugin_columns(Services, &[], 100.0, 1.0)[2], 48.0);
        assert_eq!(data(true, &[K::Id, K::Text, K::Bytes], 1000.0, 1.0), [264.0, 208.0, 96.0]);
        assert_eq!(data(false, &[K::Id, K::Bool, K::Text, K::Number], 1000.0, 1.0), [264.0, 208.0, 208.0, 96.0]);
        assert_eq!(data(false, &[K::Id, K::Text], 268.0, 1.0), [132.0, 104.0]);
        assert_eq!(data(true, &[K::Id, K::Text], 436.0, 1.0), [132.0, 104.0]);
        assert_eq!(data(true, &[K::Id, K::Text, K::Bool], 300.0, 1.0)[2], 48.0);
        assert_eq!(data(false, &[], 300.0, 1.0), Vec::<f32>::new());
    }
}
