//! Serialize terminal callbacks, SSH events and open results by session and generation.
//! Hold the batches lock before a batch's lock. A nonmerged post closes the current batch.
//! Only its own marker can remove it. Reject empty notices before merging so they cannot
//! displace valid ones. Bound remote-driven growth by folding repeated replays. Preserve
//! effects outside replay and command boundaries within each segment. This relies on the
//! terminal never ending a replay that did not start.
//!
//! Number OSC 52 writes across sessions under the batches lock. Queue order follows the
//! first event, so reject batches older than the last delivered clipboard number. Writes
//! in one batch share its final number. The view must recheck `accept_clipboard` at delivery.
//! Only a successful open leaving the sole connected SSH session triggers forward auto-start.

use super::session::{Status, Target, notice_text};
use super::{Inner, Sessions, State};
use crate::app::{Core, Tracked, Tracker};
use crate::backend::BResult;
use crate::files::Files;
use crate::forwards::Forwards;
use crate::hosts::Hosts;
use crate::monitor::Monitor;
use crate::rechecks::Rechecks;
use rokan_core::ssh::{Kept, SessionEvent};
use rokan_term::session::{OutboundRx, TermEvent};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

#[derive(Clone)]
pub(super) struct Poster {
    queue: mpsc::UnboundedSender<Post>,
    batches: Arc<Mutex<HashMap<(Uuid, u64), Batch>>>,
    clipboards: Arc<AtomicU64>,
    tracker: Tracker,
}

type Batch = Arc<Mutex<(Vec<TermEvent>, u64)>>;

struct Post {
    session: Uuid,
    generation: u64,
    msg: Msg,
    _tracked: Tracked,
}

pub(super) enum Msg {
    Term(TermEvent),
    Merged(Batch),
    Ssh(SessionEvent),
    Opened(BResult<()>),
    Listed(Vec<Kept>, OutboundRx),
}

impl Sessions {
    pub(crate) fn new(
        core: Arc<Core>,
        hosts: Arc<Hosts>,
        forwards: Arc<Forwards>,
        files: Arc<Files>,
        monitor: Arc<Monitor>,
        rechecks: Arc<Rechecks>,
    ) -> Sessions {
        let (queue, mut received) = mpsc::unbounded_channel::<Post>();
        let inner = Arc::new(Inner {
            poster: Poster {
                queue,
                batches: Arc::default(),
                clipboards: Arc::default(),
                tracker: core.in_flight.clone(),
            },
            busy: core.busy.clone(),
            core,
            hosts,
            forwards,
            files,
            monitor,
            rechecks,
            state: Mutex::new(State {
                watched: true,
                ..State::default()
            }),
            samples: watch::Sender::new(0),
            #[cfg(test)]
            pause: Mutex::default(),
        });
        let handler = Arc::downgrade(&inner);
        inner.core.runtime.spawn(async move {
            while let Some(post) = received.recv().await {
                let Some(inner) = handler.upgrade() else { break };
                inner.handle(post);
            }
        });
        Sessions { inner }
    }
}

impl Poster {
    pub(super) fn post(&self, session: Uuid, generation: u64, msg: Msg) {
        let mut batches = self.batches.lock().unwrap();
        batches.remove(&(session, generation));
        self.send(session, generation, msg);
    }

    pub(super) fn term(&self, session: Uuid, generation: u64, event: TermEvent) {
        if matches!(event, TermEvent::ChildExit(_)) {
            return self.post(session, generation, Msg::Term(event));
        }
        if let TermEvent::Notify { title, body } = &event
            && notice_text(title.as_deref(), body).is_none()
        {
            return;
        }
        let mut batches = self.batches.lock().unwrap();
        let clipboard = matches!(event, TermEvent::ClipboardStore(_)).then(|| self.clipboards.fetch_add(1, Ordering::Relaxed) + 1);
        if let Some(batch) = batches.get(&(session, generation)) {
            let (events, last) = &mut *batch.lock().unwrap();
            *last = clipboard.unwrap_or(*last);
            return merge(events, event);
        }
        let batch = Arc::new(Mutex::new((vec![event], clipboard.unwrap_or(0))));
        batches.insert((session, generation), batch.clone());
        self.send(session, generation, Msg::Merged(batch));
    }

