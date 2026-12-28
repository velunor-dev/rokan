//! Host catalog, overview and search. Accept only the latest reload generation and retain
//! the last good catalog on error. A failed refresh does not undo a completed mutation.
//! Page revisions must match the snapshot, including sidebar pages whose membership follows
//! the query independently of table filters.
//!
//! Apply only newer session counts, advancing the sequence even when counts match. Edit sort
//! and grouping under the hosts lock via the store's table edit so concurrent column changes
//! survive. Publish catalog changes to dependent models outside the hosts lock.
//!
//! `group_lines` lists the groups of a sidebar. The terminal page starts with every group open and puts the hosts of a
//! group before its subgroups; the overview starts closed and puts them last. `toggled` holds what the window changed.
//!
//! `Desktops` says which hosts have a card. Those leave the rows, the sections and `shown`, but stay in `total`, the
//! filters and the groups of the sidebar. `visible_ids` ends with them, so the places of the table's rows stay.

mod data;
mod delete;
mod menu;
#[cfg(test)]
mod tests;
mod types;

use data::{COLUMNS, Data, Entry, SORT, State, connected, count, default_sort, parse, parse_all, parse_optional, status};
pub(crate) use data::{Catalogue, Data as Catalog, address, address_of, group_paths, natural, tokens};
pub use menu::{HostAction, MenuItem, host_action_destructive, host_action_icon, merge_search_results, replace_search_files};
use rokan_core::zone;
pub use types::{
    ColumnDef, DetailLine, GroupHost, GroupHostsPage, GroupLine, GroupNode, HostFilter, HostRow, HostStatus, HostStatusFilter, HostsContent, HostsSnapshot,
    RowsPage, Scope, ScopeCounts, SearchKind, SearchResult, Section, TagCount,
};

use crate::ai::{MoveApproval, approved};
use crate::app::{AppError, Core, ModelId, failed};
use crate::backend::{BResult, Backend};
use crate::background::Background;
use crate::costs::CostText;
use crate::errors::error_text;
use crate::forwards::Forwards;
use crate::i18n::{self, Arg, Text};
use crate::sessions::SessionEndpoint;
use crate::settings::{self, TableState};
use jiff::Timestamp;
use rokan_core::connections::ConnectionProfile;
use rokan_core::groups::Group;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use uuid::Uuid;

