//! A host in a group is within reach of every access key of that group and of the groups above it. So every write that puts
//! hosts in a group asks `approved` first and is refused until a person has agreed. What they agreed to is worth nothing
//! for another group, for a key that came since, or for one whose rights are others by now: they are asked again.
//! `AppError::Unapproved` means that nothing was written: ask `AiQuestion::Move` about its group and write again with the
//! approval. An import asks about all of its groups in one question of its own.
//!
//! shortcut: the keys are read just before the write instead of in its transaction, check them in the vault once anybody
//! but the person at this computer can change keys

#[cfg(test)]
mod tests;

use crate::backend::{BResult, Backend, BackendError};
use rokan_core::access::{AccessKey, DesktopTier, Tier};
use uuid::Uuid;

type Rights = (Uuid, Tier, DesktopTier, Option<i64>);

/// The keys that may reach the hosts that join a group, by group. Only an answered question hands one out.
#[derive(Debug, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct MoveApproval(Vec<(Uuid, Rights)>);

fn rights(key: &AccessKey) -> Rights {
    (key.id, key.tier, key.desktop, key.expires_at)
}

impl MoveApproval {
    pub(crate) fn add(&mut self, group: Uuid, keys: &[AccessKey]) {
        self.0.extend(keys.iter().map(|key| (group, rights(key))));
    }
}

pub(super) fn names(keys: &[AccessKey]) -> String {
    crate::i18n::list(&keys.iter().map(|key| &*key.name).collect::<Vec<_>>(), &crate::i18n::current())
}

pub(crate) async fn approved(backend: &dyn Backend, groups: impl IntoIterator<Item = Uuid>, approval: Option<&MoveApproval>) -> BResult<()> {
    for group in groups {
        let keys = backend.keys_covering_group(group).await?;
        if !keys
            .iter()
            .all(|key| approval.is_some_and(|approval| approval.0.contains(&(group, rights(key)))))
        {
            return Err(BackendError::Unapproved { group, keys: names(&keys) });
        }
    }
    Ok(())
}
