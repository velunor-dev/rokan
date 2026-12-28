//! Host catalog indices, filtering and table order. Keep group membership independent of
//! table scope and status filters. Reverse only the primary sort key to preserve tie order.
//! Expose jump names in route order without credentials.
//!
//! `visible` holds the rows of the table and `desktops` the hosts that have a card instead. Picking hosts for a batch
//! needs the check boxes of the table, so all hosts are in it while any window is in `batches`.
//!
//! `Catalogue` is the hosts as they were at one time, for the costs that name them.

use super::{HostRow, HostStatus, HostStatusFilter, Scope};
use crate::backend::{BResult, BackendError};
use crate::costs::{CostHost, CostText};
use crate::format;
use crate::i18n::Text;
use crate::settings::{SortState, TableState};
use crate::sort::Columns;
use crate::text::fold;
use jiff::tz::TimeZone;
use rokan_core::connections::{AuthRef, ConnectionError, ConnectionProfile};
use rokan_core::groups::Group;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

const RECENT: usize = 20;
const DEFAULT_PORT: u16 = 22;

pub(super) struct Column {
    pub(super) id: &'static str,
    pub(super) title: &'static str,
    pub(super) width: u32,
    pub(super) min: u32,
    pub(super) priority: u32,
    pub(super) visible: bool,
    pub(super) sort: Option<SortKey>,
}

const fn column(id: &'static str, title: &'static str, width: u32, min: u32, priority: u32, visible: bool, sort: Option<SortKey>) -> Column {
    Column {
        id,
        title,
        width,
        min,
        priority,
        visible,
        sort,
    }
}

pub(super) const SORT: Columns<Column, SortKey> = Columns(&COLUMNS, |c| (c.id, c.sort));
pub(super) const COLUMNS: [Column; 20] = [
    column("name", "hosts-column-name", 168, 104, 0, true, Some(SortKey::Name)),
    column("host", "hosts-column-host", 176, 104, 1, true, Some(SortKey::Host)),
    column("os", "hosts-column-os", 112, 72, 2, true, None),
    column("cpu", "hosts-column-cpu", 88, 64, 4, true, None),
    column("memory", "hosts-column-memory", 88, 64, 4, true, None),
    column("disk", "hosts-column-disk", 88, 64, 3, true, None),
    column("load", "hosts-column-load", 56, 48, 2, false, None),
    column("network", "hosts-column-network", 112, 96, 2, false, None),
    column("latency", "hosts-column-latency", 72, 56, 2, true, None),
    column("expires", "hosts-column-expires", 80, 64, 2, false, None),
    column("user", "hosts-column-user", 112, 64, 3, false, Some(SortKey::User)),
    column("port", "hosts-column-port", 64, 48, 1, false, Some(SortKey::Port)),
    column("group", "hosts-column-group", 144, 80, 2, false, Some(SortKey::Group)),
    column("tags", "hosts-column-tags", 144, 80, 1, false, None),
    column("last_used", "hosts-column-last-used", 120, 80, 2, false, Some(SortKey::LastUsed)),
    column("auth", "hosts-column-auth", 112, 72, 1, false, None),
    column("status", "hosts-column-status", 88, 64, 3, false, Some(SortKey::Status)),
    column("uptime", "hosts-column-uptime", 112, 72, 1, false, None),
    column("kernel", "hosts-column-kernel", 144, 72, 1, false, None),
    column("actions", "hosts-column-actions", 104, 96, 0, true, None),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SortKey {
    Name,
    Host,
    User,
    Port,
    Group,
    LastUsed,
    Status,
}

pub(super) struct State {
    pub(super) generation: u64,
    pub(super) loading: bool,
    pub(super) refresh_error: Option<Text>,
    pub(super) revision: u64,
    pub(super) query: String,
    pub(super) tokens: Vec<String>,
    pub(super) scope: Scope,
    pub(super) filter: HostStatusFilter,
    pub(super) alerting: HashSet<Uuid>,
    pub(super) costs: HashMap<Uuid, CostText>,
    pub(super) sort: SortState,
    pub(super) key: SortKey,
    pub(super) grouped: bool,
    pub(super) authenticating: HashSet<Uuid>,
    pub(super) sessions: HashMap<Uuid, HostStatus>,
    pub(super) background: HashMap<Uuid, HostStatus>,
    pub(super) statuses: HashMap<Uuid, HostStatus>,
    pub(super) sessions_seq: u64,
    pub(super) data: Arc<Data>,
    pub(super) order: Vec<u32>,
    pub(super) visible: Vec<u32>,
    pub(super) selected: Option<String>,
    pub(super) selections: u64,
    pub(super) collapsed: HashSet<Option<Uuid>>,
    pub(super) carded: HashSet<Uuid>,
    pub(super) batches: HashSet<String>,
    pub(super) desktops: Vec<u32>,
    pub(super) desktops_collapsed: bool,
    pub(super) sections: Vec<(Option<u32>, u32, u32)>,
    pub(super) members: Vec<Vec<u32>>,
}

#[derive(Default)]
pub(crate) struct Data {
    pub(super) entries: Vec<Entry>,
    index: HashMap<Uuid, u32>,
    by_name: Vec<u32>,
    pub(super) groups: Vec<GroupEntry>,
    pub(super) tags: Vec<(String, u32)>,
    keys: HashMap<Uuid, String>,
}

#[derive(Clone, Default)]
pub(crate) struct Catalogue {
    pub(super) data: Arc<Data>,
    pub(super) connected: HashSet<Uuid>,
}

impl PartialEq for Catalogue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.data, &other.data) && self.connected == other.connected
    }
}

