//! Shared command lines and keystrokes. Validate the entire selection by session ID and
//! generation and epoch before replacing it. A reconnect never opts a session back in. Hold the
//! session lock and `while_unlocked` through line enqueueing. Callers own synchronized
//! terminal handles just like `terminal_handle`. Sharing includes passwords because a
//! remote password prompt is indistinguishable from ordinary input. A command counts the terminals
//! that took it and those it was meant for.

use super::session::Status;
use super::{Sessions, State};
use rokan_term::session::Terminal;
use std::sync::Arc;

impl Sessions {
    pub fn input_unlocked(&self) -> bool {
        self.inner.core.unlocked().is_some()
    }

    pub fn sync_terminals(&self, session: String) -> Vec<Arc<Terminal>> {
        let state = self.inner.lock();
        if self.input_unlocked() { state.sync_targets(&session) } else { Vec::new() }
    }

    pub(crate) fn send_command(&self, session: &str, send: impl Fn(&Terminal) -> bool) -> (usize, usize) {
        let state = self.inner.lock();
        let sent = self.inner.core.while_unlocked(|| {
            let terminals: Vec<&Arc<Terminal>> = if state.sync_input {
                state.sessions.iter().filter(|s| s.receiving).map(|s| &s.terminal).collect()
            } else {
                let focused = state.find(session).filter(|s| matches!(s.status, Status::Connected));
                focused.map(|s| &s.terminal).into_iter().collect()
            };
            #[cfg(test)]
            self.inner.paused();
            (terminals.iter().filter(|terminal| send(terminal)).count(), terminals.len())
        });
        sent.unwrap_or_default()
    }

    pub(crate) fn stop_sharing(&self) -> bool {
        let mut state = self.inner.lock();
        let changed = state.sync_input;
        state.sync_input = false;
        for session in &mut state.sessions {
            session.receiving = false;
        }
        changed
    }
}

impl State {
    pub(super) fn sync_targets(&self, session: &str) -> Vec<Arc<Terminal>> {
        match self.find(session) {
            Some(source) if self.sync_input && source.receiving => self
                .sessions
                .iter()
                .filter(|s| s.receiving && s.id != source.id)
                .map(|s| s.terminal.clone())
                .collect(),
            _ => Vec::new(),
        }
    }
}