const TABLE: &str = "hosts";

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Hosts {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    forwards: Arc<Forwards>,
    background: Arc<Background>,
    recents: Arc<crate::recents::Recents>,
    state: Mutex<State>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Hosts {
    pub fn state(&self) -> HostsSnapshot {
        let lang = i18n::current();
        let state = self.inner.lock();
        let (groups, entries) = (&state.data.groups, &state.data.entries);
        let counted = |keep: &dyn Fn(&Entry) -> bool| count(entries.iter().filter(|entry| keep(entry)).count());
        let mut display_count = if state.sections.is_empty() { count(state.visible.len()) } else { 0 };
        let sections = state
            .sections
            .iter()
            .map(|&(group, start, count)| {
                let id = group.map(|g| groups[g as usize].group.id);
                let collapsed = state.collapsed.contains(&id);
                let header = display_count;
                display_count += 1 + if collapsed { 0 } else { count };
                Section {
                    header,
                    collapsed,
                    group: id.map(|id| id.to_string()),
                    title: group.map_or_else(|| Text::new("hosts-ungrouped").render(&lang), |g| groups[g as usize].path.clone()),
                    start,
                    count,
                }
            })
            .collect();
        let (total, shown, desktops) = (count(entries.len()), count(state.visible.len()), count(state.desktops.len()));
        let connected = counted(&|entry| connected(entry, &state.statuses));
        let alerting = counted(&|entry| state.alerting.contains(&entry.profile.id));
        let text = |id| Text::new(id).render(&lang);
        let filters = [
            (HostStatusFilter::All, "ui-activity-all", total),
            (HostStatusFilter::Connected, "ui-host-status-connected", connected),
            (HostStatusFilter::Disconnected, "ui-host-status-idle", total - connected),
            (HostStatusFilter::Alerting, "ui-hosts-filter-alerting", alerting),
        ]
        .map(|(filter, title, count)| HostFilter {
            filter,
            title: text(title),
            count,
        });
        HostsSnapshot {
            title: match &state.scope {
                Scope::All => text("ui-scope-all"),
                Scope::Favorites => text("ui-scope-favorites"),
                Scope::Recent => text("ui-scope-recent"),
                Scope::Group { id } => {
                    let group = groups.iter().find(|entry| entry.group.id.to_string() == *id);
                    group.map(|entry| entry.group.name.clone()).unwrap_or_default()
                }
                Scope::Tag { tag } => format!("#{tag}"),
            },
            content: match (total, shown + desktops) {
                (0, _) if state.loading => HostsContent::Loading,
                (0, _) => HostsContent::Empty,
                (_, 0) => HostsContent::NoMatch,
                _ => HostsContent::Table,
            },
            no_match_note: (!state.query.is_empty()).then(|| {
                let filter = filters.iter().find(|item| item.filter == state.filter).unwrap().title.clone();
                let note = Text::new("ui-hosts-no-match-note").arg("query", Arg::Str(state.query.clone()));
                note.arg("filter", Arg::Str(filter)).render(&lang)
            }),
            filters: filters.into(),
            revision: state.revision,
            total,
            shown,
            connected,
            alerting,
            favorites: counted(&|entry| entry.profile.favorite),
            query: state.query.clone(),
            scope: state.scope.clone(),
            status_filter: state.filter,
            sort: state.sort.clone(),
            grouped: state.grouped,
            sections,
            display_count,
            desktops,
            desktops_collapsed: state.desktops_collapsed,
            selected: state
                .selected
                .as_deref()
                .and_then(|id| state.data.position(id))
                .map(|i| state.row(i, Timestamp::now().as_second(), &zone::system(), &lang)),
            columns: COLUMNS
                .iter()
                .map(|column| ColumnDef {
                    id: column.id.into(),
                    title: Text::new(column.title).render(&lang),
                    default_width: column.width,
                    min_width: column.min,
                    priority: column.priority,
                    default_visible: column.visible,
                    sortable: column.sort.is_some(),
                })
                .collect(),
            groups: groups
                .iter()
                .zip(state.matching())
                .enumerate()
                .map(|(g, (entry, matching))| GroupNode {
                    id: entry.group.id.to_string(),
                    parent: entry.group.parent.map(|parent| parent.to_string()),
                    name: entry.group.name.clone(),
                    count: entry.count,
                    members: count(state.group_members(Some(count(g))).len()),
                    matching,
                })
                .collect(),
            ungrouped: count(state.group_members(None).len()),
            tags: state.data.tags.iter().map(|(tag, _)| tag.clone()).collect(),
            tag_counts: state.data.tags.iter().map(|(tag, n)| TagCount { name: tag.clone(), count: *n }).collect(),
            loading: state.loading,
            refresh_error: state.refresh_error.as_ref().map(|text| text.render(&lang)),
        }
    }

    pub fn toggle_section(&self, group: Option<String>) {
        let Ok(id) = parse_optional(group.as_deref()) else { return };
        {
            let mut state = self.inner.lock();
            if !state.sections.iter().any(|&(g, _, _)| g.map(|i| state.data.groups[i as usize].group.id) == id) {
                return;
            }
            if !state.collapsed.remove(&id) {
                state.collapsed.insert(id);
            }
        }
        self.inner.core.notify_only(ModelId::Hosts);
    }

    pub fn toggle_desktops(&self) {
        {
            let mut state = self.inner.lock();
            state.desktops_collapsed = !state.desktops_collapsed;
        }
        self.inner.core.notify_only(ModelId::Hosts);
    }

    /// Whether `window` picks hosts for a batch now. All hosts are in the table while one does.
    pub fn set_batch(&self, window: String, on: bool) {
        let changed = {
            let mut state = self.inner.lock();
            let before = state.batches.is_empty();
            match on {
                true => state.batches.insert(window),
                false => state.batches.remove(&window),
            };
            let changed = state.batches.is_empty() != before;
            if changed {
                state.refresh();
            }
            changed
        };
        if changed {
            self.inner.notify();
        }
    }

    pub fn select_host(&self, id: Option<String>) {
        {
            let mut state = self.inner.lock();
            let id = id.filter(|id| state.data.get(id).is_some());
            if id == state.selected {
                return;
            }
            state.selected = id;
            state.selections += 1;
        }
        self.inner.core.notify_only(ModelId::Hosts);
    }

    pub fn rows(&self, offset: u32, limit: u32) -> RowsPage {
        self.page(offset, limit, &i18n::current(), Timestamp::now().as_second())
    }

    /// The hosts that have a card, in the order of the table without its groups.
    pub fn desktop_rows(&self) -> Vec<HostRow> {
        let (now, tz, lang) = (Timestamp::now().as_second(), zone::system(), i18n::current());
        let state = self.inner.lock();
        state.desktops.iter().map(|&i| state.row(i, now, &tz, &lang)).collect()
    }

    pub fn requires_edit(&self, id: String) -> bool {
        self.inner.lock().data.get(&id).is_none_or(|entry| !entry.profile.incomplete.is_empty())
    }

    pub fn row(&self, id: String) -> Option<HostRow> {
        let tz = zone::system();
        let state = self.inner.lock();
        let i = state.data.position(&id)?;
        Some(state.row(i, Timestamp::now().as_second(), &tz, &i18n::current()))
    }

    pub fn group_hosts(&self, group: Option<String>, offset: u32, limit: u32) -> GroupHostsPage {
        let state = self.inner.lock();
        let data = &state.data;
        let group = match group {
            Some(id) => match Uuid::parse_str(&id)
                .ok()
                .and_then(|id| data.groups.iter().position(|entry| entry.group.id == id))
            {
                Some(g) => Some(count(g)),
                None => {
                    return GroupHostsPage {
                        revision: state.revision,
                        hosts: Vec::new(),
                    };
                }
            },
            None => None,
        };
        let members = state.group_members(group);
        let lang = i18n::current();
        let start = (offset as usize).min(members.len());
        let end = start.saturating_add(limit as usize).min(members.len());
        GroupHostsPage {
            revision: state.revision,
            hosts: members[start..end]
                .iter()
                .map(|&i| {
                    let entry = &data.entries[i as usize];
                    let status = status(entry, &state.statuses, &lang);
                    GroupHost {
                        id: entry.profile.id.to_string(),
                        name: entry.profile.name.clone(),
                        status_text: status.text(state.authenticating.contains(&entry.profile.id), &lang),
                        status,
                    }
                })
                .collect(),
        }
    }

    /// Whether there is anything to disconnect. A pinned host keeps its background connection.
    pub fn can_disconnect(&self, id: String) -> bool {
        let Ok(id) = Uuid::parse_str(&id) else { return false };
        let pinned = self.inner.core.settings.pinned().hosts.contains(&id);
        self.inner.lock().can_disconnect(id, pinned)
    }

    pub async fn reload(&self) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.reload().await.map_err(|e| failed(&e)) }).await
    }

    pub fn set_query(&self, query: String) {
        self.inner.edit(|state| {
            state.tokens = tokens(&query);
            state.query = query;
            state.index_members();
            state.refresh();
        });
    }

    pub fn set_scope(&self, scope: Scope) {
        self.inner.edit(|state| {
            state.scope = scope;
            state.refresh();
        });
    }

    pub fn set_status_filter(&self, filter: HostStatusFilter) {
        self.inner.edit(|state| {
            state.filter = filter;
            state.refresh();
        });
    }

    pub async fn set_sort(&self, column: String, ascending: bool) -> Result<(), AppError> {
        let (sort, key) = SORT.requested(column, ascending)?;
        let saved = sort.clone();
        let written = self
            .inner
            .persist(|table| table.sort = Some(saved), |state| (state.sort, state.key) = (sort, key))?;
        settings::wait(written).await
    }

    pub async fn set_grouped(&self, grouped: bool) -> Result<(), AppError> {
        let written = self.inner.persist(|table| table.grouped = grouped, |state| state.grouped = grouped)?;
        settings::wait(written).await
    }

    pub async fn set_favorite(&self, ids: Vec<String>, favorite: bool) -> Result<(), AppError> {
        self.change(move |backend| async move { backend.set_favorite(parse_all(&ids)?, favorite).await })
            .await
    }

    pub async fn set_tags(&self, id: String, tags: Vec<String>) -> Result<(), AppError> {
        self.change(move |backend| async move { backend.set_tags(parse(&id)?, tags).await }).await
    }

    pub async fn move_to_group(&self, ids: Vec<String>, group: Option<String>, approval: Option<Arc<MoveApproval>>) -> Result<(), AppError> {
        self.change(move |backend| async move {
            let group = parse_optional(group.as_deref())?;
            approved(&*backend, group, approval.as_deref()).await?;
            backend.move_connections(parse_all(&ids)?, group).await
        })
        .await
    }

    pub async fn delete(&self, ids: Vec<String>, keep: Vec<String>) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.delete(ids, keep).await }).await
    }

    pub async fn create_group(&self, parent: Option<String>, name: String) -> Result<String, AppError> {
        self.change(move |backend| async move {
            let group = backend.create_group(parse_optional(parent.as_deref())?, name).await?;
            Ok(group.id.to_string())
        })
        .await
    }

    pub async fn rename_group(&self, id: String, name: String) -> Result<(), AppError> {
        self.change(move |backend| async move { backend.rename_group(parse(&id)?, name).await.map(drop) })
            .await
    }

    pub async fn delete_group(&self, id: String) -> Result<(), AppError> {
        self.change(move |backend| async move { backend.delete_group(parse(&id)?).await }).await
    }

    pub fn command_targets(&self) -> Vec<crate::batch::BatchTarget> {
        self.batch_targets(None)
    }

    pub fn address(&self, id: String) -> String {
        self.inner.lock().data.get(&id).map_or_else(String::new, |entry| address(&entry.profile))
    }

    pub fn menu(&self, ids: Vec<String>) -> Vec<MenuItem> {
        self.inner.menu(&ids)
    }
}