impl Catalogue {
    pub(crate) fn host(&self, id: Uuid) -> Option<CostHost> {
        self.data.index.get(&id).map(|&i| self.shown(&self.data.entries[i as usize]))
    }

    pub(crate) fn without(&self, listed: &HashSet<Uuid>) -> Vec<CostHost> {
        let entries = self.data.by_name.iter().map(|&i| &self.data.entries[i as usize]);
        entries
            .filter(|entry| !listed.contains(&entry.profile.id))
            .map(|entry| self.shown(entry))
            .collect()
    }

    fn shown(&self, entry: &Entry) -> CostHost {
        let profile = &entry.profile;
        CostHost {
            connection: profile.id.to_string(),
            name: profile.name.clone(),
            address: address_of("", &profile.host, profile.port),
            group: entry.group.map_or_else(String::new, |g| self.data.groups[g as usize].path.clone()),
            connected: self.connected.contains(&profile.id),
        }
    }
}

pub(super) struct Entry {
    pub(super) profile: ConnectionProfile,
    pub(super) group: Option<u32>,
    name: String,
    rest: String,
    pub(super) name_rank: u32,
    host_rank: u32,
    user_rank: u32,
}

pub(super) struct GroupEntry {
    pub(super) group: Group,
    parent: Option<u32>,
    pub(super) path: String,
    pub(super) count: u32,
    pub(super) members: u32,
}

impl State {
    pub(super) fn apply(&mut self, data: Data, table: Option<&TableState>) {
        if self.selected.as_deref().is_some_and(|id| data.get(id).is_none()) {
            self.selected = None;
        }
        self.data = Arc::new(data);
        (self.sort, self.key) = SORT.saved(table).unwrap_or_else(default_sort);
        self.grouped = table.is_none_or(|table| table.grouped);
        self.sort_rows();
        self.index_members();
        self.refresh();
    }

    pub(super) fn index_members(&mut self) {
        let data = &self.data;
        let mut members = vec![Vec::new(); data.groups.len() + 1];
        for &i in &data.by_name {
            let entry = &data.entries[i as usize];
            if self.tokens.iter().all(|token| entry.matches(token)) {
                members[entry.group.map_or(data.groups.len(), |g| g as usize)].push(i);
            }
        }
        self.members = members;
    }

    pub(super) fn group_members(&self, group: Option<u32>) -> &[u32] {
        let ungrouped = self.data.groups.len();
        self.members.get(group.map_or(ungrouped, |g| g as usize)).map_or(&[], Vec::as_slice)
    }

