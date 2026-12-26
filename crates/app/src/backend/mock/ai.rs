//! AI fixtures share the scenario's connection and group IDs. No mock action binds a
//! port, writes a file or keeps the cleartext returned on creation. Calls use the current
//! day so the history shows both clock times and the previous calendar day.
//!
//! A `DesktopCall` is how long ago, whether by the key that may view desktops, the host, the tool,
//! what came of it, its error, the milliseconds and what the record keeps.

use super::*;
use crate::backend::ServerStatus;
use rokan_core::{
    access::{AccessKey, DesktopTier, Pause, Scope, Tier},
    audit::{CallResult, CallRow},
};

#[derive(Default)]
pub(super) struct Ai {
    pub servers: ServerStatus,
    pub keys: Vec<AccessKey>,
    pub secrets: Vec<(rokan_core::platform_secrets::PlatformSecret, crate::backend::SecretValues)>,
    pub grants: HashMap<Uuid, Vec<Uuid>>,
    pub calls: Vec<CallRow>,
    pub args: HashMap<Uuid, &'static str>,
    pub pauses: Vec<Pause>,
    pub skills: HashSet<PathBuf>,
}

impl State {
    pub(super) fn populate_ai(&mut self) {
        let Some(first) = self.connections.first().map(|p| p.id) else { return };
        let connections: Vec<_> = self.connections.iter().take(3).map(|p| p.id).collect();
        let now = jiff::Timestamp::now().as_second();
        for (i, name) in ["Claude Code", "Status checks", "Codex", "Old workstation"].into_iter().enumerate() {
            let scope = match (i, self.groups.first()) {
                (2, Some(g)) => Scope::Groups(vec![g.id]),
                _ => Scope::Connections(connections.clone()),
            };
            let key = AccessKey {
                id: self.next_id(),
                name: name.into(),
                prefix: ["Q7m2Xa9c", "J4s8Ld3p", "t6Ke5wN9", "a8Hz4Mk2"][i].into(),
                tier: if i == 1 { Tier::ReadOnly } else { Tier::Full },
                desktop: DesktopTier::None,
                scope,
                created_at: now - 86400,
                expires_at: (i == 3).then_some(now - 3600),
                revoked_at: None,
                last_used_at: (i < 3).then_some(now - 60 * i as i64),
                paused: false,
                max_concurrent: 4,
            };
            self.ai.keys.push(key);
        }
        self.populate_secrets();
        self.ai.pauses.push(Pause {
            key_id: self.ai.keys[0].id,
            connection_id: first,
            since: now - 300,
        });
        for n in 0..15 {
            let denied = n % 4 == 1;
            let tool = if denied {
                "exec"
            } else {
                ["cat", "stats", "hosts", "containers", "services", "put"][n % 6]
            };
            let row = CallRow {
                id: self.next_id(),
                at: now - if n == 14 { 86400 } else { 60 * n as i64 },
                key_id: Some(self.ai.keys[if denied { 1 } else { 0 }].id),
                connection_id: (!denied && tool != "hosts").then_some(connections[n % connections.len()]),
                tool: tool.into(),
                result: if denied { CallResult::Denied } else { CallResult::Completed },
                error: denied.then(|| "denied".into()),
                exit_code: None,
                duration_ms: if denied { 1 } else { 400 },
                out_bytes: if denied || tool == "put" { 0 } else { 1843 },
            };
            self.ai.calls.push(row);
        }
    }
}

#[cfg(feature = "mock")]
type DesktopCall = (i64, bool, &'static str, &'static str, CallResult, &'static str, u64, &'static str);

#[cfg(feature = "mock")]
const DESKTOP_CALLS: [DesktopCall; 8] = [
    (
        0,
        true,
        "office-pc",
        "type",
        CallResult::Cancelled,
        "person_active",
        100,
        r#"{"app":"excel.exe","chars":12}"#,
    ),
    (
        2,
        true,
        "office-pc",
        "click",
        CallResult::Completed,
        "",
        100,
        r#"{"app":"excel.exe","role":"button"}"#,
    ),
    (
        4,
        true,
        "office-pc",
        "elements",
        CallResult::Completed,
        "",
        600,
        r#"{"app":"excel.exe","elements":214}"#,
    ),
    (7, true, "office-pc", "screenshot", CallResult::Completed, "", 100, r#"{"area":"screen"}"#),
    (
        21,
        true,
        "home-pc",
        "screenshot",
        CallResult::Failed,
        "screen_locked",
        100,
        r#"{"area":"screen"}"#,
    ),
    (
        32,
        true,
        "office-pc",
        "click",
        CallResult::Failed,
        "admin_window",
        100,
        r#"{"app":"taskmgr.exe"}"#,
    ),
    (
        219,
        false,
        "office-pc",
        "screenshot",
        CallResult::Denied,
        "desktop_denied",
        1,
        r#"{"area":"screen"}"#,
    ),
    (472, true, "render-01", "windows", CallResult::Denied, "desktop_off", 1, "{}"),
];

#[cfg(feature = "mock")]
impl MockBackend {
    pub(super) fn set_desktop_calls(&self) -> Option<Uuid> {
        let mut state = self.lock();
        let hosts: HashMap<_, _> = state.connections.iter().map(|p| (p.name.clone(), p.id)).collect();
        let office = state.connections.iter().find(|p| p.name == "office-pc")?.group?;
        let reader = state.ai.keys.iter().find(|key| key.tier == Tier::ReadOnly)?.id;
        let now = jiff::Timestamp::now().as_second();
        let key = AccessKey {
            id: state.next_id(),
            name: "Desktop assistant".into(),
            prefix: "D5n7Wq2z".into(),
            tier: Tier::Full,
            desktop: DesktopTier::View,
            scope: Scope::Groups(vec![office]),
            created_at: now - 86400,
            expires_at: Some(now + 30 * 86400),
            revoked_at: None,
            last_used_at: Some(now),
            paused: false,
            max_concurrent: 4,
        };
        let id = key.id;
        state.ai.keys.push(key);
        state.ai.calls.clear();
        for (ago, viewer, host, tool, result, error, duration_ms, args) in DESKTOP_CALLS {
            let row = CallRow {
                id: state.next_id(),
                at: now - ago,
                key_id: Some(if viewer { id } else { reader }),
                connection_id: Some(*hosts.get(host)?),
                tool: tool.into(),
                result,
                error: (!error.is_empty()).then(|| error.into()),
                exit_code: None,
                duration_ms,
                out_bytes: if (tool, result) == ("screenshot", CallResult::Completed) {
                    318 << 10
                } else {
                    0
                },
            };
            state.ai.args.insert(row.id, args);
            state.ai.calls.push(row);
        }
        Some(id)
    }
}
