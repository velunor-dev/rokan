//! Fence terminal callbacks, parser resets and feeds across opens and close.
//!
//! Take feeding before the terminal lock. Advance the generation and reset the parser
//! under feeding before each open so an unfinished escape cannot consume new output.
//! Retire failed candidates and end outstanding replays. Replies queued before the
//! generation changes are discarded by the switch drain in terminal.rs. Check the
//! generation and closed flag after acquiring feeding to reject late deliveries.
//!
//! Run callbacks outside the gate mutex. External close waits for active passes.
//! Reentrant close must only mark the gate closed: another pass may be waiting on
//! feeding held by this callback. In that case replay cleanup waits for the next open.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};

use rokan_term::session::{Replay, Terminal};

use super::Shared;

#[derive(Default)]
pub(super) struct Gate {
    state: Mutex<GateState>,
    left: Condvar,
}

#[derive(Default)]
struct GateState {
    closed: bool,
    inside: Vec<ThreadId>,
}

struct Pass<'a>(&'a Gate, ThreadId);

impl Gate {
    fn lock(&self) -> MutexGuard<'_, GateState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn pass(&self, run: impl FnOnce()) {
        let me = thread::current().id();
        {
            let mut state = self.lock();
            if state.closed {
                return;
            }
            state.inside.push(me);
        }
        let _pass = Pass(self, me);
        run();
    }

    pub(super) fn close(&self) -> bool {
        let me = thread::current().id();
        let mut state = self.lock();
        state.closed = true;
        if state.inside.contains(&me) {
            return false;
        }
        while !state.inside.is_empty() {
            state = self.left.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        true
    }
}

impl Drop for Pass<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        if let Some(index) = state.inside.iter().position(|thread| *thread == self.1) {
            state.inside.swap_remove(index);
        }
        self.0.left.notify_all();
    }
}

impl Shared {
    pub(super) fn generation(&self) -> u64 {
        let mut current = self.feeding.lock().unwrap_or_else(PoisonError::into_inner);
        *current += 1;
        self.gate.pass(|| {
            self.terminal.replay(Replay::End);
            self.terminal.reset_parser();
        });
        *current
    }

    pub(super) fn received(&self, generation: u64, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.apply(generation, |terminal| terminal.feed(bytes));
        }
    }

    pub(super) fn apply(&self, generation: u64, step: impl Fn(&Terminal)) {
        let feed = || {
            let current = self.feeding.lock().unwrap_or_else(PoisonError::into_inner);
            if *current == generation && !self.gate.lock().closed {
                step(&self.terminal);
            }
        };
        self.gate.pass(|| {
            #[cfg(test)]
            {
                let hook = self.manager.feed_hook.lock().unwrap().clone();
                if let Some(hook) = hook {
                    return hook(generation, &feed);
                }
            }
            feed();
        });
    }

    pub(super) fn retire(&self) {
        let mut current = self.feeding.lock().unwrap_or_else(PoisonError::into_inner);
        *current += 1;
        self.gate.pass(|| self.terminal.replay(Replay::End));
    }
}