    pub(super) fn matching(&self) -> Vec<u32> {
        let groups = &self.data.groups;
        let mut matching: Vec<u32> = (0..groups.len()).map(|g| count(self.group_members(Some(count(g))).len())).collect();
        for g in (0..groups.len()).rev() {
            if let Some(parent) = groups[g].parent {
                matching[parent as usize] += matching[g];
            }
        }
        matching
    }

    pub(super) fn sort_rows(&mut self) {
        let mut order: Vec<u32> = (0..count(self.data.entries.len())).collect();
        self.sort(&mut order, self.grouped);
        self.order = order;
    }

    fn sort(&self, rows: &mut [u32], grouped: bool) {
        let entries = &self.data.entries;
        let status: Vec<u8> = match self.key {
            SortKey::Status => entries.iter().map(|entry| u8::from(!connected(entry, &self.statuses))).collect(),
            _ => Vec::new(),
        };
        let (key, ascending) = (self.key, self.sort.ascending);
        rows.sort_unstable_by(|&i, &j| {
            let (a, b) = (&entries[i as usize], &entries[j as usize]);
            let group = if grouped { group_rank(a).cmp(&group_rank(b)) } else { Ordering::Equal };
            let primary = match key {
                SortKey::Name => a.name_rank.cmp(&b.name_rank),
                SortKey::Host => a.host_rank.cmp(&b.host_rank),
                SortKey::User => a.user_rank.cmp(&b.user_rank),
                SortKey::Port => a.profile.port.cmp(&b.profile.port),
                SortKey::Group => group_rank(a).cmp(&group_rank(b)),
                SortKey::LastUsed => a.profile.last_used_at.cmp(&b.profile.last_used_at),
                SortKey::Status => status[i as usize].cmp(&status[j as usize]),
            };
            let primary = if ascending { primary } else { primary.reverse() };
            group.then(primary).then(by_name(a, b))
        });
    }

    pub(super) fn refresh(&mut self) {
        let data = &self.data;
        let within = match &self.scope {
            Scope::Group { id } => data.subtree(id),
            _ => Vec::new(),
        };
        let keep = |entry: &Entry| {
            let profile = &entry.profile;
            let scoped = match &self.scope {
                Scope::All | Scope::Recent => true,
                Scope::Favorites => profile.favorite,
                Scope::Tag { tag } => profile.tags.contains(tag),
                Scope::Group { .. } => entry.group.is_some_and(|g| within[g as usize]),
            };
            let filtered = match self.filter {
                HostStatusFilter::All => true,
                HostStatusFilter::Connected => connected(entry, &self.statuses),
                HostStatusFilter::Disconnected => !connected(entry, &self.statuses),
                HostStatusFilter::Alerting => self.alerting.contains(&profile.id),
            };
            scoped && filtered && self.tokens.iter().all(|token| entry.matches(token))
        };
        let candidates = self.order.iter().copied().filter(|&i| keep(&data.entries[i as usize]));
        let mut visible: Vec<u32> = if self.scope == Scope::Recent {
            let mut recent: Vec<u32> = candidates.filter(|&i| data.entries[i as usize].profile.last_used_at.is_some()).collect();
            recent.sort_unstable_by(|&i, &j| {
                let (a, b) = (&data.entries[i as usize], &data.entries[j as usize]);
                b.profile.last_used_at.cmp(&a.profile.last_used_at).then(by_name(a, b))
            });
            recent.truncate(RECENT);
            recent
        } else {
            candidates.collect()
        };
        let carded = |i: &u32| self.batches.is_empty() && self.carded.contains(&data.entries[*i as usize].profile.id);
        let mut desktops: Vec<u32> = visible.extract_if(.., |i| carded(i)).collect();
        let mut sections: Vec<(Option<u32>, u32, u32)> = Vec::new();
        if self.grouped && self.scope != Scope::Recent {
            self.sort(&mut desktops, false);
            for (start, &i) in visible.iter().enumerate() {
                let group = data.entries[i as usize].group;
                match sections.last_mut() {
                    Some((last, _, count)) if *last == group => *count += 1,
                    _ => sections.push((group, count(start), 1)),
                }
            }
        }
        (self.visible, self.desktops, self.sections) = (visible, desktops, sections);
        self.revision += 1;
    }

