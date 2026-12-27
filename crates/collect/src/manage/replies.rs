//! An agent of the same protocol may be newer than the app and send more than it knows, so every reply must decode
//! with an unknown field in any of its objects. The table has a row for every request, which the test compares with
//! the requests there are, and a sample with every object that the reply can hold.
//!
//! The last column names the objects that refuse one. They are the types that requests carry too, where an agent must
//! not overlook what it was asked for, and the objects that only hold the name of an enum variant. A new field in a
//! type of the first kind is an incompatible change.

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::*;
use crate::desktop::{DesktopSettings, PictureReply, UseReply};
use crate::latency::{LatencyHistory, LatencyState};
use crate::plugins::{InstalledPlugin, PluginActionReply, PluginChunk, PluginOptions, PluginRows, PluginStarted};
use crate::route::RouteUpdate;
use crate::sites::{CertStored, IncludeResult, InstallChunk, IssueState, SiteApplied, SiteDetail, SiteFile, SiteOverview};
use crate::stats::{SiteStats, StatsError};
use crate::tunnel::{TunnelOffer, TunnelState};

const KEY: &str = "MCowBQYDK2VwAyEABwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
const WIREGUARD: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";

fn objects(value: &Value, at: String, found: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            fields.iter().for_each(|(name, value)| objects(value, format!("{at}/{name}"), found));
            found.push(at);
        }
        Value::Array(rows) => rows.iter().enumerate().for_each(|(row, value)| objects(value, format!("{at}/{row}"), found)),
        _ => {}
    }
}

fn refusing(sample: &Value, decodes: impl Fn(&Value) -> bool) -> Vec<String> {
    assert!(decodes(sample), "{sample}");
    let mut found = vec![];
    objects(sample, String::new(), &mut found);
    found.retain(|at| {
        let mut newer = sample.clone();
        newer.pointer_mut(at).unwrap()["later"] = "x".into();
        !decodes(&newer)
    });
    found.sort();
    found
}