impl State {
    fn batch_entries(&self, ids: Option<&HashSet<String>>) -> Vec<&Entry> {
        let mut entries: Vec<_> = match ids {
            Some(ids) => ids.iter().filter_map(|id| self.data.get(id)).collect(),
            None => self.data.entries.iter().collect(),
        };
        entries.sort_unstable_by_key(|entry| entry.name_rank);
        entries
    }
}

impl Hosts {
    pub(crate) fn global_matches(
        &self,
        query: &str,
        current: Option<String>,
        latency: HashMap<String, u32>,
        warnings: HashMap<String, String>,
    ) -> Vec<SearchResult> {
        self.inner.search(query, current, latency, warnings)
    }

    pub fn batch_targets(&self, ids: Option<&HashSet<String>>) -> Vec<crate::batch::BatchTarget> {
        let state = self.inner.lock();
        state
            .batch_entries(ids)
            .into_iter()
            .map(|entry| crate::batch::BatchTarget {
                route: crate::pins::route(&entry.profile, |id| state.data.profile(id))
                    .into_iter()
                    .map(|(id, revision)| crate::batch::BatchHop { id: id.to_string(), revision })
                    .collect(),
                id: entry.profile.id.to_string(),
                name: entry.profile.name.clone(),
                address: address(&entry.profile),
                user: entry.profile.user.clone(),
                group: entry.profile.group.map(|id| id.to_string()),
                connected: data::connected(entry, &state.statuses),
            })
            .collect()
    }

