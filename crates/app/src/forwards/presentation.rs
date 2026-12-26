//! The page and terminal panel share folds but validate selection against different listings.
//! Only the originating edit may publish save completion. A replacement can have identical input.
//! The sheet captures the session and input synchronously. Draft edits leave the list version unchanged.
//! A failed start returns its error only while the list on screen has no row that shows the same text; a
//! collapsed group shows none of its rows, so collapsing it drops the selection inside it from both lists. Start all covers every rule whatever the page's filter is. Once all
//! of them have ended it returns one message for the rules that are still failed and not on screen, so a rule
//! started again, stopped or deleted in the meantime is left out.
//! A change of the kind that crosses the remote side resets the bind, because an empty remote bind asks for all addresses.
//! Switch tokens distinguish even repeated requests for the same value on the same row.

use super::*;
use crate::hosts::HostStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ForwardListing {
    Page,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ForwardOrigin {
    Page,
    Editor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardEdit {
    pub session: u64,
    pub id: Option<String>,
    pub input: ForwardInput,
    pub origin: ForwardOrigin,
    pub locked_host: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardPresentation {
    pub list_version: u64,
    pub editing: Option<ForwardEdit>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Forwards {
    pub fn presentation(&self) -> ForwardPresentation {
        let mut state = self.inner.lock();
        ForwardPresentation {
            list_version: state.list_version(i18n::current_tag()),
            editing: state.editing.clone(),
        }
    }

    pub fn select(&self, list: ForwardListing, id: Option<String>) {
        self.inner.change(|state| {
            let id = id.filter(|id| state.listed(list, id));
            let selection = match list {
                ForwardListing::Page => &mut state.selection,
                ForwardListing::All => &mut state.panel_selection,
            };
            std::mem::replace(selection, id) != *selection
        });
    }

    pub fn toggle_section(&self, group: Option<String>) {
        self.inner.change(|state| {
            if let Some(index) = state.collapsed.iter().position(|g| *g == group) {
                state.collapsed.remove(index);
            } else {
                let inside = |id: &Option<String>| {
                    let forward = id.as_ref().and_then(|id| state.find(id));
                    forward.is_some_and(|forward| state.group_of(forward) == group)
                };
                let (page, panel) = (inside(&state.selection), inside(&state.panel_selection));
                state.selection.take_if(|_| page);
                state.panel_selection.take_if(|_| panel);
                state.collapsed.push(group);
            }
            true
        });
    }

    pub fn reveal(&self, id: String) {
        self.inner.change(|state| state.reveal(&id));
    }

    pub fn begin_new(&self, origin: ForwardOrigin, connection: Option<String>) {
        let input = new_input(connection);
        self.inner.edit(|state| state.begin_edit(None, input, origin));
    }

    pub fn port_check(&self, input: ForwardInput, id: Option<String>, occupied: bool) -> ForwardPortCheck {
        let bind = input.bind.trim().to_owned();
        let port = input
            .port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|&port| port != 0 && input.kind != ForwardKindView::Remote);
        let state = self.inner.lock();
        let listener = port.and_then(|port| {
            state.forwards.iter().find(|f| {
                let d = &f.draft;
                d.kind != ForwardKind::Remote && d.port == port && d.bind.trim() == bind && in_scope(ForwardScope::Running, state.state_of(f.id))
            })
        });
        let probe = port.filter(|_| listener.is_none());
        let own = id.and_then(|id| Uuid::parse_str(&id).ok());
        let ours = listener.filter(|f| Some(f.id) != own);
        let conflict = ours
            .map(|f| i18n::tf("ui-forward-occupied", &[("name", Arg::Str(title(&f.draft)))]))
            .or_else(|| probe.filter(|_| occupied).map(|_| i18n::t("error-forward-port-in-use")));
        ForwardPortCheck {
            note: port
                .filter(|_| conflict.is_some())
                .map(|port| i18n::tf("ui-forward-occupied-port", &[("port", Arg::Str(port.to_string()))])),
            bind,
            probe,
            conflict,
        }
    }

    pub fn begin_from_container(&self, connection: String, name: String, host_ip: String, port: String) {
        let input = ForwardInput {
            name,
            port: port.clone(),
            target_host: match host_ip.as_str() {
                "" | "0.0.0.0" | "::" => "127.0.0.1".into(),
                _ => host_ip,
            },
            target_port: port,
            ..new_input(Some(connection))
        };
        self.inner.edit(|state| state.begin_edit(None, input, ForwardOrigin::Page));
    }

    pub fn action_enabled(&self, list: ForwardListing, id: String, action: ForwardAction) -> bool {
        let listed = self.inner.lock().listed(list, &id);
        listed && self.menu(id).iter().any(|i| i.action == action && i.enabled)
    }

    pub async fn start_listed(&self, list: ForwardListing, id: String) -> Result<(), AppError> {
        if !self.action_enabled(list, id.clone(), ForwardAction::Start) {
            return Ok(());
        }
        let started = self.start(id.clone()).await;
        self.inner.unshown(list, &id, started)
    }

    pub async fn start_all(&self) -> Result<(), AppError> {
        self.inner.core.admit()?;
        let ids: Vec<_> = {
            let state = self.inner.lock();
            let rules = state.forwards.iter().map(|forward| forward.id);
            rules.filter(|&id| startable(state.state_of(id))).collect()
        };
        let starts: Vec<_> = ids
            .into_iter()
            .map(|id| {
                let inner = self.inner.clone();
                let turn = inner.turn(id, Job::Start);
                (id.to_string(), self.inner.core.spawn(async move { inner.start(turn).await }))
            })
            .collect();
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                let mut failed = Vec::new();
                for (id, start) in starts {
                    if matches!(start.await, Ok(Err(_))) {
                        failed.push(id);
                    }
                }
                inner.unshown_failures(&failed)
            })
            .await
    }

    pub fn begin_edit(&self, id: String, origin: ForwardOrigin) {
        self.inner.edit(|state| {
            let Some(input) = state.input(&id) else { return false };
            state.begin_edit(Some(id), input, origin)
        });
    }

    pub fn update_edit(&self, mut input: ForwardInput) {
        self.inner.edit(|state| {
            let Some(edit) = &mut state.editing else { return false };
            if edit.locked_host {
                input.connection.clone_from(&edit.input.connection);
            }
            let remote = input.kind == ForwardKindView::Remote;
            if remote != (edit.input.kind == ForwardKindView::Remote) {
                input.bind = if remote { "localhost" } else { "127.0.0.1" }.into();
            }
            std::mem::replace(&mut edit.input, input) != edit.input
        });
    }

    pub fn cancel_edit(&self) {
        self.inner.edit(|state| state.editing.take().is_some());
    }

    pub async fn save_edit(&self, edit: ForwardEdit) -> Result<String, AppError> {
        if self.inner.lock().editing.as_ref() != Some(&edit) {
            return Err(app_error(&Text::new("forward-not-found")));
        }
        self.save_input(edit.id, edit.input, Some(edit.session)).await
    }

    pub fn begin_switch(&self, id: String, on: bool) -> u64 {
        let mut state = self.inner.lock();
        state.next_switch += 1;
        let token = state.next_switch;
        let previous = state.switches.insert(id, (token, on));
        if previous.map(|(_, on)| on) != Some(on) {
            state.list_version += 1;
            drop(state);
            self.inner.core.notify_only(ModelId::Forwards);
        }
        token
    }

    pub fn finish_switch(&self, id: String, token: u64) {
        self.inner.change(|state| {
            if state.switches.get(&id).is_none_or(|&(current, _)| current != token) {
                return false;
            }
            state.switches.remove(&id);
            true
        });
    }
}

impl Forwards {
    pub(crate) fn update_sessions(&self, seq: u64, counts: &HashMap<Uuid, HostStatus>) -> bool {
        let mut state = self.inner.lock();
        if seq <= state.sessions_seq {
            return false;
        }
        state.sessions_seq = seq;
        let mut hosts: Vec<_> = counts
            .iter()
            .filter(|(_, status)| matches!(status, HostStatus::Connected { .. }))
            .map(|(id, _)| id.to_string())
            .collect();
        hosts.sort_unstable();
        let changed = std::mem::replace(&mut state.connected_hosts, hosts) != state.connected_hosts;
        state.list_version += u64::from(changed);
        changed
    }
}

impl Inner {
    fn unshown(&self, list: ForwardListing, id: &str, started: Result<(), AppError>) -> Result<(), AppError> {
        let Err(error) = started else { return Ok(()) };
        let state = self.lock();
        let row = state.find(id).filter(|_| state.on_screen(list, id));
        let detail = row.and_then(|f| state.row(f, &i18n::current()).1.detail);
        if detail == Some(error.to_string()) { Ok(()) } else { Err(error) }
    }

    fn unshown_failures(&self, failed: &[String]) -> Result<(), AppError> {
        let state = self.lock();
        let hidden = failed.iter().filter(|id| !state.on_screen(ForwardListing::Page, id));
        let hidden: Vec<_> = hidden
            .filter_map(|id| state.find(id))
            .filter_map(|f| match &state.runs.get(&f.id)?.phase {
                Phase::Failed(reason) => Some((title(&f.draft), reason)),
                _ => None,
            })
            .collect();
        let text = match &hidden[..] {
            [] => return Ok(()),
            [(name, reason)] => Text::new("forward-start-failed")
                .arg("name", Arg::Str(name.clone()))
                .arg("reason", Arg::Str(reason.render(&i18n::current()))),
            _ => {
                let names: Vec<_> = hidden.iter().map(|(name, _)| name.as_str()).collect();
                Text::new("forwards-start-failed").arg("names", Arg::Str(i18n::list(&names, &i18n::current())))
            }
        };
        Err(app_error(&text))
    }

    pub(super) fn change(&self, update: impl FnOnce(&mut State) -> bool) {
        self.edit(|state| {
            let changed = update(state);
            state.list_version += u64::from(changed);
            changed
        });
    }

    fn edit(&self, update: impl FnOnce(&mut State) -> bool) {
        let changed = update(&mut self.lock());
        if changed {
            self.core.notify_only(ModelId::Forwards);
        }
    }
}

impl State {
    pub(super) fn list_version(&mut self, lang: &'static str) -> u64 {
        if self.language != lang {
            self.language = lang;
            self.list_version += 1;
        }
        self.list_version
    }

    fn begin_edit(&mut self, id: Option<String>, input: ForwardInput, origin: ForwardOrigin) -> bool {
        self.edit_session += 1;
        self.editing = Some(ForwardEdit {
            session: self.edit_session,
            id,
            input,
            origin,
            locked_host: origin == ForwardOrigin::Editor,
        });
        true
    }

    pub(super) fn saved_edit(&mut self, session: u64, id: &str) -> bool {
        if self.edit_session != session {
            return false;
        }
        let Some(edit) = self.editing.take() else { return false };
        if edit.origin == ForwardOrigin::Page {
            self.reveal(id);
            self.selection = Some(id.to_owned());
        }
        true
    }

    fn reveal(&mut self, id: &str) -> bool {
        let Some(forward) = self.find(id) else { return false };
        let now = self.state_of(forward.id);
        let kind = ForwardKindView::from(forward.draft.kind);
        let connection = forward.draft.connection;
        let group = self.group_of(forward);
        let old = self.filter.clone();
        let filter = &mut self.filter;
        if !in_scope(filter.scope, now) {
            filter.scope = ForwardScope::All;
        }
        filter.query.clear();
        filter.kind.take_if(|shown| *shown != kind);
        filter.connection.take_if(|shown| *shown != connection.to_string());
        let count = self.collapsed.len();
        self.collapsed.retain(|g| *g != group);
        self.collapsed.len() != count || *filter != old
    }
}

fn new_input(connection: Option<String>) -> ForwardInput {
    ForwardInput {
        connection: connection.unwrap_or_default(),
        name: String::new(),
        kind: ForwardKindView::Local,
        bind: "127.0.0.1".into(),
        port: String::new(),
        target_host: String::new(),
        target_port: String::new(),
        auto_start: false,
    }
}

pub(super) fn title(draft: &ForwardDraft) -> String {
    if draft.name.is_empty() {
        listen(&draft.bind, draft.port)
    } else {
        draft.name.clone()
    }
}

pub(super) fn startable(state: ForwardState) -> bool {
    matches!(state, ForwardState::Stopped | ForwardState::Failed)
}

impl State {
    fn listed(&self, list: ForwardListing, id: &str) -> bool {
        let Some(forward) = self.find(id) else { return false };
        if list == ForwardListing::All {
            return true;
        }
        let filter = &self.filter;
        if !in_scope(filter.scope, self.state_of(forward.id)) {
            return false;
        }
        filter.matches(&self.row(forward, &i18n::current()).1, &crate::text::TextQuery::new(filter.query.trim()))
    }

    fn on_screen(&self, list: ForwardListing, id: &str) -> bool {
        self.listed(list, id) && self.find(id).is_some_and(|f| !self.collapsed.contains(&self.group_of(f)))
    }

    fn group_of(&self, forward: &Forward) -> Option<String> {
        let group = self.hosts.get(&forward.draft.connection)?.group?;
        Some(self.groups[group].0.to_string())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardPortCheck {
    pub bind: String,
    pub probe: Option<u16>,
    pub conflict: Option<String>,
    pub note: Option<String>,
}
