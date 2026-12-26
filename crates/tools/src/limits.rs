//! Register before releasing the vault mutex so revocation cannot miss a newly authorized call.
//! Each key has one notification channel for its active calls. The last permit removes it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rokan_core::access::AccessKey;
use rokan_tools_proto::{ErrorCode, ToolError};
use tokio::sync::watch;
use uuid::Uuid;

use crate::error;

pub const FILE_BYTES: usize = 8 * 1024 * 1024;
pub const STREAM_BYTES: usize = 1024 * 1024;
pub const ENTRIES: usize = 5000;

#[derive(Default)]
pub struct Limits(Mutex<HashMap<Uuid, (u32, watch::Sender<()>)>>);

pub struct Permit {
    limits: Arc<Limits>,
    id: Uuid,
    revoked: watch::Receiver<()>,
    expires_at: Option<i64>,
}

impl Limits {
    pub fn enter(self: &Arc<Self>, key: &AccessKey) -> Result<Permit, ToolError> {
        let mut active = self.0.lock().unwrap();
        let (count, notify) = active.entry(key.id).or_insert_with(|| (0, watch::Sender::new(())));
        if *count >= key.max_concurrent.min(4) {
            return Err(error(ErrorCode::Busy));
        }
        *count += 1;
        Ok(Permit {
            limits: self.clone(),
            id: key.id,
            revoked: notify.subscribe(),
            expires_at: key.expires_at,
        })
    }

    pub fn revoked(&self, id: Uuid) {
        if let Some((_, notify)) = self.0.lock().unwrap().get(&id) {
            notify.send_replace(());
        }
    }
}

impl Permit {
    pub async fn cancelled(&mut self) {
        let Some(at) = self.expires_at else {
            let _ = self.revoked.changed().await;
            return;
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let remaining = Duration::from_secs(at as u64).saturating_sub(now);
        if !remaining.is_zero() {
            tokio::select! {
                _ = self.revoked.changed() => {},
                _ = tokio::time::sleep(remaining) => {},
            }
        }
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut active = self.limits.0.lock().unwrap();
        if let Some((count, _)) = active.get_mut(&self.id) {
            *count -= 1;
            if *count == 0 {
                active.remove(&self.id);
            }
        }
    }
}