    pub fn visible_ids(&self, revision: u64) -> Option<Vec<String>> {
        let state = self.inner.lock();
        (state.revision == revision).then(|| {
            state
                .visible
                .iter()
                .chain(&state.desktops)
                .map(|&i| state.data.entries[i as usize].profile.id.to_string())
                .collect()
        })
    }

    pub fn selected_ids(&self, ids: &HashSet<String>) -> Vec<String> {
        self.inner
            .lock()
            .batch_entries(Some(ids))
            .into_iter()
            .map(|e| e.profile.id.to_string())
            .collect()
    }

    pub fn batch_row(&self, id: &str) -> Option<(String, String, bool)> {
        let state = self.inner.lock();
        let entry = state.data.get(id)?;
        let mut detail = entry.profile.user.clone();
        if let Some(group) = entry.group {
            if !detail.is_empty() {
                detail.push_str(" · ")
            }
            detail.push_str(&state.data.groups[group as usize].path);
        }
        Some((entry.profile.name.clone(), detail, data::connected(entry, &state.statuses)))
    }

    pub(crate) fn new(core: Arc<Core>, forwards: Arc<Forwards>, background: Arc<Background>, recents: Arc<crate::recents::Recents>) -> Hosts {
        let (sort, key) = default_sort();
        let state = State {
            generation: 0,
            loading: false,
            refresh_error: None,
            revision: 0,
            query: String::new(),
            tokens: Vec::new(),
            scope: Scope::All,
            filter: HostStatusFilter::All,
            alerting: HashSet::new(),
            costs: HashMap::new(),
            sort,
            key,
            grouped: true,
            sessions: HashMap::new(),
            background: HashMap::new(),
            statuses: HashMap::new(),
            authenticating: HashSet::new(),
            sessions_seq: 0,
            data: Arc::default(),
            order: Vec::new(),
            visible: Vec::new(),
            selected: None,
            selections: 0,
            collapsed: HashSet::new(),
            carded: HashSet::new(),
            batches: HashSet::new(),
            desktops: Vec::new(),
            desktops_collapsed: false,
            sections: Vec::new(),
            members: Vec::new(),
        };
        Hosts {
            inner: Arc::new(Inner {
                core,
                forwards,
                background,
                recents,
                state: Mutex::new(state),
            }),
        }
    }

