//! Keep failed fingerprints across restarts. A new fingerprint starts a fresh
//! quiet period. A root change bypasses the time windows but keeps retry limits.
//! Read errors back off separately. After three retries only probe once an hour.
//! Only a successful upload establishes the one-hour window.

use super::*;
use tokio::time::{MissedTickBehavior, interval_at};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Target {
    pub account_id: String,
    pub space_id: String,
    pub vault_id: [u8; 16],
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Schedule {
    target: Option<Target>,
    #[serde(rename = "auto_failure_streak")]
    pub failure_streak: u8,
    pub failure_code: Option<String>,
    pub last_success: Option<u64>,
    pub uploaded: Option<[u8; 32]>,
    pub upload_id: Option<String>,
    pub pending_root: Option<String>,
    pub read_error: Option<String>,
    pub read_failures: u8,
    pub read_retry_at: u64,
    failed: Option<[u8; 32]>,
    pub failed_at: Option<u64>,
    pub failures: u8,
    pub retry_at: u64,
    #[serde(skip)]
    observed: Option<([u8; 32], u64)>,
}

impl Schedule {
    pub fn rebind(&mut self, target: Target) -> bool {
        if self.target.as_ref() == Some(&target) {
            return false;
        }
        *self = Self {
            target: Some(target),
            ..Self::default()
        };
        true
    }

    pub fn clear_read_error(&mut self) {
        self.read_error = None;
        self.read_failures = 0;
        self.read_retry_at = 0;
    }

    pub fn due(&mut self, hash: [u8; 32], now: u64) -> bool {
        if self.failed == Some(hash) {
            return self.failures <= 3 && now >= self.retry_at;
        }
        self.failed = None;
        self.failed_at = None;
        self.failures = 0;
        if self.pending_root.is_some() {
            return true;
        }
        if self.uploaded == Some(hash) {
            self.observed = None;
            return false;
        }
        let Some((_, since)) = self.observed.filter(|(h, _)| *h == hash) else {
            self.observed = Some((hash, now));
            return false;
        };
        now.saturating_sub(since) >= 600 && self.last_success.is_none_or(|t| now.saturating_sub(t) >= 3600)
    }
    pub fn auto_failure(&mut self, code: &str) {
        self.failure_streak = self.failure_streak.saturating_add(1);
        self.failure_code = Some(code.to_owned());
    }

    pub fn failure(&mut self, hash: [u8; 32], now: u64, too_large: bool, retry_after: u64) {
        self.failures = if too_large {
            4
        } else if self.failed == Some(hash) {
            self.failures.saturating_add(1)
        } else {
            1
        };
        self.failed = Some(hash);
        self.failed_at = Some(now);
        self.retry_at = now.saturating_add(3600.max(retry_after));
    }
    pub fn success(&mut self, hash: [u8; 32], now: u64, id: String) {
        *self = Self {
            target: self.target.take(),
            last_success: Some(now),
            upload_id: Some(id),
            uploaded: Some(hash),
            ..Self::default()
        };
    }
}

impl Inner {
    pub(super) fn schedule(self: &Arc<Self>) {
        let mut state = self.state.lock().unwrap();
        if let Some(job) = state.job.take() {
            job.abort()
        }
        state.saved.schedule.observed = None;
        if let Some(root) = self.core.root_id()
            && state.saved.schedule.pending_root.as_ref().is_some_and(|pending| pending != &root)
        {
            state.saved.schedule.pending_root = None;
            state.dirty = true;
        }
        self.update_timer(&mut state);
        if state.job.is_some() && state.saved.schedule.pending_root.is_some() {
            let this = self.clone();
            self.core.spawn(async move {
                let _ = this.run(|inner| async move { inner.backup(true).await }).await;
            });
        }
    }

    pub(super) fn update_timer(self: &Arc<Self>, state: &mut State) {
        let saved = &state.saved;
        if (!saved.auto && saved.schedule.pending_root.is_none() && !state.dirty)
            || saved.signed_in.is_none()
            || saved.expired
            || saved.upgrade_paused.is_some()
            || self.core.root_id().is_none()
            || self.core.unlocked().is_none()
        {
            if let Some(job) = state.job.take() {
                job.abort();
            }
            return;
        }
        if state.job.is_some() {
            return;
        }
        let weak = Arc::downgrade(self);
        let period = Duration::from_secs(600);
        state.job = Some(
            self.core
                .runtime
                .spawn(async move {
                    let mut timer = interval_at(Instant::now() + period, period);
                    timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
                    loop {
                        timer.tick().await;
                        let Some(inner) = weak.upgrade() else { return };
                        let _ = inner.run(|this| async move { this.backup(true).await }).await;
                    }
                })
                .abort_handle(),
        );
    }
}