fn reply<T: DeserializeOwned>(requests: &[&'static str], data: Value, closed: &[&str]) -> Vec<&'static str> {
    let sample = json!({"data": data, "truncated": false});
    let refusing = refusing(&sample, |body| {
        let body = serde_json::to_vec(body).unwrap();
        matches!(ManageReply::<T>::decode(&body), Ok(ManageReply::Data { .. }))
    });
    let closed: Vec<_> = closed.iter().map(|at| format!("/data{at}")).collect();
    assert_eq!(refusing, closed, "{requests:?}");
    requests.to_vec()
}

#[test]
fn replies_may_gain_fields() {
    let entry = json!({"timestamp": 1, "priority": 6, "identifier": "sshd", "pid": 7, "message": "m"});
    let service = json!({"scope": "system", "unit": "a.service", "active": "active", "sub": "running", "unit_file_state": "enabled", "description": "A"});
    let task = json!({"line": 0, "expression": "@daily", "user": null, "command": "a", "comment": "", "next_runs": [1], "state": "enabled"});
    let rule =
        json!({"direction": "in", "action": "allow", "ports": [{"from": 22, "to": 22}], "protocol": "tcp", "source": null, "label": null, "comment": null});
    let ping = json!({"firewall": {"change": {"ping": {"block": true}}}});
    let pending = json!({"id": "1", "seconds": 60, "change": ping});
    let issued = json!({
        "validation": "dns", "staging_account": false, "auto_renew": true, "next_attempt": 2,
        "last_attempt": {"at": 1, "ok": false, "reason": {"rate_limited": {"next": 2}}}
    });
    let applied = json!({
        "added_self": null, "ban_pending": true, "ban_error": {"error": "rejected", "output": "o"}, "outcome": {"saved_invalid": {"output": "o"}}, "revision": 2
    });
    let peer = json!({
        "key": KEY, "host": null, "name": "a", "dial": null, "kind": {"direct": {"transport": "tcp"}}, "opened": {"source": null},
        "rules": [{"id": 1, "protocol": "tcp", "side": {"exit": {"address": null, "port": 80}}, "opened": false, "service": {"address": null, "port": 80, "name": null, "unit": null}}]
    });
    let traffic = json!({"received": 1, "sent": 1});
    let status = json!({
        "key": KEY, "link": "up", "down": null, "handshake": 1, "rtt": 1, "traffic": traffic,
        "rules": [{"id": 1, "active": 1, "refused": 0, "received": 1, "sent": 1, "fault": null}]
    });
    let release =
        json!({"version": "1.0.0", "source": "file", "sha256": "a", "manifest": "{}", "files": {"server.js": "b"}, "scripts_ok": true, "source_version": null});
    let failure = json!({"step": "install", "cause": {"cause": "script", "kind": "fail", "message": "m"}});
    let counts = json!([{"key": {"value": {"text": "/"}}, "count": 1, "bytes": 1}]);
    let covered = [
        reply::<()>(
            &[
                "manage.service_action",
                "manage.cron_save",
                "manage.cron_rollback",
                "manage.timer_action",
                "manage.guarded_confirm",
                "manage.cert_issue_continue",
                "manage.cert_renew",
                "manage.site_stats_settings_save",
                "manage.site_restore",
                "manage.cert_delete",
                "manage.package",
                "manage.security_unban",
                "manage.selinux_allow",
                "manage.plugin_cancel",
                "manage.heartbeat",
            ],
            json!(null),
            &[],
        ),
        reply::<Vec<Service>>(&["manage.service_list"], json!([service]), &[]),
        reply::<ServiceDetail>(
            &["manage.service_detail"],
            json!({
                "service": service, "main_pid": 1, "command": "a", "started": "s", "memory": 1, "fragment_path": "/a",
                "recent": [entry], "recent_error": {"error": "unavailable", "reason": "r"}
            }),
            &[],
        ),
        reply::<CronList>(
            &["manage.cron_list"],
            json!({
                "groups": [{"source": "user", "entries": [task], "error": {"error": "timeout"}}],
                "timers": [{
                    "scope": "system", "error": {"error": "user_unavailable"},
                    "timers": [{"unit": "a.timer", "service": "a.service", "expression": "daily", "next": null, "last_result": "success", "state": "enabled"}]
                }]
            }),
            &[],
        ),
        reply::<Vec<u64>>(&["manage.cron_preview"], json!([1]), &[]),
        reply::<CronTable>(
            &["manage.cron_read"],
            json!({"source": {"file": "a"}, "content": "", "digest": "d", "entries": [task]}),
            &["/source"],
        ),
        reply::<Vec<CronBackup>>(&["manage.cron_backups"], json!([{"id": "a", "time": 1, "added": 1, "removed": 1}]), &[]),
        reply::<JournalPage>(
            &["manage.journal_query", "manage.journal_follow"],
            json!({"entries": [entry], "cursor": "c"}),
            &[],
        ),
        reply::<Vec<LogFile>>(
            &["manage.log_list"],
            json!([{"path": "a", "size": 1, "modified": 1, "readable": true, "compressed": false}]),
            &[],
        ),
        reply::<LogRange>(
            &["manage.log_read", "manage.log_follow"],
            json!({"identity": "i", "offset": 1, "bytes": [1]}),
            &[],
        ),
        reply::<Vec<String>>(&["manage.log_search"], json!(["a"]), &[]),
        reply::<FirewallState>(
            &["manage.firewall_state"],
            json!({
                "installer": "apt", "kind": "ufw", "version": "1", "enabled": true, "incoming": "deny", "outgoing": "allow", "zone": null, "other_zones": [],
                "forwards": [{"protocol": "tcp", "port": 80, "source": null, "to_address": null, "to_port": 80}], "ping_blocked": false, "outbound": true,
                "entries": [{"rule": {"rule": rule, "listener": null, "current": false, "sole": false}}, {"raw": {"text": "t"}}],
                "notes": [], "docker": false, "pending": pending, "last": {"id": "1", "at": 1, "change": ping, "kind": {"revert_failed": {"message": "m"}}}
            }),
            &[
                "/entries/0",
                "/entries/0/rule/rule",
                "/entries/0/rule/rule/ports/0",
                "/entries/1",
                "/forwards/0",
                "/last/change",
                "/last/change/firewall",
                "/last/change/firewall/change",
                "/last/change/firewall/change/ping",
                "/last/kind",
                "/pending/change",
                "/pending/change/firewall",
                "/pending/change/firewall/change",
                "/pending/change/firewall/change/ping",
            ],
        ),
        reply::<PendingChange>(
            &["manage.guarded_apply"],
            pending.clone(),
            &["/change", "/change/firewall", "/change/firewall/change", "/change/firewall/change/ping"],
        ),
        reply::<Reverted>(&["manage.guarded_revert"], json!({"other_changes": true}), &[]),
        reply::<String>(&["manage.cert_issue", "manage.cert_issue_deploy"], json!("id"), &[]),
        reply::<IssueState>(
            &["manage.cert_issue_view"],
            json!({"waiting_dns": {"records": [{"name": "a", "value": "b"}], "deadline": 1}}),
            &[""],
        ),
        reply::<CertList>(
            &["manage.cert_list"],
            json!({
                "pending": [{"cert": "a", "domains": ["a.example"], "deploy": "busy", "validation": "dns"}],
                "certs": [{
                    "dns_names": [], "names": [], "issuer": "", "not_before": 1, "not_after": 2, "serial": "", "fingerprint": "", "key": "", "paths": [],
                    "binding": {"rokan": {"id": "a"}},
                    "rokan": {"issued": issued, "incomplete": false, "id": "a", "origin": "issued", "public": true, "used_by": []},
                    "certbot": {"name": "a", "authenticator": "", "hooks": false, "auto": {"enabled": {"by": "t"}}, "test_available": true},
                    "sites": [{"names": [], "listen": [], "global": false}]
                }],
                "unreadable": [["/a", "too_large"]], "certbot": "1", "nginx": {"failed": {"file": "/a", "line": 1, "problem": "syntax"}}
            }),
            &[
                "/certs/0/binding",
                "/certs/0/binding/rokan",
                "/certs/0/certbot/auto",
                "/certs/0/rokan/issued/last_attempt/reason",
                "/nginx",
            ],
        ),
        reply::<RenewChunk>(
            &["manage.cert_renew_view"],
            json!({"done": {"name": "a", "mode": "normal", "outcome": "renewed", "code": 0, "reload": {"failed": {"message": "m"}}}}),
            &["", "/done/reload"],
        ),
        reply::<IncludeResult>(&["manage.nginx_include"], json!({"backup": "a"}), &[]),
        reply::<SiteStats>(
            &["manage.site_stats"],
            json!({
                "from": "", "to": "", "hourly": true, "geo": {"ready": {"month": "2026-12"}}, "dropped": 0, "earliest": null,
                "totals": {
                    "requests": 1, "pv": 1, "uv": 1, "ips": 1, "bytes_out": 1, "bytes_in": 1, "s2xx": 1, "s3xx": 1, "s4xx": 1, "s5xx": 1, "spiders": 1
                },
                "series": [{"label": "", "requests": 1, "pv": 1, "uv": 1, "ips": 1, "bytes_out": 1, "errors": 1}],
                "countries": [{"code": null, "visitors": 1, "pv": 1}],
                "paths": counts, "referrers": [], "ips": [], "clients": [], "spiders": [], "statuses": [],
                "slow": [{"path": "/", "count": 1, "avg_ms": 1, "max_ms": 1}]
            }),
            &["/geo", "/paths/0/key"],
        ),
        reply::<Vec<StatsError>>(
            &["manage.site_stats_errors"],
            json!([{"at_ms": 1, "ip": "", "method": "GET", "path": "/", "status": 500, "ua": ""}]),
            &[],
        ),
        reply::<StatsSettings>(&["manage.site_stats_settings"], json!({"retention_days": 30}), &[""]),
        reply::<SiteOverview>(
            &["manage.site_list"],
            json!({
                "installer": "apt", "nginx_source": "system", "include": {"needed": {"path": "", "line": ""}},
                "status": {"unmanaged": {"reason": {"other_config": {"path": ""}}}}, "version": null, "directory": null, "read": "read", "broken": null,
                "pending": {"restored": {"at": 1}}, "selinux": "off", "worker_group": true, "realip": true,
                "sites": [{
                    "name": null, "kind": null, "condition": "enabled", "revision": null, "domains": [], "listen": [], "target": null, "file": "", "line": 1,
                    "siblings": [], "access_log": null, "tls": {"cert": null, "path": "", "not_before": 1, "not_after": 2}
                }]
            }),
            &["/include", "/pending", "/status", "/status/unmanaged/reason"],
        ),
        reply::<SiteDetail>(
            &["manage.site_get"],
            json!({
                "settings": {
                    "name": "a", "kind": "proxy", "domains": [], "http": 80, "https": null, "proxies": [], "root": null, "index": [], "redirect": null,
                    "rules": [], "users": [], "limit": null, "origin": null, "ban": null, "custom": "", "stats": true
                },
                "revision": 1, "enabled": true, "owns_root": false, "config": "", "history": [{"id": "a", "at": 1, "action": "saved"}]
            }),
            &["/settings"],
        ),
        reply::<SiteApplied>(
            &["manage.site_save", "manage.site_ban_cleanup", "manage.site_state", "manage.site_file_write"],
            applied,
            &["/outcome"],
        ),
        reply::<SiteFile>(
            &["manage.site_file_read"],
            json!({"path": "", "content": "", "digest": "", "sites": [], "backups": [{"id": "a", "at": 1}]}),
            &[],
        ),
        reply::<CertStored>(&["manage.cert_upload"], json!({"id": "a", "outcome": "applied"}), &[]),
        reply::<Logins>(
            &["manage.security_logins"],
            json!({
                "days": [{"day": "2026-12-25", "ok": 1, "failed": 1}], "attackers": [{"address": "192.0.2.1", "failed": 1, "last": 1, "banned": false}],
                "recent": [{"at": 1, "user": "a", "address": "192.0.2.1", "method": "password"}], "scanned": 1, "truncated": false
            }),
            &[],
        ),
        reply::<SecurityState>(
            &["manage.security_state"],
            json!({
                "installer": "apt",
                "fail2ban": {"ready": {
                    "version": "1", "running": true, "allow": [], "banned": 1,
                    "rules": [{
                        "name": "sshd", "kind": "sshd", "managed": true, "enabled": true, "settings": {"maxretry": 5, "findtime": 600, "bantime": 3600}, "banned": 1
                    }]
                }},
                "ssh": {
                    "effective": {"ports": [22], "password": true, "pubkey": true, "root": "yes"},
                    "kbd_interactive": false, "matches": false, "socket": "none", "selinux": false, "semanage": false
                }
            }),
            &["/fail2ban", "/fail2ban/ready/rules/0/settings", "/ssh/effective"],
        ),
        reply::<BanList>(
            &["manage.security_bans"],
            json!({"bans": [{"address": "192.0.2.1", "rules": ["sshd"], "at": 1, "until": null, "in_nginx": false}], "total": 1, "truncated": false}),
            &[],
        ),
        reply::<SecurityApplied>(
            &["manage.security_ban", "manage.security_jail", "manage.security_allow"],
            json!({"added_self": "192.0.2.1"}),
            &[],
        ),
        reply::<InstallChunk>(
            &["manage.package_view"],
            json!({"done": {
                "installed": true, "enabled": true, "started": true, "code": 0, "failure": null, "notes": [{"include_added": {"backup": "a"}}],
                "version": {"installed": "1", "available": "2"}
            }}),
            &["", "/done/notes/0"],
        ),
        reply::<Vec<InstalledPlugin>>(
            &["manage.plugin_list"],
            json!([{
                "id": "a", "current": release, "target": null, "state": "install_failed", "step": "install", "failure": failure, "adopted": false, "added": [],
                "uninstall": {"stop_services": true, "remove_packages": true, "remove_data": true}, "output": null
            }]),
            &[],
        ),
        reply::<PluginOptions>(
            &["manage.plugin_check"],
            json!({"options": [{"source_version": "8.10", "refusal": {"refusal": "installed", "name": "a", "version": "1"}}]}),
            &[],
        ),
        reply::<PluginStarted>(
            &["manage.plugin_install", "manage.plugin_retry", "manage.plugin_uninstall"],
            json!({"run": 1}),
            &[],
        ),
        reply::<PluginRows>(&["manage.plugin_query"], json!({"rows": [{"a": 1}], "truncated": false, "invalid": []}), &[]),
        reply::<PluginActionReply>(&["manage.plugin_action"], json!({"started": {"run": 1}}), &[""]),
        reply::<PluginChunk>(
            &["manage.plugin_view"],
            json!({"done": {"run": 1, "id": "a", "task": {"action": {"action": "a"}}, "state": "installed", "failure": failure}}),
            &["", "/done/task"],
        ),
        reply::<TunnelState>(
            &["manage.tunnel_list", "manage.tunnel_apply", "manage.tunnel_remove"],
            json!({
                "revision": 1, "now": 1, "key": KEY, "port": 1, "listen": {"tcp": null, "quic": "failed"},
                "wireguard": {"key": WIREGUARD, "address": "10.0.0.1", "port": 1, "up": true}, "tunnels": [{"peer": peer, "status": status}]
            }),
            &[
                "/tunnels/0/peer",
                "/tunnels/0/peer/kind",
                "/tunnels/0/peer/kind/direct",
                "/tunnels/0/peer/opened",
                "/tunnels/0/peer/rules/0",
                "/tunnels/0/peer/rules/0/service",
                "/tunnels/0/peer/rules/0/side",
                "/tunnels/0/peer/rules/0/side/exit",
            ],
        ),
        reply::<TunnelOffer>(
            &["manage.tunnel_prepare"],
            json!({
                "key": KEY, "port": 1, "resolved": null, "egress": null,
                "wireguard": {"support": "ready", "port": 1, "key": WIREGUARD, "address": "10.0.0.1", "networks": ["10.0.0.0/24"]}
            }),
            &[],
        ),
        reply::<Vec<Listener>>(
            &["manage.listen_list"],
            json!([{"protocol": "tcp", "address": null, "port": 80, "process": null, "unit": null}]),
            &[],
        ),
        reply::<RouteUpdate>(
            &["manage.route_test"],
            json!({"report": {"target": "192.0.2.1", "end": "reached", "hops": [{
                "ttl": 1, "addresses": [["192.0.2.1", 1]], "received": 1, "lost": 0, "last": 1, "average": 1, "min": 1, "max": 1, "jitter": 1
            }]}}),
            &[""],
        ),
        reply::<LatencyState>(
            &["manage.latency_list", "manage.latency_set"],
            json!({"revision": 1, "now": 1, "rows": [{
                "target": {"id": 1, "address": "a.example", "host": null, "label": null, "method": "icmp", "alert_loss": null, "alert_delay": null},
                "address": null, "fault": null, "last": 1, "recent": [[1, 1, 0, 1, 1, 1, 1]]
            }]}),
            &["/rows/0/target"],
        ),
        reply::<LatencyHistory>(
            &["manage.latency_history"],
            json!({"now": 1, "epoch": 1, "points": [[1, 1, 0, 1, 1, 1, 1]], "more": false}),
            &[],
        ),
    ];
    let mut covered = covered.concat();
    let mut requests = REQUESTS.to_vec();
    covered.sort();
    requests.sort();
    assert_eq!(covered, requests);
}

#[test]
fn errors_and_desktop_replies_may_gain_fields() {
    for (error, closed) in [
        (json!({"error": "busy"}), &[][..]),
        (json!({"error": "unavailable", "reason": "r"}), &[]),
        (json!({"error": "ssh_overridden", "setting": "port", "files": []}), &[]),
        (json!({"error": "ban_refused", "reason": "current"}), &[]),
        (json!({"error": "ssh_setting_lockout", "reason": "root"}), &[]),
        (json!({"error": "site", "fault": {"port": {"port": 80}}}), &["/fault"]),
        (json!({"error": "cert", "fault": {"uncovered": {"domains": []}}}), &["/fault"]),
        (json!({"error": "in_use", "sites": []}), &[]),
        (json!({"error": "listen", "port": 1, "fault": "failed"}), &[]),
        (json!({"error": "plugin", "fault": "older", "installed": "1.0.0"}), &[]),
        (
            json!({"error": "plugin", "fault": "refused", "refusal": {"refusal": "kept", "path": "/a"}}),
            &[],
        ),
    ] {
        let decodes = |body: &Value| matches!(ManageReply::<()>::decode(&serde_json::to_vec(body).unwrap()), Ok(ManageReply::Error(_)));
        assert_eq!(refusing(&error, decodes), closed, "{error}");
    }
    let place = json!({"x": 0, "y": 0, "width": 1, "height": 1});
    let monitor = json!({"number": 0, "x": 0, "y": 0, "width": 1, "height": 1, "scale": 100, "primary": true});
    let window = json!({"id": "1", "title": "", "app": "", "place": place, "state": "normal", "front": true, "admin": false});
    let elements = json!({"rows": [{"id": "1", "depth": 0, "role": "button", "name": "", "value": null, "states": [], "place": place}], "complete": true});
    let holder = json!({"name": "a", "purpose": null, "until": 1});
    let done = |result: Value| json!({"state": "done", "method": "real", "app": null, "role": null, "result": result});
    let desktop = [
        open::<PictureReply>(json!({"state": "picture", "id": "1", "width": 1, "height": 1, "jpeg": "", "user": "", "monitors": [monitor]})),
        open::<DesktopSettings>(json!({"preview": true, "stopped_at": null, "ai": true, "ai_stopped_at": null})),
        open::<UseReply>(json!({"state": "waiting", "ahead": 1, "holder": holder})),
        open::<UseReply>(json!({"state": "refused", "reason": "no_user", "app": null, "seconds": null, "typed": null, "names": []})),
        open::<UseReply>(done(json!({"kind": "windows", "windows": [window], "monitors": [monitor]}))),
        open::<UseReply>(done(json!({
            "kind": "picture", "place": place, "image_width": 1, "image_height": 1, "mime": "", "data": "", "elements": elements
        }))),
        open::<UseReply>(done(json!({"kind": "found", "found": true, "complete": true}))),
        open::<UseReply>(done(json!({"kind": "opened", "windows": [window]}))),
        open::<UseReply>(done(json!({"kind": "text", "text": "", "truncated": false}))),
        open::<UseReply>(done(
            json!({"kind": "status", "person_idle": 1, "holder": holder, "yours": false, "waiting": 0}),
        )),
    ];
    assert_eq!(desktop, [const { Vec::<String>::new() }; 10]);
}

fn open<T: DeserializeOwned>(sample: Value) -> Vec<String> {
    refusing(&sample, |body| T::deserialize(body).is_ok())
}