    fn take(&self, session: Uuid, generation: u64, batch: &Batch) -> (Vec<TermEvent>, u64) {
        let mut batches = self.batches.lock().unwrap();
        if batches.get(&(session, generation)).is_some_and(|open| Arc::ptr_eq(open, batch)) {
            batches.remove(&(session, generation));
        }
        std::mem::take(&mut batch.lock().unwrap())
    }

    fn send(&self, session: Uuid, generation: u64, msg: Msg) {
        let _ = self.queue.send(Post {
            session,
            generation,
            msg,
            _tracked: self.tracker.track(),
        });
    }
}

fn merge(events: &mut Vec<TermEvent>, event: TermEvent) {
    let mark = |e: &&TermEvent| matches!(e, TermEvent::CommandStart | TermEvent::CommandEnd(_));
    let superseded = |e: &TermEvent| mark(&e) || matches!(e, TermEvent::WorkingDirectory(_));
    let kind = |e: &TermEvent| match e {
        TermEvent::ResetTitle => std::mem::discriminant(&TermEvent::Title(String::new())),
        e => std::mem::discriminant(e),
    };
    let segment = events.iter().rposition(|e| matches!(e, TermEvent::Replay(_))).map_or(0, |at| at + 1);
    match event {
        TermEvent::Replay(true) => match events.iter().position(|e| *e == TermEvent::Replay(false)) {
            Some(end) => {
                let mut replaying = false;
                for e in events.split_off(end + 1) {
                    match e {
                        TermEvent::Replay(on) => replaying = on,
                        TermEvent::Bell | TermEvent::Notify { .. } if replaying => {}
                        e if superseded(&e) => {}
                        e => merge(events, e),
                    }
                }
                events.push(event);
            }
            None => match events.iter().position(|e| *e == event) {
                Some(begin) => {
                    let after = events.split_off(begin + 1);
                    events.extend(after.into_iter().filter(|e| !superseded(e)));
                }
                None => events.push(event),
            },
        },
        TermEvent::CommandStart => {
            let before = events.split_off(segment);
            events.extend(before.into_iter().filter(|e| !mark(&e)));
            events.push(event);
        }
        TermEvent::CommandEnd(_) => {
            if events[segment..].iter().rfind(mark).is_none_or(|e| *e == TermEvent::CommandStart) {
                events.push(event);
            }
        }
        TermEvent::Replay(false) => events.push(event),
        _ => match events[segment..].iter_mut().find(|e| kind(e) == kind(&event)) {
            Some(same) => *same = event,
            None => events.push(event),
        },
    }
}

impl Inner {
    fn handle(self: &Arc<Self>, post: Post) {
        match post.msg {
            Msg::Listed(kept, outbound) => self.listed(post.session, post.generation, kept, outbound),
            Msg::Merged(batch) => {
                let (events, clipboard) = self.poster.take(post.session, post.generation, &batch);
                for event in events {
                    self.deliver(post.session, post.generation, Msg::Term(event), clipboard);
                }
            }
            msg => self.deliver(post.session, post.generation, msg, 0),
        }
    }

    fn deliver(self: &Arc<Self>, id: Uuid, generation: u64, msg: Msg, clipboard: u64) {
        let mut fx = self.effects();
        let first = {
            let mut guard = self.lock();
            let state = &mut *guard;
            let seen = state.seen();
            let osc52 = matches!(msg, Msg::Term(TermEvent::ClipboardStore(_))) && clipboard >= state.clipboard && self.core.settings.osc52_write();
            if let Some(s) = state.sessions.iter_mut().find(|s| s.id == id && s.generation == generation) {
                let epoch = s.epoch;
                s.handle(msg, seen == Some(s.id), osc52, &mut state.issues, &mut state.notices, &mut fx);
                if fx.clipboard.is_some() {
                    state.clipboard = clipboard;
                }
                if s.epoch > epoch {
                    state.tokens += 1;
                    s.joined = state.tokens;
                }
            }
            state.recount(&mut fx);
            fx.touch.filter(|c| {
                let mut connected = state
                    .sessions
                    .iter()
                    .filter(|s| s.target == Target::Ssh(*c) && matches!(s.status, Status::Connected));
                connected.next().is_some_and(|s| s.id == id) && connected.next().is_none()
            })
        };
        self.apply(fx);
        if let Some(connection) = first {
            self.forwards.connected(connection);
        }
    }
}
