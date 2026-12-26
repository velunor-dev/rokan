//! Questions to the system that can hang, such as one to a disk whose driver is stuck. Each kind has one Limited. A
//! thread of its own asks, only for as long as the answer takes, and callers that come meanwhile share it.
//!
//! A stuck thread cannot be ended. So there is at most one for each kind, and later calls fail at once until it returns.
//! The one after that asks anew.

use std::io;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

pub struct Limited<T> {
    query: Box<dyn Fn() -> T + Send + Sync>,
    state: Mutex<State<T>>,
    answered: Condvar,
}

struct State<T> {
    round: u64,
    deadline: Option<Instant>,
    answer: Option<(u64, T)>,
}

#[derive(Debug)]
pub enum Late {
    Unstarted(io::Error),
    Timeout,
    Stuck,
}

impl<T: Clone + Send + 'static> Limited<T> {
    pub fn new(query: impl Fn() -> T + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            query: Box::new(query),
            state: Mutex::new(State {
                round: 0,
                deadline: None,
                answer: None,
            }),
            answered: Condvar::new(),
        })
    }

    pub fn ask(self: &Arc<Self>, limit: Duration) -> Result<T, Late> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let deadline = match state.deadline {
            Some(deadline) if deadline <= Instant::now() => return Err(Late::Stuck),
            Some(deadline) => deadline,
            None => {
                state.round += 1;
                let (round, asked) = (state.round, self.clone());
                let worker = thread::Builder::new().spawn(move || {
                    let answer = (asked.query)();
                    let mut state = asked.state.lock().unwrap_or_else(PoisonError::into_inner);
                    state.answer = Some((round, answer));
                    state.deadline = None;
                    asked.answered.notify_all();
                });
                worker.map_err(Late::Unstarted)?;
                *state.deadline.insert(Instant::now() + limit)
            }
        };
        let round = state.round;
        loop {
            if let Some((answered, answer)) = &state.answer
                && *answered >= round
            {
                return Ok(answer.clone());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Late::Timeout);
            }
            state = self.answered.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc;

    use super::*;

    const LIMIT: Duration = Duration::from_millis(100);
    const WAIT: Duration = Duration::from_secs(10);

    #[test]
    fn a_stuck_query_fails_at_once_and_works_again_after_it_returned() {
        let (go, gate) = mpsc::channel();
        let (gate, asked) = (Mutex::new(gate), Arc::new(AtomicU32::new(0)));
        let count = asked.clone();
        let query = Limited::new(move || {
            let nth = count.fetch_add(1, Ordering::SeqCst) + 1;
            gate.lock().unwrap().recv().unwrap();
            nth
        });
        assert!(matches!(query.ask(LIMIT), Err(Late::Timeout)));
        for _ in 0..3 {
            let started = Instant::now();
            assert!(matches!(query.ask(WAIT), Err(Late::Stuck)));
            assert!(started.elapsed() < WAIT / 2);
        }
        assert_eq!(asked.load(Ordering::SeqCst), 1);

        go.send(()).unwrap();
        go.send(()).unwrap();
        let end = Instant::now() + WAIT;
        let answer = loop {
            match query.ask(WAIT) {
                Err(Late::Stuck) if Instant::now() < end => thread::yield_now(),
                answer => break answer,
            }
        };
        assert_eq!(answer.unwrap(), 2);
    }
}
