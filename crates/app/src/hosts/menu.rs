//! Host actions and global search ordering. When refreshing remote paths, replace both file
//! and folder results between the host matches and the remaining sources.

use super::data::{connected, status, tokens};
use super::{Inner, SearchKind, SearchResult};
use crate::icons::Icon;
use crate::{format, i18n};
use jiff::Timestamp;
use rokan_core::connections::ConnectionProfile;
use rokan_core::zone;
use std::cmp::Reverse;
use std::collections::HashMap;

const SEARCH: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MenuItem {
    pub action: HostAction,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HostAction {
    Connect,
    Edit,
    RouteTest,
    ForwardToHost,
    MonitorLatency,
    DuplicateConnection,
    Favorite,
    Unfavorite,
    CopyAddress,
    MoveToGroup,
    Delete,
    PinToMenuBar,
    UnpinFromMenuBar,
    OpenTerminal,
    OpenFiles,
    ClosePreview,
    OpenPreview,
    Disconnect,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn host_action_destructive(action: HostAction) -> bool {
    action == HostAction::Delete
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn host_action_icon(action: HostAction) -> Icon {
    match action {
        HostAction::Connect | HostAction::OpenTerminal => Icon::TerminalWindow,
        HostAction::Edit => Icon::PencilSimple,
        HostAction::RouteTest => Icon::Path,
        HostAction::ForwardToHost => Icon::ArrowsLeftRight,
        HostAction::MonitorLatency => Icon::ChartLine,
        HostAction::DuplicateConnection => Icon::PlusSquare,
        HostAction::Favorite => Icon::Star,
        HostAction::Unfavorite => Icon::StarFill,
        HostAction::CopyAddress => Icon::Copy,
        HostAction::MoveToGroup => Icon::Folder,
        HostAction::Delete => Icon::Trash,
        HostAction::PinToMenuBar => Icon::PushPin,
        HostAction::UnpinFromMenuBar => Icon::PushPinSlash,
        HostAction::OpenFiles => Icon::Folder,
        HostAction::ClosePreview => Icon::EyeSlash,
        HostAction::OpenPreview => Icon::Eye,
        HostAction::Disconnect => Icon::Power,
    }
}

impl Inner {
    pub(super) fn menu(&self, ids: &[String]) -> Vec<MenuItem> {
        let state = self.lock();
        let picked: Vec<&ConnectionProfile> = ids.iter().filter_map(|id| state.data.get(id)).map(|entry| &entry.profile).collect();
        let item = |action, enabled| MenuItem { action, enabled };
        match picked.as_slice() {
            [] => Vec::new(),
            [one] => {
                let hosts = self.core.settings.pinned().hosts;
                let mut items = vec![
                    item(HostAction::Connect, true),
                    item(HostAction::Edit, true),
                    item(HostAction::RouteTest, true),
                    item(HostAction::ForwardToHost, true),
                    item(HostAction::DuplicateConnection, true),
                    item(if one.favorite { HostAction::Unfavorite } else { HostAction::Favorite }, true),
                    item(HostAction::CopyAddress, true),
                    item(HostAction::MoveToGroup, true),
                    item(HostAction::Disconnect, state.can_disconnect(one.id, hosts.contains(&one.id))),
                    item(HostAction::Delete, true),
                ];
                if ids.len() == 1 {
                    let pin = if hosts.contains(&one.id) {
                        item(HostAction::UnpinFromMenuBar, true)
                    } else {
                        let complete = crate::pins::check_route(one, |id| state.data.profile(id)).is_ok();
                        item(HostAction::PinToMenuBar, hosts.len() < crate::pins::LIMIT && complete)
                    };
                    items.insert(6, pin);
                }
                items
            }
            many => vec![
                item(HostAction::Favorite, many.iter().any(|profile| !profile.favorite)),
                item(HostAction::Unfavorite, many.iter().any(|profile| profile.favorite)),
                item(
                    HostAction::MonitorLatency,
                    ids.iter().filter_map(|id| state.data.get(id)).any(|entry| connected(entry, &state.statuses)),
                ),
                item(HostAction::MoveToGroup, true),
                item(HostAction::Delete, true),
            ],
        }
    }

    pub(super) fn search(
        &self,
        query: &str,
        current: Option<String>,
        latency: HashMap<String, u32>,
        mut warnings: HashMap<String, String>,
    ) -> Vec<SearchResult> {
        let tokens = tokens(query);
        let (now, tz, lang) = (Timestamp::now().as_second(), zone::system(), i18n::current());
        let state = self.lock();
        let mut hits = Vec::new();
        for entry in &state.data.entries {
            let Some(score) = tokens.iter().map(|token| entry.score(token)).sum::<Option<u32>>() else {
                continue;
            };
            let connected = connected(entry, &state.statuses);
            let id = entry.profile.id.to_string();
            let current = current.as_ref() == Some(&id);
            if tokens.is_empty() && !current && !connected {
                continue;
            }
            let latency = if connected { latency.get(&id).copied() } else { None };
            let rank = (
                !current,
                Reverse(score),
                !connected,
                latency.unwrap_or(u32::MAX),
                entry.name_rank,
                entry.profile.id,
            );
            hits.push((rank, entry, id, current, connected, latency));
        }
        hits.sort_unstable_by_key(|hit| hit.0);
        hits.into_iter()
            .take(SEARCH)
            .map(|(_, entry, id, current, connected, latency)| SearchResult {
                kind: SearchKind::Host,
                detail: {
                    let text = if connected {
                        warnings.remove(&id).unwrap_or_else(|| i18n::t("ui-host-status-connected"))
                    } else {
                        status(entry, &state.statuses, &lang).text(state.authenticating.contains(&entry.profile.id), &lang)
                    };
                    match entry.group {
                        Some(g) => format!("{} · {text}", state.data.groups[g as usize].path),
                        None => text,
                    }
                },
                id,
                name: entry.profile.name.clone(),
                current,
                connected,
                latency,
                last_used: entry
                    .profile
                    .last_used_at
                    .map_or_else(String::new, |ts| format::relative_time_in(ts, now, &tz, &lang)),
                size: String::new(),
            })
            .collect()
    }
}

pub fn merge_search_results(
    mut hosts: Vec<SearchResult>,
    files: Vec<SearchResult>,
    commands: Vec<SearchResult>,
    containers: Vec<SearchResult>,
) -> Vec<SearchResult> {
    hosts.extend(files);
    hosts.extend(commands);
    hosts.extend(containers);
    hosts
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn replace_search_files(results: Vec<SearchResult>, files: Vec<SearchResult>) -> Vec<SearchResult> {
    let (hosts, tail) = results
        .into_iter()
        .filter(|r| !matches!(r.kind, SearchKind::File | SearchKind::Folder))
        .partition(|r| r.kind == SearchKind::Host);
    merge_search_results(hosts, files, tail, vec![])
}