    pub(super) fn can_disconnect(&self, id: Uuid, pinned: bool) -> bool {
        self.sessions.get(&id).is_some_and(|status| *status != HostStatus::Idle) || self.background.contains_key(&id) && !pinned
    }

    pub(super) fn row(&self, i: u32, now: i64, tz: &TimeZone, lang: &str) -> HostRow {
        let entry = &self.data.entries[i as usize];
        let profile = &entry.profile;
        let auth: Vec<String> = profile.auth.iter().map(|auth| auth_text(auth).render(lang)).collect();
        let status = status(entry, &self.statuses, lang);
        HostRow {
            id: profile.id.to_string(),
            name: profile.name.clone(),
            host: profile.host.clone(),
            port: profile.port,
            user: profile.user.clone(),
            group: entry.group.map_or_else(String::new, |g| self.data.groups[g as usize].path.clone()),
            tags: profile.tags.clone(),
            favorite: profile.favorite,
            last_used: profile.last_used_at.map_or_else(String::new, |ts| format::relative_time_in(ts, now, tz, lang)),
            auth: auth.join(" · "),
            jump: profile
                .jump
                .iter()
                .filter_map(|id| self.data.index.get(id))
                .map(|&i| self.data.entries[i as usize].profile.name.as_str())
                .collect::<Vec<_>>()
                .join(" → "),
            status_text: status.text(self.authenticating.contains(&profile.id), lang),
            expires: self.costs.get(&profile.id).cloned(),
            status,
        }
    }
}

impl Data {
    pub(super) fn build(connections: Vec<ConnectionProfile>, groups: Vec<Group>, keys: Vec<rokan_core::keys::KeyInfo>) -> Data {
        let keyed = group_paths(&groups);
        let group_index: HashMap<Uuid, u32> = keyed.iter().enumerate().map(|(i, (_, group))| (group.id, count(i))).collect();
        let mut groups: Vec<GroupEntry> = keyed
            .into_iter()
            .map(|(path, group)| GroupEntry {
                parent: group.parent.and_then(|id| group_index.get(&id).copied()),
                group: group.clone(),
                path,
                count: 0,
                members: 0,
            })
            .collect();

        let mut entries: Vec<Entry> = connections
            .into_iter()
            .map(|profile| {
                let group = profile.group.and_then(|id| group_index.get(&id).copied());
                let path = group.map_or("", |g| groups[g as usize].path.as_str());
                let mut rest = format!("{}\n{}\n{path}", profile.host, profile.user);
                for tag in &profile.tags {
                    rest.push('\n');
                    rest.push_str(tag);
                }
                Entry {
                    name: fold(&profile.name),
                    rest: fold(&rest),
                    group,
                    profile,
                    name_rank: 0,
                    host_rank: 0,
                    user_rank: 0,
                }
            })
            .collect();
        for entry in &entries {
            if let Some(g) = entry.group {
                groups[g as usize].members += 1;
            }
            let mut group = entry.group;
            while let Some(g) = group {
                groups[g as usize].count += 1;
                group = groups[g as usize].parent;
            }
        }
        let names = ranks(&entries.iter().map(|entry| entry.profile.name.to_lowercase()).collect::<Vec<_>>());
        let hosts = ranks(&entries.iter().map(|entry| entry.profile.host.to_lowercase()).collect::<Vec<_>>());
        let users = ranks(&entries.iter().map(|entry| entry.profile.user.to_lowercase()).collect::<Vec<_>>());
        for (i, entry) in entries.iter_mut().enumerate() {
            (entry.name_rank, entry.host_rank, entry.user_rank) = (names[i], hosts[i], users[i]);
        }

        let mut counted: HashMap<&str, u32> = HashMap::new();
        for entry in &entries {
            for tag in entry.profile.tags.iter().collect::<HashSet<_>>() {
                *counted.entry(tag).or_default() += 1;
            }
        }
        let mut tags: Vec<(String, u32)> = counted.into_iter().map(|(tag, n)| (tag.to_owned(), n)).collect();
        tags.sort_by(|(a, _), (b, _)| natural(&a.to_lowercase(), &b.to_lowercase()).then_with(|| a.cmp(b)));
        let index = entries.iter().enumerate().map(|(i, entry)| (entry.profile.id, count(i))).collect();
        let mut named: Vec<u32> = (0..count(entries.len())).collect();
        named.sort_unstable_by(|&i, &j| by_name(&entries[i as usize], &entries[j as usize]));
        Data {
            entries,
            index,
            by_name: named,
            groups,
            tags,
            keys: keys.into_iter().map(|key| (key.id, key.name)).collect(),
        }
    }

