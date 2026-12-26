//! Mock values live only in the simulated vault. Listing and grant lookup use metadata.

use super::{ai::Ai, *};
use crate::ai::SecretGrant;
use crate::backend::{CountedSecret, SecretValues};
use rokan_core::platform_secrets::{Platform, PlatformSecret, SecretDraft};
use rokan_core::store::StoreError;

fn invalid() -> BackendError {
    BackendError::Vault(StoreError::Malformed.into())
}

impl State {
    pub(super) fn populate_secrets(&mut self) {
        for (name, platform, fields) in [
            ("edge", Platform::Cloudflare, &["CLOUDFLARE_API_TOKEN"][..]),
            ("storage", Platform::Aws, &["AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY"]),
            ("releases", Platform::Github, &["GH_TOKEN"]),
        ] {
            let id = self.next_id();
            let row = PlatformSecret {
                id,
                name: name.into(),
                platform,
                note: String::new(),
                vars: fields.iter().map(|s| s.to_string()).collect(),
                created_at: NOW,
                updated_at: NOW,
                last_used_at: None,
            };
            let values = fields.iter().map(|s| (s.to_string(), Zeroizing::new("demo".into()))).collect();
            self.ai.secrets.push((row, values));
        }
        for key in self.ai.keys.iter().take(2) {
            self.ai.grants.insert(key.id, vec![self.ai.secrets[0].0.id]);
        }
    }

    pub(super) fn save_platform_secret(&mut self, id: Option<Uuid>, draft: SecretDraft) -> BResult<()> {
        if self.ai.secrets.iter().any(|(s, _)| s.name == draft.name && Some(s.id) != id) {
            return Err(invalid());
        }
        let vars = draft.vars.iter().map(|(name, _)| name.clone()).collect();
        let mut row = PlatformSecret {
            id: id.unwrap_or_else(|| self.next_id()),
            name: draft.name,
            platform: draft.platform,
            note: draft.note,
            vars,
            created_at: NOW,
            updated_at: NOW,
            last_used_at: None,
        };
        if let Some(id) = id {
            let old = self.ai.secrets.iter_mut().find(|(s, _)| s.id == id).ok_or_else(invalid)?;
            row.created_at = old.0.created_at;
            row.last_used_at = old.0.last_used_at;
            *old = (row, draft.vars);
        } else {
            self.ai.secrets.push((row, draft.vars));
        }
        Ok(())
    }
}

impl Ai {
    pub(super) fn set_grants(&mut self, key: Uuid, ids: Vec<Uuid>) -> BResult<()> {
        if ids
            .iter()
            .enumerate()
            .any(|(i, id)| ids[..i].contains(id) || !self.secrets.iter().any(|(s, _)| s.id == *id))
        {
            return Err(invalid());
        }
        self.grants.insert(key, ids);
        Ok(())
    }

    fn active_grants(&self, id: Uuid, now: i64) -> impl Iterator<Item = &rokan_core::access::AccessKey> {
        self.keys
            .iter()
            .filter(move |key| crate::backend::active_key(key, now) && self.grants.get(&key.id).is_some_and(|ids| ids.contains(&id)))
    }

    pub(super) fn platform_secrets(&self) -> Vec<CountedSecret> {
        let now = jiff::Timestamp::now().as_second();
        self.secrets
            .iter()
            .map(|(s, _)| (s.clone(), self.active_grants(s.id, now).filter(|key| !key.paused).count() as u32))
            .collect()
    }

    pub(super) fn secret_values(&self, id: Uuid) -> BResult<SecretValues> {
        self.secrets
            .iter()
            .find(|(s, _)| s.id == id)
            .map(|(_, values)| values.clone())
            .ok_or_else(invalid)
    }

    pub(super) fn secret_delete_impact(&self, id: Uuid) -> Vec<SecretGrant> {
        self.active_grants(id, jiff::Timestamp::now().as_second())
            .map(|k| SecretGrant::new(k.name.clone(), k.tier))
            .collect()
    }

    pub(super) fn delete_platform_secret(&mut self, id: Uuid) {
        self.secrets.retain(|(s, _)| s.id != id);
        for grants in self.grants.values_mut() {
            grants.retain(|i| *i != id);
        }
    }
}