    pub fn set_sessions(&self, seq: u64, counts: HashMap<Uuid, HostStatus>) {
        self.inner.core.notify_many(&self.update_sessions(seq, counts));
    }

    pub(crate) fn update_sessions(&self, seq: u64, counts: HashMap<Uuid, HostStatus>) -> Vec<ModelId> {
        let mut state = self.inner.lock();
        if seq <= state.sessions_seq {
            return Vec::new();
        }
        state.sessions_seq = seq;
        state.sessions = counts;
        self.inner.merge(&mut state)
    }

    pub(crate) fn update_background(&self, statuses: HashMap<Uuid, HostStatus>) -> Vec<ModelId> {
        let mut state = self.inner.lock();
        state.background = statuses;
        self.inner.merge(&mut state)
    }

    pub(crate) fn authenticating(&self, ids: HashSet<Uuid>) -> bool {
        let mut state = self.inner.lock();
        if state.authenticating == ids {
            return false;
        }
        let changed = state
            .authenticating
            .symmetric_difference(&ids)
            .any(|id| matches!(state.statuses.get(id), Some(HostStatus::Connecting { .. })));
        state.authenticating = ids;
        if changed {
            state.revision += 1;
        }
        changed
    }

    pub(crate) fn update_alerting(&self, alerting: HashSet<Uuid>) -> bool {
        let mut state = self.inner.lock();
        if state.alerting == alerting {
            return false;
        }
        state.alerting = alerting;
        state.refresh();
        true
    }

    pub(crate) fn update_costs(&self, costs: HashMap<Uuid, CostText>) -> bool {
        let mut state = self.inner.lock();
        if state.costs == costs {
            return false;
        }
        state.costs = costs;
        state.revision += 1;
        true
    }

