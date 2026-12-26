//! Shared shutdown work counter. Count opens before dispatch and closes when detaching a
//! link under the session lock so the waiter cannot see an empty model before cleanup is
//! counted. Hold the guard until the work ends.
//!
//! shortcut: shutdown is called from a platform thread, never from inside the runtime's executor;
//! there an open task in flight could not finish and the wait would run to the deadline. Move the
//! wait off the caller if shutdown ever has to run inside the runtime.

use std::sync::{Arc, Condvar, Mutex};

#[derive(Default)]
pub(crate) struct Busy {
    count: Mutex<usize>,
    idle: Condvar,
    #[cfg(test)]
    pub(crate) waiting: Mutex<Option<std::sync::mpsc::Sender<()>>>,
}

pub(crate) struct Working(Arc<Busy>);

impl Busy {
    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        *self.count.lock().unwrap()
    }

    pub(crate) fn start(self: &Arc<Self>) -> Working {
        *self.count.lock().unwrap() += 1;
        Working(self.clone())
    }

    pub(crate) fn wait(&self, deadline: std::time::Instant) {
        let mut count = self.count.lock().unwrap();
        while *count > 0 {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return;
            }
            #[cfg(test)]
            if let Some(waiting) = self.waiting.lock().unwrap().take() {
                let _ = waiting.send(());
            }
            count = self.idle.wait_timeout(count, left).unwrap().0;
        }
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        let mut count = self.0.count.lock().unwrap();
        *count -= 1;
        if *count == 0 {
            self.0.idle.notify_all();
        }
    }
}