    pub(super) fn get(&self, id: &str) -> Option<&Entry> {
        self.position(id).map(|i| &self.entries[i as usize])
    }

    pub(super) fn position(&self, id: &str) -> Option<u32> {
        self.index.get(&Uuid::parse_str(id).ok()?).copied()
    }

    pub(crate) fn profile(&self, id: Uuid) -> Option<&ConnectionProfile> {
        self.index.get(&id).map(|&i| &self.entries[i as usize].profile)
    }

    pub(super) fn login_key(&self, id: Uuid) -> Option<&str> {
        let [AuthRef::Key(key)] = self.profile(id)?.auth.as_slice() else {
            return None;
        };
        self.keys.get(key).map(String::as_str)
    }

    pub(super) fn name(&self, id: Uuid) -> Option<&str> {
        self.index.get(&id).map(|&i| self.entries[i as usize].profile.name.as_str())
    }

    fn subtree(&self, id: &str) -> Vec<bool> {
        let root = Uuid::parse_str(id).ok();
        self.groups
            .iter()
            .map(|entry| {
                let mut current = Some(entry);
                while let Some(group) = current {
                    if Some(group.group.id) == root {
                        return true;
                    }
                    current = group.parent.map(|p| &self.groups[p as usize]);
                }
                false
            })
            .collect()
    }
}

impl Entry {
    pub(super) fn matches(&self, token: &str) -> bool {
        !token.is_empty() && (self.name.contains(token) || self.rest.contains(token))
    }

    pub(super) fn score(&self, token: &str) -> Option<u32> {
        if token.is_empty() {
            None
        } else if self.name.starts_with(token) {
            Some(3)
        } else if self.name.contains(token) {
            Some(2)
        } else if self.rest.contains(token) {
            Some(1)
        } else {
            None
        }
    }
}

pub(crate) fn group_paths(groups: &[Group]) -> Vec<(String, &Group)> {
    let by_id: HashMap<Uuid, &Group> = groups.iter().map(|group| (group.id, group)).collect();
    let mut keyed: Vec<(Vec<String>, String, &Group)> = groups
        .iter()
        .map(|group| {
            let mut names = vec![group.name.as_str()];
            let mut parent = group.parent.and_then(|id| by_id.get(&id));
            while let Some(up) = parent {
                names.push(&up.name);
                parent = up.parent.and_then(|id| by_id.get(&id));
            }
            names.reverse();
            (names.iter().map(|name| name.to_lowercase()).collect(), names.join(" / "), group)
        })
        .collect();
    keyed.sort_by(|a, b| path_order(&a.0, &b.0).then_with(|| a.1.cmp(&b.1)).then(a.2.id.cmp(&b.2.id)));
    keyed.into_iter().map(|(_, path, group)| (path, group)).collect()
}

pub(super) fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

pub(crate) fn tokens(query: &str) -> Vec<String> {
    query.split_whitespace().map(fold).collect()
}

fn group_rank(entry: &Entry) -> u32 {
    entry.group.unwrap_or(u32::MAX)
}

pub(super) fn by_name(a: &Entry, b: &Entry) -> Ordering {
    a.name_rank
        .cmp(&b.name_rank)
        .then(a.host_rank.cmp(&b.host_rank))
        .then(a.profile.id.cmp(&b.profile.id))
}

