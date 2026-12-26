//! Scope is evaluated before exposing matches, including candidates in ambiguity errors.
//! Pin transport revisions from the same vault snapshot as the pause check.

use std::sync::Arc;

use rokan_core::access::AccessKey;
use rokan_core::ssh::Route;
use rokan_core::vault::open::Vault;
use rokan_tools_proto::{Candidate, ErrorCode::*, ToolError};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::error;
use crate::jobs::Job;

pub enum Target {
    Local(Value),
    SecretEnv,
    Job(Arc<Job>),
    Remote(Uuid, Route),
}

fn system(os: Option<&str>) -> &'static str {
    match os.unwrap_or_default() {
        "" => "unknown",
        os if os.starts_with("Windows") => "windows",
        os if os.starts_with("macOS") => "macos",
        _ => "linux",
    }
}

pub fn resolve(vault: &Vault, key: &AccessKey, name: Option<&str>, connection: &mut Option<Uuid>) -> Result<Target, ToolError> {
    let profiles = vault.list_connections().map_err(|_| error(Internal))?;
    let Some(name) = name else {
        let hosts = profiles
            .iter()
            .filter(|p| vault.key_covers(key, p.id) && !vault.paused(key.id, p.id))
            .map(|p| {
                let system = system(vault.host_os(p.id).map_err(|_| error(Internal))?.as_deref());
                Ok(json!({"id":p.id,"name":p.name,"host":p.host,"user":p.user,"group":p.group,"system":system}))
            })
            .collect::<Result<_, ToolError>>()?;
        return Ok(Target::Local(Value::Array(hosts)));
    };
    let id = Uuid::parse_str(name).ok().filter(|id| vault.key_covers(key, *id));
    let mut paused = None;
    let matches: Vec<_> = profiles
        .iter()
        .filter(|p| id.map_or_else(|| p.name == name && vault.key_covers(key, p.id), |id| p.id == id))
        .filter(|p| {
            if vault.paused(key.id, p.id) {
                paused = Some(p.id);
                return false;
            }
            true
        })
        .collect();
    let target = match matches.as_slice() {
        [] if paused.is_some() => {
            *connection = paused;
            return Err(error(Denied));
        }
        [] => return Err(error(UnknownConnection)),
        [only] => *only,
        _ => {
            return Err(ToolError {
                candidates: matches
                    .iter()
                    .map(|p| Candidate {
                        id: p.id.to_string(),
                        name: p.name.clone(),
                    })
                    .collect(),
                ..error(AmbiguousConnection)
            });
        }
    };
    *connection = Some(target.id);
    let mut route = Vec::new();
    for jump in &target.jump {
        let hop = profiles.iter().find(|p| p.id == *jump).ok_or_else(|| error(UnknownConnection))?;
        route.push((hop.id, hop.revision));
    }
    route.push((target.id, target.revision));
    Ok(Target::Remote(target.id, Route(route)))
}
