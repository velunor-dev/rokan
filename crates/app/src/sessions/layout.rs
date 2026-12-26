//! Tab and pane changes preserve the moved session and its generation. Closing aborts
//! an SSH opener's wait without cancelling other users of a shared dial. Let local PTY
//! creation finish so the opener can close a late child. Register link cleanup under the
//! model lock and run blocking closes outside it.

use super::session::Status;
use super::{Effects, Inner, State, not_found};
use crate::app::{AppError, ModelId};
use uuid::Uuid;

impl Inner {
    pub(super) fn rearrange(&self, session: &str, change: impl FnOnce(&mut State, usize, Uuid) -> Uuid) -> Result<(), AppError> {
        let mut fx = self.effects();
        {
            let mut state = self.lock();
            let id = state.find(session).ok_or_else(not_found)?.id;
            let t = state.tab_of(id).ok_or_else(not_found)?;
            let tab = change(&mut state, t, id);
            if let Some(tab) = state.tabs.iter_mut().find(|t| t.id == tab) {
                tab.focused = id;
            }
            state.activate(tab);
            state.recount(&mut fx);
        }
        fx.notify = true;
        self.apply(fx);
        Ok(())
    }

    pub(super) fn cycle(&self, step: isize) {
        let moved = {
            let mut state = self.lock();
            let count = state.tabs.len() as isize;
            let current = state.active.and_then(|id| state.tabs.iter().position(|t| t.id == id));
            match current {
                Some(i) if count > 1 => {
                    let next = (i as isize + step).rem_euclid(count) as usize;
                    let id = state.tabs[next].id;
                    state.activate(id);
                    true
                }
                _ => false,
            }
        };
        if moved {
            self.core.notify(ModelId::Sessions);
        }
    }
}

impl State {
    pub(super) fn tab_of(&self, session: Uuid) -> Option<usize> {
        let session = session.to_string();
        self.tabs.iter().position(|t| t.layout.contains(&session))
    }

    pub(super) fn seen(&self) -> Option<Uuid> {
        if self.watched { self.focused() } else { None }
    }

    pub(super) fn focused(&self) -> Option<Uuid> {
        let active = self.active?;
        self.tabs.iter().find(|t| t.id == active).map(|t| t.focused)
    }

    pub(super) fn activate(&mut self, tab: Uuid) {
        self.active = Some(tab);
        self.acknowledge();
    }

    pub(super) fn acknowledge(&mut self) -> bool {
        let seen = self.seen();
        self.sessions.iter_mut().find(|s| Some(s.id) == seen).is_some_and(|s| s.notice.take().is_some())
    }

    pub(super) fn close(&mut self, id: Uuid, fx: &mut Effects) {
        let Some(i) = self.sessions.iter().position(|s| s.id == id) else { return };
        let mut s = self.sessions.remove(i);
        s.transition(
            Status::Exited {
                code: None,
                agent_removed: false,
            },
            fx,
        );
        s.shut(fx);
        if let Some(t) = self.tab_of(id) {
            match self.tabs[t].layout.without(&id.to_string()) {
                Some(layout) => {
                    let tab = &mut self.tabs[t];
                    if tab.focused == id {
                        tab.focused = Uuid::parse_str(layout.first_leaf()).unwrap_or(id);
                    }
                    tab.layout = layout;
                }
                None => {
                    let tab = self.tabs.remove(t);
                    if self.active == Some(tab.id) {
                        self.active = self.tabs.get(t).or(self.tabs.last()).map(|t| t.id);
                    }
                }
            }
        }
        if self.sessions.is_empty() {
            self.sync_input = false;
        }
        self.acknowledge();
        fx.notify = true;
        self.recount(fx);
    }
}
