use super::connections::{Secret, canonical, connection_error, ed25519, edited, endpoint_of, profile_error, same_key, stored_trust};
use super::import::passphrase;
use super::*;
use crate::app::{RootAccess, RootChangeOutcome};
use crate::backend::real::write_atomically;
use crate::backend::{Backend, CountedSecret, DesktopLink, EnvRead, GrantedKey, ImportSource, PluginFile, SecretValues, SourceProbe};
use crate::costs::lookup as domain;
use crate::{
    ai::{EnvSource, InstallResult, SecretGrant},
    backend::ServerStatus,
};
use rokan_core::cloud::CloudError;
use rokan_core::collect::desktop::DesktopSettings;
use rokan_core::collect::route::{RouteRequest, RouteUpdate};
use rokan_core::commands::COMMAND_LIMIT;
use rokan_core::platform_secrets::SecretDraft;
use rokan_core::recent::RECENT_LIMIT;
use rokan_core::ssh::{ChannelError, ConnectError, ManageFault, OpensshRemoval, OpensshSource, TrialReport};
use rokan_core::{access, audit};
use rokan_https::{Cancel, HttpError};

struct Deploying<'a> {
    mock: &'a MockBackend,
    key: Uuid,
}

impl Drop for Deploying<'_> {
    fn drop(&mut self) {
        if let Some(n) = self.mock.lock().deploying.get_mut(&self.key) {
            *n -= 1;
        }
    }
}

impl Backend for MockBackend {
    fn mock_language(&self, language: &str) {
        self.lock().initialize_firewalls(language);
    }

    fn mock_networks(&self) -> Option<fn(std::net::IpAddr) -> Option<rokan_mmdb::Network>> {
        self.lock().route_scene.map(|_| route::network as fn(_) -> _)
    }

    fn mock_dns(&self) -> Option<crate::manage::DnsCheck> {
        #[cfg(test)]
        if self.lock().dns_pending {
            return Some(crate::manage::DnsCheck::Pending);
        }
        Some(crate::manage::DnsCheck::Ready)
    }
    fn server_status(&self) -> ServerStatus {
        let mut state = self.lock();
        state.calls.push(method::SERVER_STATUS.into());
        state.ai.servers
    }