    pub(crate) fn catalogue(&self) -> Catalogue {
        let state = self.inner.lock();
        let connected = state.statuses.iter().filter(|(_, status)| matches!(status, HostStatus::Connected { .. }));
        Catalogue {
            data: state.data.clone(),
            connected: connected.map(|(id, _)| *id).collect(),
        }
    }

    pub(crate) fn set_carded(&self, carded: HashSet<Uuid>) {
        {
            let mut state = self.inner.lock();
            if state.carded == carded {
                return;
            }
            state.carded = carded;
            state.refresh();
        }
        self.inner.notify();
    }

    pub(crate) fn ids(&self) -> Vec<Uuid> {
        self.inner.lock().data.entries.iter().map(|entry| entry.profile.id).collect()
    }

    pub(crate) async fn refresh(&self) {
        let _ = self.inner.reload().await;
    }

    pub(crate) async fn remove(&self, ids: Vec<String>, keep: Vec<String>) -> Result<(), AppError> {
        self.inner.delete(ids, keep).await
    }

    pub(crate) async fn enable_shell_integration(&self, id: String) -> Result<(), AppError> {
        self.change(move |backend| async move { backend.enable_shell_integration(parse(&id)?).await })
            .await
    }

    pub(crate) fn login_key(&self, id: Uuid) -> Option<String> {
        self.inner.lock().data.login_key(id).map(str::to_owned)
    }

    pub(crate) fn name(&self, id: Uuid) -> String {
        self.known(id).unwrap_or_else(|| id.to_string())
    }

    pub(crate) fn name_at(&self, id: Uuid, host: &str, port: u16) -> String {
        let moved = self.inner.lock().data.profile(id).is_some_and(|p| (p.host.as_str(), p.port) != (host, port));
        if moved { address_of("", host, port) } else { self.name(id) }
    }

    pub(crate) fn confirmed_route(&self, id: Uuid, target: &crate::batch::BatchTarget) -> Option<rokan_core::ssh::Route> {
        let state = self.inner.lock();
        let profile = state.data.profile(id)?;
        let route = crate::pins::route(profile, |id| state.data.profile(id));
        (profile.name == target.name
            && address(profile) == target.address
            && route.len() == profile.jump.len() + 1
            && route
                .iter()
                .map(|(id, revision)| crate::batch::BatchHop {
                    id: id.to_string(),
                    revision: *revision,
                })
                .eq(target.route.iter().cloned()))
        .then_some(rokan_core::ssh::Route(route))
    }

    pub(crate) fn selection(&self) -> (Option<String>, u64) {
        let state = self.inner.lock();
        (state.selected.clone(), state.selections)
    }

    pub(crate) fn known(&self, id: Uuid) -> Option<String> {
        self.inner.lock().data.name(id).map(str::to_owned)
    }

    pub(crate) fn profile<T>(&self, id: Uuid, read: impl FnOnce(&ConnectionProfile) -> T) -> Option<T> {
        self.inner.lock().data.profile(id).map(read)
    }

    pub(crate) fn names(&self) -> Vec<(Uuid, String, bool)> {
        let state = self.inner.lock();
        let entries = state.batch_entries(None);
        let mut counts = HashMap::new();
        for entry in &entries {
            *counts.entry(entry.profile.name.as_str()).or_insert(0) += 1;
        }
        let name = |profile: &ConnectionProfile| match counts[profile.name.as_str()] {
            1 => profile.name.clone(),
            _ => format!("{} · {}", profile.name, profile.host),
        };
        let row = |entry: &&Entry| (entry.profile.id, name(&entry.profile), connected(entry, &state.statuses));
        entries.iter().map(row).collect()
    }

    pub(crate) fn endpoint(&self, id: Uuid) -> Option<SessionEndpoint> {
        self.inner.lock().data.profile(id).map(|p| SessionEndpoint {
            user: p.user.clone(),
            host: p.host.clone(),
            port: p.port,
            encoding: p.options.encoding.clone(),
        })
    }

