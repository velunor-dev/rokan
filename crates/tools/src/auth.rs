//! Check the tier, the arguments and the grants of secrets before the lock. A connection is
//! resolved within the key's scope only while unlocked, and values are read last. Missing and
//! ungranted names have the same result. A refused desktop tool still looks up its host, for the record.
//! Arguments are checked against the schema an AI is shown. An array with a pattern holds names of secrets.

use std::sync::{Arc, Mutex};

use rokan_core::access::{AccessKey, DesktopTier, Tier};
use rokan_core::vault::open::Vault;
use rokan_tools_proto::{
    DesktopLevel,
    ErrorCode::*,
    ToolError, ToolInfo,
    ToolName::{self, *},
    tools,
};
use serde_json::Value;
use tokio::task::spawn_blocking;
use uuid::Uuid;

use crate::jobs::{self, Jobs};
use crate::resolve::{Target, resolve};
use crate::{error, run};

pub fn allowed(key: &AccessKey, info: &ToolInfo) -> bool {
    let desktop = match info.desktop {
        None => true,
        Some(DesktopLevel::View) => key.desktop != DesktopTier::None,
        Some(DesktopLevel::Control) => key.desktop == DesktopTier::Control,
    };
    desktop && (key.tier == Tier::Full || info.tier == rokan_tools_proto::Tier::ReadOnly)
}

/// Returns once the key does not reach the host, also while the vault is locked.
pub async fn out_of_reach(vault: Arc<Mutex<Vault>>, key: Uuid, host: Uuid) {
    loop {
        let vault = vault.clone();
        let looked = spawn_blocking(move || {
            let vault = vault.lock().unwrap();
            let keys = vault.list_access_keys().unwrap_or_default();
            let reaches = keys.iter().any(|known| known.id == key && covers(&vault, known, host));
            (reaches, vault.reach_changes())
        });
        let Ok((true, mut changes)) = looked.await else { return };
        let _ = changes.changed().await;
    }
}

fn covers(vault: &Vault, key: &AccessKey, host: Uuid) -> bool {
    vault.key_covers(key, host) && !vault.paused(key.id, host)
}

pub fn parameters(tool: ToolName, args: &mut Value) -> Result<&'static ToolInfo, ToolError> {
    let info = tools().iter().find(|info| info.name == tool).ok_or_else(|| error(Internal))?;
    if let Some(fields) = args.as_object_mut() {
        let properties = info.params_schema["properties"].as_object().ok_or_else(|| error(Internal))?;
        for (name, rule) in properties {
            if let Some(default) = rule.get("default") {
                fields.entry(name).or_insert_with(|| default.clone());
            }
        }
    }
    Ok(info)
}

pub fn authorize(
    vault: &Vault,
    key: &AccessKey,
    info: &ToolInfo,
    args: &Value,
    connection: &mut Option<Uuid>,
    (jobs, locked): (&Jobs, bool),
) -> Result<(Target, Vec<Uuid>), ToolError> {
    if !allowed(key, info) {
        if info.desktop.is_none() {
            return Err(error(Denied));
        }
        if !locked && !vault.is_locked() {
            let _ = resolve(vault, key, args["connection"].as_str(), connection);
        }
        return Err(error(DesktopDenied));
    }
    if !fits(&info.params_schema, args) {
        return Err(error(InvalidArguments));
    }
    let mut ids = Vec::new();
    if matches!(info.name, Secrets | SecretEnv) || args.get("secrets").is_some() {
        let grants = vault.key_secrets(key.id).map_err(|_| error(Internal))?;
        let mut available = vault.list_platform_secrets().map_err(|_| error(Internal))?;
        available.retain(|secret| grants.contains(&secret.id));
        if info.name == Secrets {
            return Ok((Target::Local(run::secrets(available)), ids));
        }
        let field = if info.name == SecretEnv { "names" } else { "secrets" };
        for name in args[field].as_array().ok_or_else(|| error(InvalidArguments))? {
            let secret = available.iter().find(|s| name == &s.name).ok_or_else(|| error(Denied))?;
            ids.push(secret.id);
        }
    }
    if locked || vault.is_locked() {
        return Err(error(Locked));
    }
    let target = match info.name {
        SecretEnv => Target::SecretEnv,
        Job => {
            let mut jobs = jobs.of(key.id);
            jobs.retain(|job| covers(vault, key, job.host));
            match args["job"].as_str() {
                Some(id) => {
                    let job = jobs::pick(&jobs, id)?;
                    *connection = Some(job.host);
                    Target::Job(job)
                }
                None if args["stop"] == true => return Err(error(InvalidArguments)),
                None => Target::Local(jobs::listed(&jobs)),
            }
        }
        _ => resolve(vault, key, args["connection"].as_str(), connection)?,
    };
    Ok((target, ids))
}

fn fits(schema: &Value, args: &Value) -> bool {
    let (Some(fields), Some(properties)) = (args.as_object(), schema["properties"].as_object()) else {
        return false;
    };
    let given = |name: &Value| name.as_str().is_some_and(|name| fields.contains_key(name));
    schema["required"].as_array().is_some_and(|names| names.iter().all(given))
        && fields.iter().all(|(name, value)| {
            properties
                .get(name)
                .is_some_and(|rule| name == "content" && value.is_string() || valid(rule, value))
        })
}

fn valid(rule: &Value, value: &Value) -> bool {
    let within = |size: usize, least: &str, most: &str| {
        rule[least].as_u64().is_none_or(|least| size as u64 >= least) && rule[most].as_u64().is_none_or(|most| size as u64 <= most)
    };
    match rule["type"].as_str() {
        Some("string") => value.as_str().is_some_and(|text| {
            (rule["minLength"] == 0 || !text.is_empty())
                && !text.contains('\0')
                && within(text.chars().count(), "minLength", "maxLength")
                && rule["enum"].as_array().is_none_or(|choices| choices.contains(value))
                && (rule["pattern"].is_null() || rokan_core::platform_secrets::valid_name(text))
        }),
        Some("integer") => value
            .as_i64()
            .is_some_and(|n| rule["minimum"].as_i64().is_none_or(|min| n >= min) && rule["maximum"].as_i64().is_none_or(|max| n <= max)),
        Some("boolean") => value.is_boolean(),
        Some("array") => value
            .as_array()
            .is_some_and(|items| within(items.len(), "minItems", "maxItems") && items.iter().all(|item| valid(&rule["items"], item))),
        Some("object") => fits(rule, value),
        _ => false,
    }
}