pub(super) fn connected(entry: &Entry, statuses: &HashMap<Uuid, HostStatus>) -> bool {
    matches!(statuses.get(&entry.profile.id), Some(HostStatus::Connected { .. }))
}

pub(super) fn status(entry: &Entry, statuses: &HashMap<Uuid, HostStatus>, lang: &str) -> HostStatus {
    match statuses.get(&entry.profile.id) {
        Some(HostStatus::LoginFailed { reason }) => HostStatus::LoginFailed {
            reason: crate::i18n::tf_in(lang, reason, &[]),
        },
        Some(HostStatus::Background {
            reason: Some(reason),
            terminal,
        }) => HostStatus::Background {
            reason: Some(crate::i18n::tf_in(lang, reason, &[])),
            terminal: *terminal,
        },
        status => status.cloned().unwrap_or(HostStatus::Idle),
    }
}

fn auth_text(auth: &AuthRef) -> Text {
    match auth {
        AuthRef::Password => Text::new("hosts-auth-password"),
        AuthRef::Key(_) => Text::new("hosts-auth-key"),
        AuthRef::Agent | AuthRef::AgentPath(_) => Text::new("hosts-auth-agent"),
        AuthRef::KeyboardInteractive => Text::new("hosts-auth-keyboard-interactive"),
    }
}

pub(crate) fn address_of(user: &str, host: &str, port: u16) -> String {
    let host = if host.contains(':') { format!("[{host}]") } else { host.to_owned() };
    let address = if user.is_empty() { host } else { format!("{user}@{host}") };
    if port == DEFAULT_PORT { address } else { format!("{address}:{port}") }
}

pub(crate) fn address(profile: &ConnectionProfile) -> String {
    address_of(&profile.user, &profile.host, profile.port)
}

pub(super) fn default_sort() -> (SortState, SortKey) {
    let sort = SortState {
        column: "name".into(),
        ascending: true,
    };
    (sort, SortKey::Name)
}

pub(super) fn parse(id: &str) -> BResult<Uuid> {
    Uuid::parse_str(id).map_err(|_| BackendError::Connection(ConnectionError::NotFound))
}

pub(super) fn parse_all(ids: &[String]) -> BResult<Vec<Uuid>> {
    ids.iter().map(|id| parse(id)).collect()
}

pub(super) fn parse_optional(id: Option<&str>) -> BResult<Option<Uuid>> {
    id.map(parse).transpose()
}

fn ranks<S: AsRef<str>>(keys: &[S]) -> Vec<u32> {
    let mut order: Vec<usize> = (0..keys.len()).collect();
    order.sort_by(|&a, &b| natural(keys[a].as_ref(), keys[b].as_ref()));
    let mut ranks = vec![0; keys.len()];
    let mut rank = 0;
    for (n, &i) in order.iter().enumerate() {
        if n > 0 && natural(keys[order[n - 1]].as_ref(), keys[i].as_ref()) != Ordering::Equal {
            rank += 1;
        }
        ranks[i] = rank;
    }
    ranks
}

fn path_order(a: &[String], b: &[String]) -> Ordering {
    a.iter()
        .zip(b)
        .map(|(x, y)| natural(x, y))
        .find(|order| order.is_ne())
        .unwrap_or_else(|| a.len().cmp(&b.len()))
}

pub(crate) fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a.first(), b.first()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x, rest_a) = digits(a);
                let (y, rest_b) = digits(b);
                let order = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
                if order.is_ne() {
                    return order;
                }
                (a, b) = (rest_a, rest_b);
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(y);
                }
                (a, b) = (&a[1..], &b[1..]);
            }
        }
    }
}

fn digits(s: &[u8]) -> (&[u8], &[u8]) {
    let end = s.iter().position(|c| !c.is_ascii_digit()).unwrap_or(s.len());
    let start = s[..end].iter().position(|&c| c != b'0').unwrap_or(end);
    (&s[start..end], &s[end..])
}