    fn page(&self, offset: u32, limit: u32, lang: &str, now: i64) -> RowsPage {
        let tz = zone::system();
        let state = self.inner.lock();
        let start = (offset as usize).min(state.visible.len());
        let end = start.saturating_add(limit as usize).min(state.visible.len());
        RowsPage {
            revision: state.revision,
            rows: state.visible[start..end].iter().map(|&i| state.row(i, now, &tz, lang)).collect(),
        }
    }

    async fn change<T, F>(&self, work: impl FnOnce(Arc<dyn Backend>) -> F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: Future<Output = BResult<T>> + Send + 'static,
    {
        let inner = self.inner.clone();
        let work = work(self.inner.core.backend.clone());
        self.inner
            .core
            .exec(async move {
                let value = work.await.map_err(|e| failed(&e))?;
                let _ = inner.reload().await;
                Ok(value)
            })
            .await
    }
}

fn published(p: &ConnectionProfile) -> (&str, &str, &str, u16, &str) {
    (&p.name, &p.user, &p.host, p.port, &p.options.encoding)
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn notify(&self) {
        self.core.notify(ModelId::Hosts);
    }

    fn edit(&self, edit: impl FnOnce(&mut State)) {
        edit(&mut self.lock());
        self.notify();
    }

    /// A session tells more than a background connection, which counts where no session does.
    fn merge(&self, state: &mut State) -> Vec<ModelId> {
        let mut statuses = state.background.clone();
        let sessions = state.sessions.iter().filter(|(_, status)| **status != HostStatus::Idle);
        statuses.extend(sessions.map(|(id, status)| (*id, status.clone())));
        if state.statuses == statuses {
            return Vec::new();
        }
        state.statuses = statuses;
        state.sort_rows();
        state.refresh();
        match self.forwards.update_connected(&state.statuses) {
            true => vec![ModelId::Forwards, ModelId::Hosts],
            false => vec![ModelId::Hosts],
        }
    }

    fn persist(&self, table: impl FnOnce(&mut TableState), edit: impl FnOnce(&mut State)) -> Result<settings::Written, AppError> {
        let written = {
            let mut state = self.lock();
            let written = self.core.settings.edit_table(TABLE, table)?;
            edit(&mut state);
            state.sort_rows();
            state.refresh();
            written
        };
        self.notify();
        Ok(written)
    }

    async fn reload(&self) -> BResult<()> {
        let generation = {
            let mut state = self.lock();
            state.generation += 1;
            state.loading = true;
            state.generation
        };
        self.notify();
        let loaded = self.load().await.map(|(connections, groups, keys)| Data::build(connections, groups, keys));
        let edit = self.background.catalog_edit().await;
        let result = {
            let mut state = self.lock();
            if state.generation != generation {
                return Ok(());
            }
            state.loading = false;
            let table = self.core.settings.table(TABLE);
            state.refresh_error = loaded.as_ref().err().map(error_text);
            let republished = loaded.as_ref().is_ok_and(|data| {
                state.data.entries.is_empty()
                    || state
                        .data
                        .entries
                        .iter()
                        .any(|entry| data.profile(entry.profile.id).map(published) != Some(published(&entry.profile)))
            });
            loaded.map(|data| {
                state.apply(data, table.as_ref());
                (republished, state.data.clone())
            })
        };
        let named = result
            .as_ref()
            .is_ok_and(|(_, catalog)| self.core.name_records(|id| catalog.name(id).map(str::to_owned)));
        let changes = result.as_ref().ok().map(|(_, catalog)| self.background.hosts_changed(catalog, edit));
        let result = result.map(|(republished, _)| republished);
        if let Some(changes) = changes {
            changes.await;
        }
        if named {
            self.core.notify(ModelId::Activity);
        }
        if matches!(result, Ok(true)) {
            self.core.notify_many(&[ModelId::Hosts, ModelId::Sessions, ModelId::Prompts]);
        } else {
            self.notify();
        }
        if result.is_ok() {
            self.forwards.hosts_changed().await;
        }
        result.map(drop)
    }

    async fn load(&self) -> BResult<(Vec<ConnectionProfile>, Vec<Group>, Vec<rokan_core::keys::KeyInfo>)> {
        let connections = self.core.backend.connections().await?;
        let groups = self.core.backend.groups().await?;
        let keys = self.core.backend.keys().await?;
        Ok((connections, groups, keys))
    }
}

impl HostStatus {
    pub(crate) fn text(&self, authenticating: bool, lang: &str) -> String {
        use i18n::Arg;
        let tf = |id, args: &[(&str, Arg)]| i18n::tf_in(lang, id, args);
        let t = |id| tf(id, &[]);
        match self {
            Self::Idle => t("ui-host-status-idle"),
            Self::Connected { sessions: 0 } => t("ui-host-status-connected"),
            Self::Connected { sessions } => tf("ui-host-status-sessions", &[("n", Arg::Num((*sessions).into()))]),
            Self::Connecting { .. } => t(if authenticating { "ui-host-authenticating" } else { "ui-host-connecting" }),
            Self::Reconnecting { attempt, in_secs, .. } => tf(
                "ui-host-reconnecting",
                &[("attempt", Arg::Str(attempt.to_string())), ("secs", Arg::Str(in_secs.to_string()))],
            ),
            Self::LoginFailed { reason } => tf("ui-host-login-reason", &[("reason", Arg::Str(reason.clone()))]),
            Self::Failed { .. } => t("ui-host-failed"),
            Self::HostKey { changed, .. } => t(if *changed { "ui-host-key-changed" } else { "ui-prompt-hostkey-title" }),
            Self::Background { reason, .. } => reason.clone().unwrap_or_else(|| t("ui-host-connecting")),
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn group_lines(groups: Vec<GroupNode>, ungrouped: u32, filtered: bool, terminal: bool, toggled: Vec<Option<String>>) -> Vec<GroupLine> {
    let open = |id: &Option<String>| toggled.contains(id) != terminal;
    let mut children: HashMap<Option<String>, Vec<GroupNode>> = HashMap::new();
    for group in groups.into_iter().filter(|group| !terminal || !filtered || group.matching > 0) {
        children.entry(group.parent.clone()).or_default().push(group);
    }
    let mut under = |parent: Option<String>, depth| {
        let groups = children.remove(&parent).unwrap_or_default().into_iter().rev();
        groups
            .map(move |group| GroupLine::Group {
                open: open(&Some(group.id.clone())),
                group,
                depth,
            })
            .collect::<Vec<_>>()
    };
    let mut lines = Vec::new();
    let mut waiting = Vec::new();
    if terminal && ungrouped > 0 {
        let open = open(&None);
        waiting.extend(open.then_some(GroupLine::Hosts {
            group: None,
            count: ungrouped,
            depth: 0,
        }));
        waiting.push(GroupLine::Ungrouped { open });
    }
    waiting.extend(under(None, 0));
    while let Some(line) = waiting.pop() {
        if let GroupLine::Group { group, depth, open: true } = &line {
            let id = Some(group.id.clone());
            let hosts = (group.members > 0).then(|| GroupLine::Hosts {
                group: id.clone(),
                count: group.members,
                depth: depth + u32::from(!terminal),
            });
            let (last, first) = if terminal { (None, hosts) } else { (hosts, None) };
            waiting.extend(last.into_iter().chain(under(id, depth + 1)).chain(first));
        }
        lines.push(line);
    }
    lines
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SidebarTone {
    Stale,
    Normal,
    High,
    Alert,
}

pub(crate) fn sidebar_tone(stale: bool, cpu: crate::monitor::MonitorLevel, disk: crate::monitor::MonitorLevel) -> SidebarTone {
    use crate::monitor::MonitorLevel::*;
    match (stale, cpu, disk) {
        (true, ..) => SidebarTone::Stale,
        (_, Alert, _) | (_, _, Alert) => SidebarTone::Alert,
        (_, High, _) => SidebarTone::High,
        _ => SidebarTone::Normal,
    }
}