    fn configure_servers(&self, mcp: Option<u16>, cli: bool) -> BoxFuture<'_, BResult<()>> {
        self.run(method::CONFIGURE_SERVERS, move |s| {
            s.locked()?;
            s.ai.servers = ServerStatus {
                mcp_port: mcp,
                socket_listening: cli,
                error: None,
            };
            Ok(())
        })
    }

    fn access_keys(&self) -> BoxFuture<'_, BResult<Vec<GrantedKey>>> {
        self.run(method::ACCESS_KEYS, move |s| {
            s.unlocked()?;
            Ok(s.ai
                .keys
                .iter()
                .map(|key| (key.clone(), s.ai.grants.get(&key.id).cloned().unwrap_or_default()))
                .collect())
        })
    }

    fn create_access_key(
        &self,
        name: String,
        tier: access::Tier,
        desktop: access::DesktopTier,
        scope: access::Scope,
        expires_at: Option<i64>,
        secret_ids: Vec<Uuid>,
    ) -> BoxFuture<'_, BResult<(access::AccessKey, Zeroizing<String>)>> {
        self.run(method::CREATE_ACCESS_KEY, move |s| {
            s.unlocked()?;
            let id = s.next_id();
            let prefix = format!("{:08x}", id.as_u128());
            let secret = Zeroizing::new(format!("rk_{prefix}_mock"));
            let key = access::AccessKey {
                id,
                name,
                prefix,
                tier,
                desktop,
                scope,
                expires_at,
                created_at: NOW,
                last_used_at: None,
                revoked_at: None,
                paused: false,
                max_concurrent: 4,
            };
            s.ai.set_grants(id, secret_ids)?;
            s.ai.keys.push(key.clone());
            Ok((key, secret))
        })
    }

    fn update_access_key(
        &self,
        id: Uuid,
        name: String,
        tier: access::Tier,
        desktop: access::DesktopTier,
        scope: access::Scope,
        expires_at: Option<i64>,
        secret_ids: Vec<Uuid>,
    ) -> BoxFuture<'_, BResult<()>> {
        self.run(method::UPDATE_ACCESS_KEY, move |s| {
            s.unlocked()?;
            let index = s.ai.keys.iter().position(|k| k.id == id).ok_or(BackendError::Unavailable)?;
            s.ai.set_grants(id, secret_ids)?;
            let k = &mut s.ai.keys[index];
            k.name = name;
            k.tier = tier;
            k.desktop = desktop;
            k.scope = scope;
            k.expires_at = expires_at;
            Ok(())
        })
    }

    fn platform_secrets(&self) -> BoxFuture<'_, BResult<Vec<CountedSecret>>> {
        self.run(method::PLATFORM_SECRETS, move |s| {
            s.unlocked()?;
            Ok(s.ai.platform_secrets())
        })
    }

    fn secret_values(&self, id: Uuid) -> BoxFuture<'_, BResult<SecretValues>> {
        self.run(method::SECRET_VALUES, move |s| {
            s.unlocked()?;
            s.ai.secret_values(id)
        })
    }

    fn save_platform_secret(&self, id: Option<Uuid>, draft: SecretDraft) -> BoxFuture<'_, BResult<()>> {
        self.run(method::SAVE_PLATFORM_SECRET, move |s| {
            s.unlocked()?;
            s.save_platform_secret(id, draft)
        })
    }

    fn delete_platform_secret(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.run(method::DELETE_PLATFORM_SECRET, move |s| {
            s.unlocked()?;
            s.ai.delete_platform_secret(id);
            Ok(())
        })
    }

    fn secret_delete_impact(&self, id: Uuid) -> BoxFuture<'_, BResult<Vec<SecretGrant>>> {
        self.run(method::SECRET_DELETE_IMPACT, move |s| {
            s.unlocked()?;
            Ok(s.ai.secret_delete_impact(id))
        })
    }

    fn read_env_file(&self, path: String) -> BoxFuture<'_, BResult<EnvRead>> {
        self.run(method::READ_ENV_FILE, move |s| {
            s.unlocked()?;
            Ok((Zeroizing::new(b"API_TOKEN=demo\n".to_vec()), EnvSource { path, metadata: None }))
        })
    }

    fn trash_file(&self, _source: Arc<EnvSource>) -> BoxFuture<'_, BResult<Option<String>>> {
        self.run(method::TRASH_FILE, move |s| {
            s.unlocked()?;
            Ok(None)
        })
    }

    fn revoke_access_key(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.run(method::REVOKE_ACCESS_KEY, move |s| {
            s.unlocked()?;
            if let Some(k) = s.ai.keys.iter_mut().find(|k| k.id == id) {
                k.revoked_at.get_or_insert(NOW);
            }
            Ok(())
        })
    }

    fn resume_access_keys(&self, ids: Option<Vec<Uuid>>) -> BoxFuture<'_, BResult<()>> {
        self.run(method::RESUME_ACCESS_KEYS, move |s| {
            s.unlocked()?;
            for k in &mut s.ai.keys {
                if k.revoked_at.is_none() && ids.as_ref().is_none_or(|list| list.contains(&k.id)) {
                    k.paused = false;
                }
            }
            Ok(())
        })
    }

    fn pauses(&self) -> BoxFuture<'_, BResult<Vec<access::Pause>>> {
        self.run(method::PAUSES, move |s| {
            s.unlocked()?;
            Ok(s.ai.pauses.clone())
        })
    }

    fn confirm_pause(&self, key: Uuid, connection: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.run(method::CONFIRM_PAUSE, move |s| {
            s.unlocked()?;
            s.ai.pauses.retain(|p| p.key_id != key || p.connection_id != connection);
            Ok(())
        })
    }

    fn list_calls(&self, filter: audit::CallFilter) -> BoxFuture<'_, BResult<Vec<audit::CallRow>>> {
        self.run(method::LIST_CALLS, move |s| {
            s.unlocked()?;
            Ok(s.ai
                .calls
                .iter()
                .filter(|r| {
                    filter.key_id.is_none_or(|id| Some(id) == r.key_id)
                        && filter.connection_id.is_none_or(|id| Some(id) == r.connection_id)
                        && filter.result.is_none_or(|result| result == r.result)
                })
                .cloned()
                .collect())
        })
    }

    fn call_args(&self, id: Uuid) -> BoxFuture<'_, BResult<String>> {
        self.run(method::CALL_ARGS, move |s| {
            s.unlocked()?;
            let row = s.ai.calls.iter().find(|r| r.id == id).ok_or(BackendError::Unavailable)?;
            if let Some(args) = s.ai.args.get(&id) {
                return Ok((*args).to_owned());
            }
            let mut args = serde_json::json!({"connection": row.connection_id.map(|id| id.to_string())});
            match row.tool.as_str() {
                "hosts" => args = serde_json::json!({"host_count":3}),
                "cat" => args["path"] = "/opt/app/compose.yaml".into(),
                "put" => args = serde_json::json!({"path":"/opt/app/.env","encoding":"text","bytes":0,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"}),
                "exec" => {
                    args["connection"] = "web-3".into();
                    args["command"] = "uptime".into();
                    args["timeout_secs"] = 30.into();
                }
                _ => {}
            }
            Ok(args.to_string())
        })
    }

    fn clear_calls(&self) -> BoxFuture<'_, BResult<()>> {
        self.run(method::CLEAR_CALLS, move |s| {
            s.unlocked()?;
            s.ai.calls.clear();
            Ok(())
        })
    }

    fn keys_covering_group(&self, group: Uuid) -> BoxFuture<'_, BResult<Vec<access::AccessKey>>> {
        self.run(method::KEYS_COVERING_GROUP, move |s| {
            s.unlocked()?;
            let mut path = Vec::new();
            let mut next = Some(group);
            while let Some(id) = next {
                let g = &s.groups[s.group_index(id)?];
                path.push(id);
                next = g.parent;
            }
            Ok(s.ai
                .keys
                .iter()
                .filter(|k| k.revoked_at.is_none() && matches!(&k.scope, access::Scope::Groups(ids) if ids.iter().any(|id| path.contains(id))))
                .cloned()
                .collect())
        })
    }

    fn install_skill(&self, dir: Option<String>, overwrite: bool) -> BoxFuture<'_, BResult<String>> {
        self.run(method::INSTALL_SKILL, move |s| {
            s.unlocked()?;
            let path = PathBuf::from(dir.unwrap_or_else(|| "~/.agents/skills/rokan".into())).join("SKILL.md");
            if !s.ai.skills.insert(path.clone()) && !overwrite {
                return Err(BackendError::File(FileError::Exists));
            }
            Ok(path.display().to_string())
        })
    }

    fn install_cli(&self) -> BoxFuture<'_, BResult<InstallResult>> {
        self.run(method::INSTALL_CLI, move |s| {
            s.unlocked()?;
            Ok(InstallResult::Installed)
        })
    }

    fn components(&self, cancel: Arc<Cancel>) -> BoxFuture<'_, Result<String, CloudError>> {
        let fetch = self.run(method::COMPONENTS, |s| Ok(s.components_missing));
        Box::pin(async move {
            match fetch.await {
                _ if cancel.is_aborted() => Err(CloudError::Network(HttpError::Connect)),
                Ok(true) => Err(CloudError::NotFound),
                Ok(false) => Ok((1..=17)
                    .map(|n| format!("component-{n} 1.0.{n}\n\n{}\n", include_str!("../../../../../LICENSE")))
                    .collect()),
                Err(_) => Err(CloudError::Network(HttpError::Timeout)),
            }
        })
    }

    fn docker(&self, connection: Uuid) -> BResult<Arc<dyn DockerLink>> {
        self.lock().known_connection(connection)?;
        Ok(self.docker_fixture(connection))
    }

    fn release(&self) {
        let mut state = self.lock();
        state.released = true;
        state.ai.servers = ServerStatus::default();
    }

    fn lock_data_dir(&self) -> BoxFuture<'_, BResult<()>> {
        self.run(method::LOCK_DATA_DIR, |state| {
            if state.released {
                return Err(BackendError::Unavailable);
            }
            state.locked = true;
            Ok(())
        })
    }

    fn keystore_reads(&self) -> tokio::sync::watch::Receiver<Option<tokio::time::Instant>> {
        self.keystore_reads.subscribe()
    }

    fn open_vault(&self, prompts: Arc<dyn UserPrompts>) -> BoxFuture<'_, BResult<OpenState>> {
        if self.lock().keystore_waits {
            self.keystore_reading(true);
            return Box::pin(std::future::pending());
        }
        self.unlock_on_error(self.run(method::OPEN_VAULT, move |state| {
            state.locked()?;
            state.prompts = Some(prompts);
            let open = if state.root_missing {
                OpenState::RootMissing {
                    recoverable: state.recoverable,
                }
            } else if let Some(error) = &state.keystore_error {
                return Err(BackendError::Vault(error.clone().into()));
            } else if state.password_needed {
                OpenState::PasswordNeeded
            } else {
                OpenState::Ready {
                    locked: state.vault_locked,
                    root: state.root_id(),
                }
            };
            state.vault = Some(open.clone());
            Ok(open)
        }))
    }

    fn password_only(&self) -> bool {
        self.lock().password_only
    }

    fn create_vault(&self, password: Zeroizing<String>, _: Arc<dyn UserPrompts>) -> BoxFuture<'_, BResult<[u8; 16]>> {
        self.unlock_on_error(self.run(method::CREATE_VAULT, move |state| {
            if state.locked().is_err() || state.vault != Some(OpenState::PasswordNeeded) {
                return Err(BackendError::Unavailable);
            }
            state.password_needed = false;
            state.lock_password = Some(password);
            state.vault = Some(OpenState::Ready {
                locked: false,
                root: state.root_id(),
            });
            Ok(state.root_id())
        }))
    }

    fn reset_orphaned(&self, password: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<[u8; 16]>> {
        self.unlock_on_error(self.run(method::RESET_ORPHANED, move |state| {
            if state.locked().is_err() || !matches!(state.vault, Some(OpenState::RootMissing { .. })) {
                return Err(BackendError::Unavailable);
            }
            state.require_password(password.as_ref())?;
            state.root_missing = false;
            state.cloud_session = None;
            state.root = RESET_ROOT;
            state.vault_locked = false;
            state.lock_password = password;
            state.vault = Some(OpenState::Ready {
                locked: false,
                root: state.root_id(),
            });
            state.passwords.clear();
            state.proxy_passwords.clear();
            state.keys.clear();
            state.deployments.clear();
            state.commands.clear();
            state.costs.clear();
            state.recent.clear();
            Ok(state.root_id())
        }))
    }

    fn lock(&self) -> BoxFuture<'_, BResult<()>> {
        self.run(method::LOCK, |state| {
            state.ready()?;
            state.vault_locked = true;
            Ok(())
        })
    }

    fn derive_root(&self, password: Zeroizing<String>) -> BoxFuture<'_, BResult<RootKey>> {
        self.run(method::DERIVE_ROOT, move |state| {
            state.ready()?;
            if state.lock_password.is_some() {
                state.check_password(Some(&password))?;
            }
            Ok(RootKey::from_bytes(state.root))
        })
    }

    fn install_root(&self, root: RootKey) -> BoxFuture<'_, BResult<()>> {
        self.run(method::INSTALL_ROOT, move |state| {
            state.ready()?;
            state.ours(&root)?;
            state.vault_locked = false;
            Ok(())
        })
    }

    fn protection(&self) -> BoxFuture<'_, BResult<bool>> {
        self.run(method::PROTECTION, |state| {
            state.ready()?;
            Ok(state.lock_password.is_some())
        })
    }

    fn set_password(&self, current: Option<Zeroizing<String>>, new: Zeroizing<String>) -> BoxFuture<'_, BResult<Box<dyn KeychainWrite>>> {
        let write = self.write(Some(new));
        self.run(method::SET_PASSWORD, move |state| {
            state.ready()?;
            state.check_password(current.as_ref())?;
            Ok(write)
        })
    }

    fn remove_password(&self, current: Zeroizing<String>) -> BoxFuture<'_, BResult<Box<dyn KeychainWrite>>> {
        let write = self.write(None);
        self.run(method::REMOVE_PASSWORD, move |state| {
            state.ready()?;
            state.check_password(Some(&current))?;
            state.require_password(None)?;
            Ok(write)
        })
    }

    fn recovery_words(&self, current: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<(Zeroizing<String>, [u8; 16])>> {
        self.run(method::RECOVERY_WORDS, move |state| {
            state.ready()?;
            state.check_password(current.as_ref())?;
            let words = recovery::words(&RootKey::from_bytes(state.root));
            Ok((Zeroizing::new(words.as_str().to_owned()), state.root_id()))
        })
    }

    fn reset_password(&self, words: Zeroizing<String>, new: Zeroizing<String>) -> BoxFuture<'_, BResult<(RootKey, Box<dyn KeychainWrite>)>> {
        let write = self.write(Some(new));
        self.run(method::RESET_PASSWORD, move |state| {
            state.ready()?;
            Ok((state.parse(&words)?, write))
        })
    }

    fn orphan_matches(&self, words: Zeroizing<String>) -> BoxFuture<'_, BResult<()>> {
        self.run(method::ORPHAN_MATCHES, move |state| state.orphan(&words).map(drop))
    }

    fn recover_orphaned(&self, words: Zeroizing<String>, password: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<[u8; 16]>> {
        self.unlock_on_error(self.run(method::RECOVER_ORPHANED, move |state| {
            state.orphan(&words)?;
            state.require_password(password.as_ref())?;
            state.root_missing = false;
            state.vault_locked = false;
            state.lock_password = password;
            state.vault = Some(OpenState::Ready {
                locked: false,
                root: state.root_id(),
            });
            Ok(state.root_id())
        }))
    }

    fn cloud_dir(&self) -> Option<PathBuf> {
        self.lock().data_dir.clone()
    }
    fn cloud_session(&self) -> BoxFuture<'_, BResult<Option<Zeroizing<Vec<u8>>>>> {
        self.run(method::CLOUD_SESSION, |state| {
            state.unlocked()?;
            Ok(state.cloud_session.as_ref().map(|s| Zeroizing::new(s.as_bytes().to_vec())))
        })
    }
    fn save_cloud_session(&self, session: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<()>> {
        self.run(method::SAVE_CLOUD_SESSION, move |state| {
            state.unlocked()?;
            state.cloud_session = session;
            Ok(())
        })
    }

    fn cloud_vault(&self) -> BoxFuture<'_, BResult<Uuid>> {
        self.run(method::CLOUD_VAULT, |s| {
            s.unlocked()?;
            Ok(vault::vault_of(s.root))
        })
    }
    fn cloud_fingerprint(&self, prefs: Vec<u8>, auto: bool) -> BoxFuture<'_, BResult<Option<[u8; 32]>>> {
        use sha2::{Digest, Sha256};
        self.run(method::CLOUD_FINGERPRINT, move |s| {
            s.unlocked()?;
            if auto && !s.has_data() {
                return Ok(None);
            }
            Ok(Some(
                Sha256::new()
                    .chain_update(s.root_id())
                    .chain_update(s.connections.len().to_be_bytes())
                    .chain_update(prefs)
                    .finalize()
                    .into(),
            ))
        })
    }
    fn cloud_export(&self, prefs: Vec<u8>, _: Option<[u8; 32]>, skip_empty: bool) -> BoxFuture<'_, BResult<Option<Vec<u8>>>> {
        self.run(method::CLOUD_EXPORT, move |s| {
            s.unlocked()?;
            if skip_empty && !s.has_data() {
                return Ok(None);
            }
            sealed(s.root, s.connections.len(), &prefs).map(Some)
        })
    }

    fn finish_restore(&self) -> BoxFuture<'_, BResult<()>> {
        self.run(method::FINISH_RESTORE, |state| state.locked())
    }

    fn export_backup(&self, path: PathBuf, password: Option<Zeroizing<String>>, prefs: Vec<u8>) -> BoxFuture<'_, BResult<()>> {
        let detail = format!("{} {} password={}", method::EXPORT_BACKUP, path.display(), present(password.as_ref()));
        self.run_with(method::EXPORT_BACKUP, Some(detail), move |state| {
            state.unlocked()?;
            state.check_password(password.as_ref())?;
            write_atomically(&path, &sealed(state.root, state.connections.len(), &prefs)?)
        })
    }

    fn inspect_backup(&self, path: PathBuf, password: Option<Zeroizing<String>>, words: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<Inspection>> {
        let detail = format!(
            "{} {} password={} words={}",
            method::INSPECT_BACKUP,
            path.display(),
            present(password.as_ref()),
            present(words.as_ref())
        );
        let mock = self.me.clone();
        self.run_with(method::INSPECT_BACKUP, Some(detail), move |state| {
            let stage = MockStage {
                mock,
                _alive: state.checks.clone(),
            };
            state.inspect(&path, password, words, stage)
        })
    }

    fn cancel_restore(&self) -> BoxFuture<'_, BResult<()>> {
        self.run(method::CANCEL_RESTORE, |state| {
            state.opened()?;
            state.staged = None;
            Ok(())
        })
    }

    fn load_settings(&self) -> BoxFuture<'_, BResult<Option<Vec<u8>>>> {
        self.run(method::LOAD_SETTINGS, |state| {
            state.locked()?;
            Ok(state.settings.clone())
        })
    }

    fn save_settings(&self, bytes: Vec<u8>) -> BoxFuture<'_, BResult<()>> {
        self.run(method::SAVE_SETTINGS, |state| {
            state.locked()?;
            state.settings = Some(bytes);
            Ok(())
        })
    }

    fn user_themes(&self) -> BoxFuture<'_, BResult<Vec<ThemeFile>>> {
        self.run(method::USER_THEMES, |state| {
            state.locked()?;
            if state.themes_unreadable {
                return Err(BackendError::ThemesUnreadable(PathBuf::from(THEMES_DIR)));
            }
            Ok(state.themes.clone())
        })
    }

    fn plugin_files(&self) -> BoxFuture<'_, BResult<Vec<PluginFile>>> {
        self.run(method::PLUGIN_FILES, |state| {
            state.locked()?;
            Ok(state.plugin_files.clone().into_iter().collect())
        })
    }

    fn save_plugin_file(&self, name: String, bytes: Option<Vec<u8>>) -> BoxFuture<'_, BResult<()>> {
        self.run(method::SAVE_PLUGIN_FILE, |state| {
            state.locked()?;
            match bytes {
                Some(bytes) => state.plugin_files.insert(name, bytes),
                None => state.plugin_files.remove(&name),
            };
            Ok(())
        })
    }

    fn plugin_download(&self, name: String, limit: u64) -> BoxFuture<'_, BResult<Vec<u8>>> {
        self.run_with(method::PLUGIN_DOWNLOAD, Some(format!("{} {name}", method::PLUGIN_DOWNLOAD)), move |state| {
            let file = state.catalog.get(&name).filter(|file| file.len() as u64 <= limit);
            file.cloned().ok_or(BackendError::Unavailable)
        })
    }

    fn log_known(&self) -> BResult<rokan_core::diag::Known> {
        let state = self.lock();
        state.ready()?;
        Ok(crate::diag::known(&state.connections))
    }

    fn connections(&self) -> BoxFuture<'_, BResult<Vec<ConnectionProfile>>> {
        self.run(method::CONNECTIONS, |state| {
            state.ready()?;
            Ok(state.connections.clone())
        })
    }

    fn connection(&self, id: Uuid) -> BoxFuture<'_, BResult<Option<ConnectionProfile>>> {
        self.run(method::CONNECTION, move |state| {
            state.ready()?;
            Ok(state.connections.iter().find(|profile| profile.id == id).cloned())
        })
    }

    fn save_connection(
        &self,
        id: Option<Uuid>,
        draft: ConnectionDraft,
        expected_version: Option<u64>,
        password: SecretChange,
        proxy_password: SecretChange,
    ) -> BoxFuture<'_, BResult<ConnectionProfile>> {
        self.check_secrets(
            method::SAVE_CONNECTION,
            [
                ("save_connection.password", Secret::value(&password)),
                ("save_connection.proxy_password", Secret::value(&proxy_password)),
            ],
        );
        let (password, proxy_password) = (Secret::of(&password), Secret::of(&proxy_password));
        let detail = format!(
            "{} password={} proxy_password={}",
            method::SAVE_CONNECTION,
            password.name(),
            proxy_password.name()
        );
        self.run_with(method::SAVE_CONNECTION, Some(detail), move |state| {
            state.save_connection(id, draft, expected_version, password, proxy_password)
        })
    }

    fn set_favorite(&self, ids: Vec<Uuid>, favorite: bool) -> BoxFuture<'_, BResult<()>> {
        self.run(method::SET_FAVORITE, move |state| {
            state.ready()?;
            let indices = ids.iter().map(|id| state.connection_index(*id)).collect::<BResult<Vec<_>>>()?;
            for index in indices {
                edited(&mut state.connections[index], |profile| profile.favorite = favorite);
            }
            Ok(())
        })
    }

    fn set_tags(&self, id: Uuid, tags: Vec<String>) -> BoxFuture<'_, BResult<()>> {
        self.run(method::SET_TAGS, move |state| {
            let index = state.connection_index(id)?;
            let tags = normalized_tags(tags).map_err(connection_error)?;
            edited(&mut state.connections[index], |profile| profile.tags = tags);
            Ok(())
        })
    }

    fn enable_shell_integration(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.run(method::ENABLE_SHELL_INTEGRATION, move |state| {
            let index = state.connection_index(id)?;
            edited(&mut state.connections[index], |profile| profile.options.shell_integration = true);
            Ok(())
        })
    }

    fn move_connections(&self, ids: Vec<Uuid>, group: Option<Uuid>) -> BoxFuture<'_, BResult<()>> {
        self.run(method::MOVE_CONNECTIONS, move |state| {
            state.ready()?;
            if let Some(group) = group {
                state.group_index(group)?;
            }
            let indices = ids.iter().map(|id| state.connection_index(*id)).collect::<BResult<Vec<_>>>()?;
            for index in indices {
                edited(&mut state.connections[index], |profile| profile.group = group);
            }
            Ok(())
        })
    }

    fn wants_agent_install(&self, id: Uuid, line: Line) -> BoxFuture<'_, BResult<bool>> {
        self.run(method::WANTS_AGENT_INSTALL, move |state| state.wants_agent_install(id, line))
    }

    fn take_agent_install(&self, id: Uuid, line: Line) -> BoxFuture<'_, BResult<bool>> {
        self.run(method::TAKE_AGENT_INSTALL, move |state| {
            let wanted = state.wants_agent_install(id, line)?;
            let index = state.connection_index(id)?;
            state.connections[index].options.install_agent &= !wanted;
            Ok(wanted)
        })
    }

    fn delete_connection(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.run(method::DELETE_CONNECTION, move |state| {
            let index = state.connection_index(id)?;
            let by: Vec<Uuid> = state
                .connections
                .iter()
                .filter(|profile| profile.jump.contains(&id))
                .map(|profile| profile.id)
                .collect();
            if !by.is_empty() {
                return Err(connection_error(ConnectionError::InUse { by }));
            }
            state.connections.remove(index);
            state.passwords.remove(&id);
            state.proxy_passwords.remove(&id);
            state.deployments.retain(|deployment| deployment.connection != id);
            state.forwards.retain(|forward| forward.draft.connection != id);
            state.recent.retain(|recent| recent.connection != id);
            state.bench_results.retain(|r| r.connection != id);
            state.host_info.remove(&id);
            for cost in &mut state.costs {
                cost.entry.hosts.retain(|host| *host != id);
            }
            Ok(())
        })
    }

    fn has_password(&self, id: Uuid) -> BoxFuture<'_, BResult<bool>> {
        self.run(method::HAS_PASSWORD, move |state| {
            state.unlocked()?;
            Ok(state.passwords.contains(&id))
        })
    }

    fn has_proxy_password(&self, id: Uuid) -> BoxFuture<'_, BResult<bool>> {
        self.run(method::HAS_PROXY_PASSWORD, move |state| {
            state.unlocked()?;
            Ok(state.proxy_passwords.contains(&id))
        })
    }

    fn touch_connection(&self, id: Uuid, at: i64) -> BoxFuture<'_, BResult<()>> {
        self.run(method::TOUCH_CONNECTION, move |state| {
            let index = state.connection_index(id)?;
            state.connections[index].last_used_at = Some(at);
            Ok(())
        })
    }

    fn groups(&self) -> BoxFuture<'_, BResult<Vec<Group>>> {
        self.run(method::GROUPS, |state| {
            state.ready()?;
            Ok(state.groups.clone())
        })
    }

    fn create_group(&self, parent: Option<Uuid>, name: String) -> BoxFuture<'_, BResult<Group>> {
        self.run(method::CREATE_GROUP, move |state| {
            state.ready()?;
            state.check_parent(parent)?;
            state.check_group_name(parent, &name, None)?;
            let group = Group {
                id: state.next_id(),
                parent,
                name,
                updated_at: NOW,
            };
            state.groups.push(group.clone());
            Ok(group)
        })
    }

    fn rename_group(&self, id: Uuid, name: String) -> BoxFuture<'_, BResult<Group>> {
        self.run(method::RENAME_GROUP, move |state| {
            let index = state.group_index(id)?;
            state.check_group_name(state.groups[index].parent, &name, Some(id))?;
            let group = &mut state.groups[index];
            group.name = name;
            group.updated_at = NOW;
            Ok(group.clone())
        })
    }

    fn delete_group(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.run(method::DELETE_GROUP, move |state| state.delete_group(id))
    }

    fn keys(&self) -> BoxFuture<'_, BResult<Vec<KeyInfo>>> {
        self.run(method::KEYS, |state| {
            state.ready()?;
            Ok(state.keys.clone())
        })
    }

    fn generate_key(&self, name: String) -> BoxFuture<'_, BResult<KeyInfo>> {
        self.run(method::GENERATE_KEY, move |state| {
            state.unlocked()?;
            Ok(state.add_key(name))
        })
    }

    fn import_key(&self, name: String, text: Zeroizing<String>, passphrase: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<KeyInfo>> {
        self.check_secrets(
            method::IMPORT_KEY,
            [
                ("import_key.text", Some(text.as_str())),
                ("import_key.passphrase", passphrase.as_deref().map(String::as_str)),
            ],
        );
        let detail = format!("{} text=set passphrase={}", method::IMPORT_KEY, present(passphrase.as_ref()));
        self.run_with(method::IMPORT_KEY, Some(detail), move |state| {
            state.unlocked()?;
            Ok(state.add_key(name))
        })
    }

    fn rename_key(&self, id: Uuid, name: String) -> BoxFuture<'_, BResult<KeyInfo>> {
        self.run(method::RENAME_KEY, move |state| {
            let index = state.key_index(id)?;
            if !(1..=64).contains(&name.chars().count()) || name.contains(char::is_control) {
                return Err(BackendError::Key(KeyError::InvalidName));
            }
            let key = &mut state.keys[index];
            key.name = name;
            key.updated_at = NOW;
            Ok(key.clone())
        })
    }

    fn delete_key(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.run(method::DELETE_KEY, move |state| {
            let index = state.key_index(id)?;
            if state.deploying.get(&id).is_some_and(|n| *n > 0) {
                return Err(BackendError::Key(KeyError::Deploying));
            }
            let by: Vec<Uuid> = state
                .connections
                .iter()
                .filter(|profile| profile.auth.contains(&AuthRef::Key(id)))
                .map(|profile| profile.id)
                .collect();
            if !by.is_empty() {
                return Err(BackendError::Key(KeyError::InUse { by }));
            }
            state.keys.remove(index);
            Ok(())
        })
    }

    fn deployments_for_key(&self, id: Uuid) -> BoxFuture<'_, BResult<Vec<Deployment>>> {
        self.run(method::DEPLOYMENTS_FOR_KEY, move |state| {
            state.ready()?;
            Ok(state.deployments.iter().filter(|deployment| deployment.key == id).cloned().collect())
        })
    }

    fn deployments_for_connection(&self, id: Uuid) -> BoxFuture<'_, BResult<Vec<Deployment>>> {
        self.run(method::DEPLOYMENTS_FOR_CONNECTION, move |state| {
            state.ready()?;
            Ok(state.deployments.iter().filter(|deployment| deployment.connection == id).cloned().collect())
        })
    }

    fn deployment_writes(&self) -> Vec<Uuid> {
        self.lock().writes.active()
    }

    fn deploy(&self, connection: Uuid, key: Uuid, request: DeployRequest) -> BoxFuture<'_, BResult<Deployment>> {
        let (call, ()) = self.claim(method::DEPLOY, None, |state| *state.deploying.entry(key).or_default() += 1);
        let deploying = Deploying { mock: self, key };
        let writing = match &request {
            DeployRequest::Resume { id, .. } => Some(self.lock().writes.start(*id)),
            _ => None,
        };
        let writes = !matches!(request, DeployRequest::Verify { .. });
        Box::pin(async move {
            let deployed = call
                .run(async move {
                    self.lock().unlocked()?;
                    if writes {
                        self.ask(connection).await?;
                    }
                    self.lock().deploy(connection, key, request)
                })
                .await;
            drop(writing);
            drop(deploying);
            deployed
        })
    }

    fn recheck(&self, connection: Uuid, deployment: Uuid, expected: Deployment) -> BoxFuture<'_, BResult<Deployment>> {
        let key = expected.key;
        let (call, ()) = self.claim(method::RECHECK, None, |state| *state.deploying.entry(key).or_default() += 1);
        let deploying = Deploying { mock: self, key };
        Box::pin(async move {
            let rechecked = call.run(async move { self.lock().recheck(connection, deployment, expected) }).await;
            drop(deploying);
            rechecked
        })
    }

    fn revoke(&self, connection: Uuid, deployment: Uuid, expected: Deployment, manual: bool) -> BoxFuture<'_, BResult<Deployment>> {
        let key = expected.key;
        let (call, deploying) = self.claim(method::REVOKE, Some(format!("{} manual={manual}", method::REVOKE)), |state| {
            let deploying = state.deploying.get(&key).is_some_and(|n| *n > 0);
            *state.deploying.entry(key).or_default() += 1;
            deploying
        });
        let guard = Deploying { mock: self, key };
        Box::pin(async move {
            let revoked = call
                .run(async move { self.lock().revoke(connection, deployment, expected, manual, deploying) })
                .await;
            drop(guard);
            revoked
        })
    }

    fn unlock_recovery(&self, words: Zeroizing<String>) -> BoxFuture<'_, BResult<RootKey>> {
        self.run(method::UNLOCK_RECOVERY, move |s| {
            s.ready()?;
            s.parse(&words)
        })
    }

    fn change_root(&self, access: RootAccess, new_root: RootKey, password: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<RootChangeOutcome>> {
        let mock = self.me.upgrade().unwrap();
        Box::pin(async move {
            let guard = access.commit().await;
            tokio::spawn(async move {
                let _guard = guard;
                access.check()?;
                let id = root_key_id(&new_root);
                let result = mock
                    .run(method::CHANGE_ROOT, move |s| {
                        s.unlocked()?;
                        s.check_password(password.as_ref())?;
                        s.root = *new_root.as_bytes();
                        Ok(())
                    })
                    .await;
                if matches!(result, Err(BackendError::Vault(VaultError::RootChangeInterrupted))) {
                    {
                        let mut state = mock.lock();
                        state.needs_restart = true;
                        for remote in state.remotes.values() {
                            remote.kill();
                        }
                    }
                    access.interrupted();
                }
                result?;
                Ok(access.switched(id).await)
            })
            .await
            .map_err(|_| BackendError::Unavailable)?
        })
    }

    fn test_connection(
        &self,
        prompt: Uuid,
        saved: Option<(Uuid, u64)>,
        draft: ConnectionDraft,
        password: SecretChange,
        proxy_password: SecretChange,
    ) -> BoxFuture<'_, BResult<TrialReport>> {
        let (password, proxy_password) = (Secret::of(&password).name(), Secret::of(&proxy_password).name());
        let detail = format!("{} password={password} proxy_password={proxy_password}", method::TEST_CONNECTION);
        let endpoint = Endpoint {
            host: draft.host.clone(),
            port: draft.port,
        };
        let (call, ()) = self.claim(method::TEST_CONNECTION, Some(detail), |state| {
            state.last_trial = Some(TrialCall {
                saved,
                draft,
                password,
                proxy_password,
            });
        });
        Box::pin(call.run(async move {
            let (step, trial) = {
                let mut state = self.lock();
                state.unlocked()?;
                (state.once.take(), state.next_trial.take())
            };
            match trial {
                None => {}
                Some(MockTrial::Pending) => std::future::pending().await,
                Some(MockTrial::Unreachable) => {
                    return Err(BackendError::Manager(ManagerError::Connect(ConnectError::Io {
                        hop: 0,
                        error: std::io::Error::from(std::io::ErrorKind::ConnectionRefused).to_string(),
                    })));
                }
                Some(MockTrial::KeyMismatch) => {
                    return Err(BackendError::Manager(ManagerError::HostKeyUnexpected { connection: prompt, endpoint }));
                }
            }
            self.prompt(prompt, step, Some((endpoint, 0))).await?;
            Ok(TrialReport {
                latency: Duration::from_millis(32),
                system: "Ubuntu 24.04 LTS".into(),
                fingerprint: ed25519(PRESENTED).fingerprint(HashAlg::Sha256).to_string(),
            })
        }))
    }

    fn trusted_host_keys(&self, endpoint: Endpoint) -> BoxFuture<'_, BResult<Vec<PublicKey>>> {
        self.run(method::TRUSTED_HOST_KEYS, move |state| {
            state.ready()?;
            Ok(state.trusted.get(&canonical(endpoint)?).cloned().unwrap_or_default())
        })
    }

    fn all_host_keys(&self) -> BoxFuture<'_, BResult<Vec<rokan_core::trust_store::TrustedHostKey>>> {
        self.run(method::ALL_HOST_KEYS, |state| {
            state.ready()?;
            Ok(state
                .trusted
                .iter()
                .flat_map(|(endpoint, keys)| {
                    keys.iter().map(|key| rokan_core::trust_store::TrustedHostKey {
                        endpoint: endpoint.clone(),
                        key: key.clone(),
                        added_at: NOW,
                    })
                })
                .collect())
        })
    }

    fn remove_host_key(&self, endpoint: Endpoint, key: PublicKey) -> BoxFuture<'_, BResult<()>> {
        self.run(method::REMOVE_HOST_KEY, move |state| {
            state.ready()?;
            if let Some(keys) = state.trusted.get_mut(&canonical(endpoint)?) {
                keys.retain(|stored| !same_key(stored, &key));
            }
            Ok(())
        })
    }

    fn resolve_host_key(
        &self,
        connection: Uuid,
        revision: u64,
        endpoint: Endpoint,
        key: PublicKey,
        seen: TrustKind,
        shown: Vec<String>,
    ) -> BoxFuture<'_, BResult<()>> {
        self.lock().host_key_calls.push(HostKeyCall {
            connection,
            revision,
            endpoint: endpoint.clone(),
            key: key.clone(),
            seen,
            shown: shown.clone(),
        });
        self.run(method::RESOLVE_HOST_KEY, move |state| {
            state.known_connection(connection)?;
            let profile = &state.connections[state.connection_index(connection)?];
            let host = Endpoint::parse_host(&endpoint.host).ok();
            if profile.revision != revision || profile.port != endpoint.port || host.as_ref() != Some(&profile.host) {
                return Err(profile_error(ConnectionError::RouteChanged));
            }
            let endpoint = endpoint_of(profile);
            let keys = state.trusted.entry(endpoint.clone()).or_default();
            let current = stored_trust(keys, &key);
            let fingerprint = |key: &PublicKey| key.fingerprint(HashAlg::Sha256).to_string();
            let allowed = match (&current, seen) {
                (TrustState::Unknown, TrustKind::Unknown | TrustKind::CertAuthorityOnly) => true,
                (TrustState::Mismatch { known }, TrustKind::Mismatch) => {
                    let old: HashSet<String> = known.iter().map(|k| fingerprint(&k.key)).collect();
                    old == shown.iter().cloned().collect()
                }
                _ => false,
            };
            if !allowed {
                return Err(BackendError::Manager(ManagerError::HostKey {
                    connection,
                    endpoint,
                    state: current,
                    fingerprint: fingerprint(&key),
                    key: Box::new(key),
                    revision,
                }));
            }
            if seen == TrustKind::Mismatch {
                keys.clear();
            }
            keys.push(key);
            Ok(())
        })
    }

    fn home(&self) -> PathBuf {
        PathBuf::from(HOME)
    }

    fn import_sources(&self) -> BoxFuture<'_, BResult<Vec<SourceProbe>>> {
        let home = self.home();
        self.run(method::IMPORT_SOURCES, move |state| {
            state.ready()?;
            let probe = |kind, path: Option<PathBuf>, exists| SourceProbe {
                kind,
                path,
                exists,
                count: None,
            };
            Ok(vec![
                SourceProbe {
                    count: Some(state.import_records.len() as u32),
                    ..probe(SourceKind::SshConfig, Some(home.join(".ssh/config")), true)
                },
                probe(SourceKind::FinalShell, Some(home.join(".finalshell")), false),
                probe(SourceKind::Csv, None, false),
                probe(SourceKind::Json, None, false),
            ])
        })
    }

    fn read_import(&self, source: ImportSource) -> BoxFuture<'_, BResult<Batch>> {
        self.run(method::READ_IMPORT, move |state| {
            state.ready()?;
            let source = match source {
                ImportSource::SshConfig { .. } => Source::SshConfig,
                ImportSource::FinalShell { .. } => Source::FinalShell,
                ImportSource::Csv { .. } => Source::Csv,
                ImportSource::Json { .. } => Source::Json,
            };
            Ok(Batch {
                source,
                records: state.import_records.clone(),
                skipped: state.skipped_rows(source),
            })
        })
    }

    fn preview_import(&self, batch: Arc<Batch>) -> BoxFuture<'_, BResult<ImportPreview>> {
        let (call, queued) = self.claim(method::PREVIEW_IMPORT, None, |state| state.previews.pop_front());
        self.finish(call, move |state| {
            state.ready()?;
            Ok(queued.unwrap_or_else(|| state.preview(&batch)))
        })
    }

    fn commit_import(&self, batch: Arc<Batch>, choices: ImportChoices) -> BoxFuture<'_, BResult<ImportReport>> {
        let first = choices.keys.iter().find_map(passphrase);
        {
            let mut state = self.lock();
            state.check_secret(method::COMMIT_IMPORT, first);
            for key in &choices.keys {
                state.check_secret(&format!("commit_import.passphrase.{}", key.path.display()), passphrase(key));
            }
        }
        let actions: Vec<String> = choices.actions.iter().map(|(index, action)| format!("{index}:{action:?}")).collect();
        let keys: Vec<String> = choices
            .keys
            .iter()
            .map(|key| {
                let vault = key.vault_key.map_or_else(|| "none".to_owned(), |id| id.to_string());
                let secret = present(passphrase(key));
                format!(
                    "{} {} vault={vault} import={} passphrase={secret}",
                    key.path.display(),
                    key.fingerprint,
                    key.import
                )
            })
            .collect();
        let detail = format!(
            "{} passphrase={} actions=[{}] keys=[{}]",
            method::COMMIT_IMPORT,
            present(first),
            actions.join(", "),
            keys.join("; ")
        );
        let (call, queued) = self.claim(method::COMMIT_IMPORT, Some(detail), |state| state.commits.pop_front());
        self.finish(call, move |state| {
            state.unlocked()?;
            queued.unwrap_or_else(|| state.import(&batch, choices))
        })
    }

    fn open_ssh_terminal(
        &self,
        connection: Uuid,
        session: Uuid,
        keep: Option<Keep>,
        startup_once: Option<String>,
        (terminal, outbound): (Arc<Terminal>, OutboundRx),
        events: SessionEvents,
    ) -> BoxFuture<'_, BResult<Box<dyn TerminalLink>>> {
        let events: Events = Arc::from(events);
        let kept = {
            let mut state = self.lock();
            state.sessions.push((session, events.clone()));
            let open = match keep {
                Some(Keep { attach: true, .. }) => Some(Open::Attach),
                Some(_) if state.connections.iter().any(|profile| profile.id == connection && profile.options.keep) => Some(Open::New),
                _ => None,
            };
            let kept = keep.zip(open).map(|(keep, open)| (keep.name, open));
            state.kept_opens.extend(kept);
            kept
        };
        let call = self.call(method::OPEN_SSH_TERMINAL, None);
        Box::pin(call.run(async move {
            let armed = {
                let mut state = self.lock();
                state.unlocked()?;
                state.known_connection(connection)?;
                state.armed.take().map(|(kind, source)| state.host_key_failure(connection, kind, source))
            };
            if let Some(failure) = armed {
                return Err(BackendError::Manager(failure));
            }
            self.ask(connection).await?;
            let kept = match kept {
                Some((name, open)) => {
                    let (keeping, there) = {
                        let mut state = self.lock();
                        let keeping = state.keeping.get(&connection).copied().unwrap_or(Keeping::On);
                        let table = state.kept.entry(connection).or_default();
                        let there = table.iter().any(|kept| kept.session == name);
                        if keeping == Keeping::On && open == Open::New && !there {
                            table.push(Kept {
                                session: name,
                                created: NOW as u64,
                                attached: 0,
                            });
                        }
                        (keeping, there)
                    };
                    let closed = || Err(BackendError::Manager(ManagerError::Channel(ChannelError::Closed)));
                    match (keeping, open) {
                        (Keeping::On, Open::Attach) if !there => {
                            events(SessionEvent::Exited(None));
                            return closed();
                        }
                        (Keeping::On, _) => true,
                        (reason, open) => {
                            events(SessionEvent::Keeping(reason));
                            if open == Open::Attach {
                                return closed();
                            }
                            false
                        }
                    }
                }
                None => false,
            };
            let me = self.me.clone();
            let redial: Redial = Box::new(move || {
                if let Some(mock) = me.upgrade() {
                    mock.redial(connection, session);
                }
            });
            let (link, line) = self.attach(Some((session, connection)), terminal, outbound, Some(redial), startup_once);
            if kept {
                events(SessionEvent::Keeping(Keeping::On));
            }
            if let Some(line) = line {
                events(SessionEvent::Bound(line));
            }
            let hook = self.lock().open_hook.clone();
            if let Some(hook) = hook {
                hook(session);
            }
            Ok(link)
        }))
    }

    fn open_local_terminal(
        &self,
        terminal: Arc<Terminal>,
        outbound: OutboundRx,
        _shell: crate::settings::LocalShell,
    ) -> BoxFuture<'_, BResult<Box<dyn TerminalLink>>> {
        let call = self.call(method::OPEN_LOCAL_TERMINAL, None);
        Box::pin(call.run(async move {
            self.lock().ready()?;
            if !cfg!(feature = "local-terminal") {
                return Err(BackendError::Unavailable);
            }
            Ok(self.attach(None, terminal, outbound, None, None).0)
        }))
    }

    fn host_output(&self, connection: Uuid, _: rokan_core::ssh::Route, script: String) -> BoxFuture<'_, BResult<Option<Vec<u8>>>> {
        self.run_with(method::HOST_OUTPUT, None, move |state| {
            state.ready()?;
            Ok(state.remote(connection).host_output(&script))
        })
    }

    fn run_command(
        &self,
        connection: Uuid,
        route: rokan_core::ssh::Route,
        command: String,
        capture: rokan_core::ssh::CommandCapture,
        stopped: tokio::sync::watch::Receiver<bool>,
    ) -> BoxFuture<'_, BResult<rokan_core::ssh::CommandEnd>> {
        use rokan_core::ssh::CommandEnd;
        Box::pin(async move {
            self.run(method::RUN_COMMAND, move |state| {
                state.ready()?;
                let lookup = |id| state.connections.iter().find(|p| p.id == id);
                let profile = lookup(connection).ok_or(BackendError::Unavailable)?;
                if crate::pins::route(profile, lookup) != route.0 {
                    return Err(profile_error(ConnectionError::RouteChanged));
                }
                Ok(())
            })
            .await?;
            if command == "sudo apt update" {
                if connection == SHOWCASE_HOSTS[2] {
                    capture.append(b"E: Could not get lock /var/lib/apt/lists/lock. It is held by process 2143 (apt-get)\nN: Another update is running.\nE: Unable to lock directory /var/lib/apt/lists/\nHit:1 https://deb.debian.org/debian InRelease\nHit:2 https://deb.debian.org/debian stable-updates InRelease\nReading package lists...\nWaiting for lock\nUpdate failed");
                    return Ok(CommandEnd::Exited(Some(100)));
                }
                if connection == SHOWCASE_HOSTS[4] {
                    capture.append(b"Reading package lists... 41%");
                    let mut stopped = stopped;
                    tokio::select! {
                        _ = stopped.wait_for(|stop| *stop) => return Ok(CommandEnd::Stopped),
                        _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => return Ok(CommandEnd::TimedOut),
                    }
                }
                capture.append(b"Hit:1 https://archive.ubuntu.com/ubuntu noble InRelease\nReading package lists... Done");
            } else {
                capture.append(b"OK");
            }
            Ok(CommandEnd::Exited(Some(0)))
        })
    }

    fn kept(&self, connection: Uuid) -> BoxFuture<'_, BResult<Option<Vec<Kept>>>> {
        self.run(method::KEPT, move |state| {
            state.unlocked()?;
            state.known_connection(connection)?;
            let keep = state.connections.iter().any(|profile| profile.id == connection && profile.options.keep);
            Ok(keep.then(|| state.kept.get(&connection).cloned().unwrap_or_default()))
        })
    }

    fn end_kept(&self, line: Line, name: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.run(method::END_KEPT, move |state| {
            state.ready()?;
            let connection = state
                .lines
                .iter()
                .find(|&(_, &l)| l == line)
                .and_then(|(route, _)| route.last().map(|&(id, _)| id));
            if let Some(kept) = connection.and_then(|connection| state.kept.get_mut(&connection)) {
                kept.retain(|kept| kept.session != name);
            }
            Ok(())
        })
    }

    fn forwards(&self) -> BoxFuture<'_, BResult<Vec<Forward>>> {
        self.run(method::FORWARDS, |state| {
            state.ready()?;
            Ok(state.forwards.clone())
        })
    }

    fn save_forward(&self, id: Option<Uuid>, draft: ForwardDraft) -> BoxFuture<'_, BResult<Forward>> {
        self.run(method::SAVE_FORWARD, move |state| {
            state.ready()?;
            let draft = validate(draft).map_err(connection_error)?;
            state.connection_index(draft.connection)?;
            let Some(id) = id else {
                let forward = Forward {
                    id: state.next_id(),
                    draft,
                    created_at: NOW,
                    updated_at: NOW,
                };
                state.forwards.push(forward.clone());
                return Ok(forward);
            };
            let forward = state
                .forwards
                .iter_mut()
                .find(|forward| forward.id == id)
                .ok_or(connection_error(ConnectionError::NotFound))?;
            forward.draft = draft;
            forward.updated_at = NOW;
            Ok(forward.clone())
        })
    }

    fn delete_forward(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.run(method::DELETE_FORWARD, move |state| {
            state.ready()?;
            let index = state
                .forwards
                .iter()
                .position(|forward| forward.id == id)
                .ok_or(connection_error(ConnectionError::NotFound))?;
            state.forwards.remove(index);
            Ok(())
        })
    }

    fn start_pin(&self, connection: Uuid, events: SessionEvents) -> BResult<Box<dyn PinLink>> {
        let event = {
            let mut state = self.lock();
            state.calls.push(method::START_PIN.into());
            *state.counts.entry(method::START_PIN).or_default() += 1;
            state.known_connection(connection)?;
            if let Some(error) = state.fail.remove(method::START_PIN) {
                return Err(error);
            }
            let failure = state.pin_failure(connection);
            #[cfg(test)]
            let failure = if std::mem::take(&mut state.pin_interaction) {
                Some(ManagerError::Connect(ConnectError::Auth {
                    hop: 0,
                    error: rokan_core::ssh::AuthError::InteractionRequired,
                }))
            } else {
                failure
            };
            failure.map_or_else(|| SessionEvent::Bound(state.line(connection)), SessionEvent::ReconnectFailed)
        };
        events(event);
        let link = Arc::new(MockPinLink {
            #[cfg(test)]
            stop_gate: Mutex::default(),
            #[cfg(test)]
            events,
            reconnects: AtomicU32::new(0),
            stops: AtomicU32::new(0),
        });
        #[cfg(test)]
        {
            let hook = {
                let mut state = self.lock();
                state.pin_links.push(link.clone());
                state.after_pin_start.take()
            };
            if let Some(hook) = hook {
                hook();
            }
        }
        Ok(Box::new(link))
    }

    fn start_forward(&self, forward: Forward, interactive: bool, events: SessionEvents) -> BoxFuture<'_, BResult<Box<dyn ForwardLink>>> {
        let call = self.call(method::START_FORWARD, Some(format!("{} interactive={interactive}", method::START_FORWARD)));
        Box::pin(call.run(async move {
            let draft = {
                let state = self.lock();
                state.unlocked()?;
                let draft = validate(forward.draft).map_err(profile_error)?;
                state.known_connection(draft.connection)?;
                draft
            };
            if interactive {
                self.ask(draft.connection).await?;
            }
            let link = Arc::new(MockForwardLink {
                forward: Forward { draft, ..forward },
                interactive,
                stops: AtomicU32::new(0),
                stats: Mutex::default(),
                channels: Mutex::default(),
                started: SystemTime::now(),
                events,
            });
            self.lock().forward_links.push(link.clone());
            let handle = ForwardHandle { link, mock: self.me.clone() };
            Ok(Box::new(handle) as Box<dyn ForwardLink>)
        }))
    }

    fn quick_commands(&self) -> BoxFuture<'_, BResult<Option<Vec<u8>>>> {
        self.run(method::QUICK_COMMANDS, |state| {
            state.unlocked()?;
            Ok(state.quick_commands.clone())
        })
    }

    fn save_quick_commands(&self, bytes: Vec<u8>) -> BoxFuture<'_, BResult<()>> {
        self.run(method::SAVE_QUICK_COMMANDS, move |state| {
            state.unlocked()?;
            state.quick_commands = Some(bytes);
            Ok(())
        })
    }

    fn commands(&self) -> BoxFuture<'_, BResult<Vec<Command>>> {
        self.run(method::COMMANDS, |state| {
            state.unlocked()?;
            Ok(state.commands.clone())
        })
    }

    fn record_command(&self, line: String) -> BoxFuture<'_, BResult<Vec<Command>>> {
        self.run(method::RECORD_COMMAND, move |state| {
            state.unlocked()?;
            state.commands.retain(|command| command.line != line);
            let id = state.next_id();
            state.commands.insert(0, Command { id, line });
            state.commands.truncate(COMMAND_LIMIT);
            Ok(state.commands.clone())
        })
    }

    fn delete_command(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.run(method::DELETE_COMMAND, move |state| {
            state.unlocked()?;
            state.commands.retain(|command| command.id != id);
            Ok(())
        })
    }

    fn clear_commands(&self) -> BoxFuture<'_, BResult<()>> {
        self.run(method::CLEAR_COMMANDS, |state| {
            state.unlocked()?;
            state.commands.clear();
            Ok(())
        })
    }

    fn costs(&self) -> BoxFuture<'_, BResult<Vec<Cost>>> {
        self.run(method::COSTS, |state| {
            state.unlocked()?;
            Ok(state.costs.clone())
        })
    }

    fn save_costs(&self, costs: Vec<(Option<Uuid>, CostEntry)>) -> BoxFuture<'_, BResult<Vec<Cost>>> {
        self.run(method::SAVE_COSTS, move |state| {
            state.unlocked()?;
            state.save_costs(costs)
        })
    }

    fn delete_cost(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.run(method::DELETE_COST, move |state| {
            state.unlocked()?;
            state.costs.retain(|cost| cost.id != id);
            Ok(())
        })
    }

    fn look_up_domain(&self, name: String) -> BoxFuture<'_, Result<domain::Found, domain::Fault>> {
        self.ask_registry(name)
    }

    fn exchange_rates(&self) -> BoxFuture<'_, BResult<Vec<u8>>> {
        self.finish(self.quiet(method::EXCHANGE_RATES), |state| state.exchange_rates())
    }

    fn recent_paths(&self) -> BoxFuture<'_, BResult<Vec<RecentPath>>> {
        self.run(method::RECENT_PATHS, |state| {
            state.unlocked()?;
            Ok(state.recent.clone())
        })
    }

    fn record_recent_paths(&self, connection: Uuid, used: Vec<(bool, String)>) -> BoxFuture<'_, BResult<Vec<RecentPath>>> {
        self.run(method::RECORD_RECENT_PATHS, move |state| {
            state.unlocked()?;
            if !state.connections.iter().any(|profile| profile.id == connection) {
                return Ok(state.recent.clone());
            }
            for (folder, path) in used {
                state.serial += 1;
                let at = state.recent.iter().position(|recent| recent.connection == connection && recent.path == path);
                let id = match at {
                    Some(at) => state.recent.remove(at).id,
                    None => state.next_id(),
                };
                let used_at = state.serial as i64;
                state.recent.insert(
                    0,
                    RecentPath {
                        id,
                        connection,
                        folder,
                        path,
                        used_at,
                    },
                );
            }
            let mut kept = 0;
            state.recent.retain(|recent| {
                recent.connection != connection || {
                    kept += 1;
                    kept <= RECENT_LIMIT
                }
            });
            Ok(state.recent.clone())
        })
    }

    fn delete_recent_path(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.run(method::DELETE_RECENT_PATH, move |state| {
            state.unlocked()?;
            state.recent.retain(|recent| recent.id != id);
            Ok(())
        })
    }

    fn open_files(&self, connection: Uuid, interactive: bool, route: Option<Route>) -> BoxFuture<'_, BResult<Arc<dyn FilesLink>>> {
        if route.is_some_and(|route| route.0 != [(connection, self.remote(connection).lock().revision)]) {
            return Box::pin(async { Err(profile_error(ConnectionError::RouteChanged)) });
        }
        self.run_with(
            method::OPEN_FILES,
            Some(format!("{} interactive={interactive}", method::OPEN_FILES)),
            move |state| {
                state.unlocked()?;
                state.known_connection(connection)?;
                let mock = self.me.upgrade().ok_or(BackendError::Unavailable)?;
                let remote = state.remote(connection);
                let (generation, revision) = {
                    let opened = remote.lock();
                    (opened.generation, opened.revision)
                };
                let route = Route(vec![(remote.connection, revision)]);
                Ok(Arc::new(MockFiles {
                    mock,
                    remote,
                    generation,
                    route,
                }) as Arc<dyn FilesLink>)
            },
        )
    }

    fn list_ahead(&self, route: Route, dir: String, link: bool) -> BoxFuture<'_, Option<Vec<Entry>>> {
        Box::pin(async move {
            let remote = self.remote(route.0.first()?.0);
            let generation = remote.lock().generation;
            let mock = self.me.upgrade()?;
            let files = MockFiles {
                mock,
                remote,
                generation,
                route,
            };
            if link && files.stat(dir.clone()).await.ok()?.kind != Kind::Dir {
                return None;
            }
            files.list(dir).await.ok()
        })
    }

    fn local_entry(&self, path: PathBuf) -> BoxFuture<'_, BResult<LocalEntry>> {
        self.run_with(method::LOCAL_ENTRY, Some(format!("{} {}", method::LOCAL_ENTRY, path.display())), move |state| {
            state.ready()?;
            state.locals.get(&path).cloned().ok_or_else(local_missing)
        })
    }

    fn local_tree(&self, root: PathBuf) -> BoxFuture<'_, BResult<Tree>> {
        self.run_with(method::LOCAL_TREE, Some(format!("{} {}", method::LOCAL_TREE, root.display())), move |state| {
            state.ready()?;
            state.local_trees.get(&root).cloned().ok_or_else(local_missing)
        })
    }

    fn make_local_dir(&self, path: PathBuf) -> BoxFuture<'_, BResult<()>> {
        self.run_with(
            method::MAKE_LOCAL_DIR,
            Some(format!("{} {}", method::MAKE_LOCAL_DIR, path.display())),
            move |state| {
                state.ready()?;
                if state.locals.get(&path).is_some_and(|entry| entry.kind != Kind::Dir || entry.link) {
                    return Err(file_error(FileError::Exists));
                }
                state.local_dirs.push(path);
                Ok(())
            },
        )
    }

    fn remove_local(&self, path: PathBuf) -> BoxFuture<'_, BResult<()>> {
        self.run_with(
            method::REMOVE_LOCAL,
            Some(format!("{} {}", method::REMOVE_LOCAL, path.display())),
            move |state| {
                state.ready()?;
                let dirs = state.local_dirs.len();
                state.local_dirs.retain(|dir| *dir != path);
                if state.locals.remove(&path).is_none() && state.local_dirs.len() == dirs {
                    return Err(local_missing());
                }
                state.local_removed.push(path);
                Ok(())
            },
        )
    }

    fn edits_dir(&self) -> PathBuf {
        PathBuf::from("/mock/edits")
    }

    fn start_transfer(&self, request: TransferRequest, interactive: bool, events: TransferEvents) -> Box<dyn TransferLink> {
        let direction = match request.direction {
            Direction::Upload => "up",
            Direction::Download => "down",
        };
        let detail = format!(
            "{} {direction} {} overwrite={} interactive={interactive}",
            method::START_TRANSFER,
            request.remote,
            request.overwrite
        );
        let transfer = Arc::new(MockTransfer {
            request,
            interactive,
            events,
            progress: Mutex::new(TransferProgress { moved: 0, total: 0 }),
            held: Mutex::default(),
            started: AtomicBool::new(false),
            published: AtomicBool::new(false),
            stops: Mutex::default(),
        });
        let mut state = self.lock();
        state.calls.push(detail);
        *state.counts.entry(method::START_TRANSFER).or_default() += 1;
        state.transfer_links.push(transfer.clone());
        Box::new(TransferHandle {
            transfer,
            mock: self.me.clone(),
        })
    }

    fn limit_transfers(&self, bytes_per_second: u64) {
        self.lock().transfer_limit = bytes_per_second;
    }

    fn cert_modified(&self, _line: Line, _id: String) -> BoxFuture<'_, Option<u64>> {
        Box::pin(async { None })
    }

    fn ssh_link(&self, connection: Uuid, _line: Line) -> BoxFuture<'_, Option<rokan_core::collect::manage::SshLink>> {
        let call = self.run_with("ssh_link", Some(format!("ssh_link {connection}")), move |state| {
            state.unlocked()?;
            let fixture = state.management.entry(connection).or_default();
            Ok(fixture.link.clone())
        });
        Box::pin(async move { call.await.unwrap_or(None) })
    }

    fn save_ssh_port(&self, connection: Uuid, _line: Line, port: u16) -> BoxFuture<'_, bool> {
        let call = self.run("save_ssh_port", move |state| {
            state.unlocked()?;
            let Some(profile) = state.connections.iter_mut().find(|p| p.id == connection) else {
                return Ok(false);
            };
            profile.port = port;
            profile.edit_version += 1;
            profile.revision += 1;
            Ok(true)
        });
        Box::pin(async move { call.await.unwrap_or(false) })
    }
    fn reachable(&self, connection: Uuid, _line: Line, _port: Option<u16>) -> BoxFuture<'_, bool> {
        let call = self.run_with("reachable", Some(format!("reachable {connection}")), move |state| {
            state.unlocked()?;
            let fixture = state.management.entry(connection).or_default();
            Ok(fixture.reachable.pop_front().unwrap_or(true))
        });
        Box::pin(async move { call.await.unwrap_or(false) })
    }

    fn manage(
        &self,
        connection: Uuid,
        _line: Line,
        request: rokan_core::collect::manage::ManageRequest,
        chunks: Option<tokio::sync::mpsc::Sender<Vec<u8>>>,
    ) -> BoxFuture<'_, Result<Vec<u8>, rokan_core::ssh::ManageFault>> {
        if super::plugins::is_plugin(&request) {
            return self.plugin_call(connection, request, chunks);
        }
        let name = request.encode().map(|req| req.name()).unwrap_or_default();
        let detail = Some(format!("{} {connection} {name}", method::MANAGE));
        use rokan_core::collect::manage::ManageRequest;
        if let ManageRequest::RouteTest { route } = request {
            let call = self.run_with(method::MANAGE, detail, |state| state.unlocked());
            return Box::pin(async move {
                use rokan_core::ssh::ManageFault;
                call.await.map_err(|_| ManageFault::Unavailable)?;
                let steps = self.add_route(Some(connection), route);
                super::route::play(steps, chunks.ok_or(ManageFault::Invalid)?, |update| {
                    update.map_or_else(|frame| frame, |update| super::manage::data(update).unwrap())
                })
                .await
            });
        }
        if matches!(
            request,
            ManageRequest::LatencyList { .. } | ManageRequest::LatencyHistory { .. } | ManageRequest::LatencySet { .. }
        ) {
            let detail = Some(format!("{} {connection} {name}", method::LATENCY_CALL));
            let call = self.run_with(method::LATENCY_CALL, detail, move |state| {
                state.unlocked()?;
                Ok(state.latencies.entry(connection).or_default().call(request))
            });
            return Box::pin(async move { super::manage::answer(call.await.map_err(|_| rokan_core::ssh::ManageFault::Unavailable)??) });
        }
        if let ManageRequest::JournalFollow { filter } = request {
            let call = self.run_with(method::MANAGE, detail, |state| state.unlocked());
            return Box::pin(async move {
                use rokan_core::ssh::ManageFault;
                call.await.map_err(|_| ManageFault::Unavailable)?;
                super::manage::follow_journal(filter, chunks.ok_or(ManageFault::Invalid)?).await
            });
        }
        if let ManageRequest::CertIssueView { id } = request {
            let mock = self.me.upgrade().unwrap();
            let owned = id.clone();
            let call = self.run_with(method::MANAGE, detail, move |state| {
                state.unlocked()?;
                let fixture = state.management.entry(connection).or_default();
                Ok(id.is_none_or(|id| id == fixture.issue_id).then(|| fixture.issue.subscribe()))
            });
            return Box::pin(async move {
                use rokan_core::collect::manage::{ManageError, ManageReply};
                use rokan_core::{collect::sites::IssueState, ssh::ManageFault};
                let chunks = chunks.ok_or(ManageFault::Invalid)?;
                let Some(mut rx) = call.await.map_err(|_| ManageFault::Unavailable)? else {
                    let body = ManageReply::<()>::Error(ManageError::NotFound).encode().map_err(|_| ManageFault::Invalid)?;
                    let _ = chunks.send(body).await;
                    return Ok(vec![]);
                };
                loop {
                    let state = rx.borrow_and_update().clone();
                    let active = matches!(state, IssueState::WaitingDns { .. } | IssueState::Running { .. });
                    let bytes = super::manage::data(state).map_err(|_| ManageFault::Invalid)?;
                    if chunks.send(bytes).await.is_err() || !active {
                        break;
                    }
                    if owned.is_some() && matches!(&*rx.borrow(), IssueState::Running { .. }) {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        let mut state = mock.lock();
                        let fixture = state.management.get_mut(&connection).ok_or(ManageFault::Unavailable)?;
                        if owned.as_ref() == Some(&fixture.issue_id)
                            && let Some(request) = fixture.waiting.take()
                        {
                            fixture.finish_issue(request).map_err(|_| ManageFault::Invalid)?;
                        }
                    }
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
                Ok(vec![])
            });
        }
        if matches!(request, ManageRequest::CertRenewView | ManageRequest::PackageView) {
            let call = self.run_with(method::MANAGE, detail, move |state| {
                state.unlocked()?;
                Ok(if matches!(request, ManageRequest::PackageView) {
                    state.installation(connection)
                } else {
                    state.management.entry(connection).or_default().renewal_view()
                })
            });
            return Box::pin(async move {
                use rokan_core::ssh::ManageFault;
                let chunks = chunks.ok_or(ManageFault::Invalid)?;
                for (when, body) in call.await.map_err(|_| ManageFault::Unavailable)?? {
                    if when > tokio::time::Instant::now() {
                        tokio::time::sleep_until(when).await;
                    }
                    if chunks.send(body).await.is_err() {
                        break;
                    }
                }
                Ok(Vec::new())
            });
        }
        let call = self.run_with(method::MANAGE, detail, move |state| {
            state.unlocked()?;
            Ok(state.reply(connection, request))
        });
        Box::pin(async move {
            let body = call.await.map_err(|_| rokan_core::ssh::ManageFault::Unavailable)??;
            if let Some(chunks) = chunks {
                if chunks.send(body).await.is_ok() {
                    chunks.closed().await;
                }
                Ok(Vec::new())
            } else {
                Ok(body)
            }
        })
    }

    fn addresses(&self, name: String) -> BoxFuture<'_, Vec<std::net::IpAddr>> {
        let call = self.run_with(method::ADDRESSES, Some(format!("{} {name}", method::ADDRESSES)), move |state| {
            Ok(state.names.get(&name).copied().into_iter().collect())
        });
        Box::pin(async move { call.await.unwrap_or_default() })
    }

    fn local_route(&self, request: RouteRequest, updates: tokio::sync::mpsc::Sender<RouteUpdate>) -> BoxFuture<'_, ()> {
        let steps = self.add_route(None, request);
        Box::pin(async move {
            let _ = super::route::play(steps, updates, Result::unwrap).await;
        })
    }

    fn bench_results(&self) -> BoxFuture<'_, BResult<Vec<rokan_core::vault::secrets::BenchResult>>> {
        Box::pin(async {
            let state = self.lock();
            state.unlocked()?;
            Ok(state.bench_results.clone())
        })
    }

    fn save_bench_result(&self, mut result: rokan_core::vault::secrets::BenchResult, endpoint: Option<Endpoint>) -> BoxFuture<'_, BResult<Option<i64>>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.unlocked()?;
            if !result.connection.is_nil()
                && !state
                    .connections
                    .iter()
                    .any(|c| c.id == result.connection && endpoint.as_ref().is_some_and(|e| c.host == e.host && c.port == e.port))
            {
                return Ok(None);
            }
            let id = state.bench_results.iter().map(|r| r.id).max().unwrap_or(0) + 1;
            result.id = id;
            state.bench_results.insert(0, result);
            Ok(Some(id))
        })
    }

    fn bench_start(&self, _line: Line, spec: rokan_bench::Spec) -> BoxFuture<'_, Result<Box<dyn crate::backend::BenchLink>, rokan_core::ssh::BenchFault>> {
        Box::pin(async move {
            self.run_with("bench_start", Some(format!("bench_start {}", spec.dir.display())), |_| Ok(()))
                .await
                .map_err(|_| rokan_core::ssh::BenchFault::Busy)?;
            Ok(Box::new(MockBench(spec.items, 0, self.me.upgrade().unwrap())) as Box<dyn crate::backend::BenchLink>)
        })
    }

    fn local_arm_cpu(&self) -> Option<rokan_host::ArmCpu> {
        Some(rokan_host::ArmCpu {
            version: "ARMv8.6",
            cores: Some((6, 6)),
        })
    }

    fn host_info(&self) -> BoxFuture<'_, BResult<crate::backend::HostInfo>> {
        Box::pin(async {
            let state = self.lock();
            state.unlocked()?;
            Ok(state.host_info.clone())
        })
    }

    fn save_host_info(&self, connection: Uuid, endpoint: Option<Endpoint>, info: Info) -> BoxFuture<'_, BResult<Option<i64>>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.unlocked()?;
            if !connection.is_nil()
                && !state
                    .connections
                    .iter()
                    .any(|c| c.id == connection && endpoint.as_ref().is_some_and(|e| c.host == e.host && c.port == e.port))
            {
                return Ok(None);
            }
            let at = (crate::monitor::now() / 1000) as i64;
            state.host_info.insert(connection, (info, at));
            Ok(Some(at))
        })
    }

    fn open_monitor(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Result<Arc<dyn MonitorLink>, MonitorError>> {
        let detail = Some(format!("{} {connection}", method::OPEN_MONITOR));
        let (call, endpoint) = self.claim(method::OPEN_MONITOR, detail, |state| {
            state.monitor_lines.push((connection, line));
            state.connections.iter().find(|c| c.id == connection).map(|c| Endpoint {
                host: c.host.clone(),
                port: c.port,
            })
        });
        let opening = self.finish(call, move |state| {
            state.ready()?;
            Ok(match state.monitor(connection).script {
                MockMonitor::Paused => Err(MonitorError::Paused),
                MockMonitor::Unsupported => Err(MonitorError::Unsupported),
                MockMonitor::Demo | MockMonitor::SlowDemo | MockMonitor::Script { .. } | MockMonitor::Steady(_) => {
                    let mock = self.me.upgrade().ok_or(BackendError::Unavailable)?;
                    Ok(Arc::new(MockMonitorLink { mock, connection, endpoint }) as Arc<dyn MonitorLink>)
                }
            })
        });
        Box::pin(async move { opening.await.map_err(MonitorError::Failed)? })
    }

    fn line_endpoint(&self, connection: Uuid, line: Line) -> Option<(String, Endpoint)> {
        let state = self.lock();
        state.servers.get(&line).cloned().or_else(|| Some(state.server(connection)))
    }

    fn line_windows(&self, connection: Uuid, _line: Line) -> bool {
        self.lock().windows.contains(&connection)
    }

    fn open_desktop(&self, connection: Uuid, _line: Line) -> BoxFuture<'_, Result<Box<dyn DesktopLink>, ManageFault>> {
        Box::pin(ready(Ok(self.desktop_link(connection))))
    }

    fn desktop_settings(&self, connection: Uuid, _line: Line) -> BoxFuture<'_, Result<DesktopSettings, ManageFault>> {
        self.desktop_call(method::DESKTOP_SETTINGS, connection, |_| ())
    }

    fn set_desktop_preview(&self, connection: Uuid, _line: Line, on: bool) -> BoxFuture<'_, Result<DesktopSettings, ManageFault>> {
        self.desktop_call(method::SET_DESKTOP_PREVIEW, connection, move |screen| screen.set_preview(on))
    }

    fn allow_desktop_use(&self, connection: Uuid, _line: Line, on: bool) -> BoxFuture<'_, Result<DesktopSettings, ManageFault>> {
        self.desktop_call(method::ALLOW_DESKTOP_USE, connection, move |screen| screen.allow(on))
    }

    fn agent_probe(&self, connection: Uuid, _line: Line) -> BoxFuture<'_, Result<Option<AgentInfo>, AgentFault>> {
        if self.lock().monitor(connection).agent.is_none() {
            return Box::pin(ready(Ok(None)));
        }
        self.agent_call(method::AGENT_PROBE, connection, |agent, _| agent.probe.clone())
    }

    fn agent_install(&self, connection: Uuid, _line: Line, target: AgentTarget, _password: Option<Zeroizing<String>>) -> BoxFuture<'_, Result<(), AgentFault>> {
        self.agent_call(method::AGENT_INSTALL, connection, move |agent, script| {
            if agent.install.is_ok() {
                if target.system != AgentSystem::Linux && matches!(script, MockMonitor::Unsupported) {
                    *script = MockMonitor::Demo;
                }
                if let Ok(Some(info)) = &mut agent.probe {
                    info.target = target;
                    info.installed = Installed::Running;
                    info.version = Some(rokan_core::collect::AGENT_VERSION.into());
                }
                agent.past.get_or_insert_with(demo_past);
            }
            agent.install
        })
    }

    fn agent_upgrade(&self, connection: Uuid, _line: Line, _target: AgentTarget) -> BoxFuture<'_, Result<(), AgentFault>> {
        self.agent_call(method::AGENT_UPGRADE, connection, |agent, _| {
            agent.upgrade?;
            if let Ok(Some(info)) = &mut agent.probe {
                info.installed = Installed::Running;
                info.version = Some(rokan_core::collect::AGENT_VERSION.into());
            }
            Ok(())
        })
    }

    fn agent_uninstall(&self, connection: Uuid, _line: Line, _password: Option<Zeroizing<String>>) -> BoxFuture<'_, Result<(), AgentFault>> {
        Box::pin(async move {
            self.agent_call(method::AGENT_ROOT_CHECK, connection, |agent, _| agent.root_check).await?;
            self.agent_call(method::AGENT_UNINSTALL, connection, |agent, script| {
                if agent.uninstall.is_ok()
                    && let Ok(Some(info)) = &mut agent.probe
                {
                    if info.target.system != AgentSystem::Linux {
                        *script = MockMonitor::Unsupported;
                    }
                    info.installed = Installed::Absent;
                    info.version = None;
                }
                agent.uninstall
            })
            .await
        })
    }

    fn has_windows_agent(&self) -> bool {
        !self.lock().without_windows_agent
    }

    fn openssh_source(&self, connection: Uuid, _line: Line) -> BoxFuture<'_, Option<OpensshSource>> {
        Box::pin(ready(self.lock().openssh.get(&connection).copied()))
    }

    fn remove_openssh(&self, connection: Uuid, _line: Line) -> BoxFuture<'_, BResult<OpensshRemoval>> {
        self.run_with(method::REMOVE_OPENSSH, Some(format!("{} {connection}", method::REMOVE_OPENSSH)), move |state| {
            state.unlocked()?;
            Ok(state.openssh_removals.get(&connection).copied().unwrap_or(OpensshRemoval::Removed))
        })
    }

    fn upload(&self, connection: Uuid, _line: Line, bytes: Arc<[u8]>) -> BoxFuture<'_, Result<Upload, AgentFault>> {
        Box::pin(async move {
            self.agent_call(method::UPLOAD, connection, |_, _| Ok(())).await?;
            let mut state = self.lock();
            let token = state.next_id().as_u64_pair().1.to_be_bytes();
            let path = format!("/home/mock/.rokan-plugin.new.{}", hex::encode(token));
            let upload = Upload { path, token };
            state.uploads.push((connection, upload.clone(), bytes));
            Ok(upload)
        })
    }

    fn remove_upload(&self, connection: Uuid, _line: Line, upload: Upload) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if self.agent_call(method::REMOVE_UPLOAD, connection, |_, _| Ok(())).await.is_ok() {
                self.lock().uploads.retain(|(on, held, _)| (*on, held) != (connection, &upload));
            }
        })
    }
}
