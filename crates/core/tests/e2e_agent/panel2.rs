//! Exercise the installed agent over a held SSH line. The test agent uses 30 seconds
//! for two real SSH timeouts and a retry, then five for unattended rollback.
//! The fake listener is stopped only in the disposable sshd fixture. Kernel checks
//! on the real host omit counters and timestamps, which change on every SSH packet.

use super::{Env, TURN, WAIT, decode, env};
use rokan_collect::manage::{
    CertList, Direction, FirewallChange as Change, FirewallEntry, FirewallKind, FirewallState, GuardedChange, LastKind, ManageError, ManageRequest as Request,
    NginxRead, PendingChange, PortRange, Reload, RenewChunk, RenewMode, RenewOutcome, Reverted, Rule, RuleAction, RuleProtocol, SshLink,
};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

fn tcp(port: u16) -> Rule {
    Rule {
        direction: Direction::In,
        action: RuleAction::Allow,
        ports: vec![PortRange { from: port, to: port }],
        protocol: Some(RuleProtocol::Tcp),
        source: None,
        label: None,
        comment: None,
    }
}

fn add(port: u16) -> Change {
    Change::Add { rule: tcp(port), first: false }
}

struct Firewall<'a> {
    host: &'a Env,
    link: SshLink,
}

impl<'a> Firewall<'a> {
    async fn new(host: &'a Env) -> Self {
        let link = host.manager.ssh_link(host.line()).await.unwrap();
        assert_eq!(link.port, 22);
        Self { host, link }
    }

    async fn state(&self) -> FirewallState {
        self.host.request(Request::FirewallState { link: Some(self.link.clone()) }).await.unwrap()
    }

    async fn apply(&self, change: Change, force: bool) -> Result<PendingChange, ManageError> {
        self.host
            .request(Request::GuardedApply {
                change: GuardedChange::Firewall { change },
                link: Some(self.link.clone()),
                force,
            })
            .await
    }

    async fn confirm(&self, change: Change) {
        let pending = self.apply(change, false).await.unwrap();
        assert!(self.host.manager.reachable(self.host.line(), None).await);
        self.host.request::<()>(Request::GuardedConfirm { id: pending.id }).await.unwrap();
        assert!(self.state().await.pending.is_none());
    }

    async fn blocked(&self, change: Change, force: bool) {
        let before = self.state().await;
        let pending = self.apply(change, force).await.unwrap();
        let changed = self.state().await;
        assert_ne!(changed.entries, before.entries);
        if let GuardedChange::Firewall {
            change: Change::Add { rule, first: true },
        } = &pending.change
        {
            assert!(
                matches!(changed.entries.first(), Some(FirewallEntry::Rule { rule:actual, .. }) if actual == rule),
                "{changed:?}"
            );
        }
        for attempt in 0..2 {
            if attempt == 1 {
                sleep(Duration::from_secs(3)).await;
            }
            assert!(
                !self.host.manager.reachable(self.host.line(), None).await,
                "new SSH connection passed during {pending:?}"
            );
        }
        assert_eq!(self.state().await.pending.unwrap().id, pending.id);
        let result: Reverted = self.host.request(Request::GuardedRevert { id: pending.id }).await.unwrap();
        assert!(!result.other_changes);
        let after = self.state().await;
        assert!(after.pending.is_none());
        assert_eq!(after.entries, before.entries);
        assert!(self.host.manager.reachable(self.host.line(), None).await);
    }

    async fn ufw_rules(&self, ports: &[u16], real: bool) {
        let state = self.state().await;
        assert_eq!(state.kind, Some(FirewallKind::Ufw), "{state:?}");
        assert!(state.enabled);
        assert_eq!(state.incoming, Some(RuleAction::Deny));
        assert_eq!(state.outgoing, Some(RuleAction::Allow));
        assert!(state.version.starts_with("0."));
        let actual: Vec<_> = state
            .entries
            .iter()
            .map(|entry| {
                let FirewallEntry::Rule { rule, listener, current, sole } = entry else {
                    panic!("{entry:?}")
                };
                assert_eq!((*current, *sole), (rule == &tcp(22), rule == &tcp(22)));
                if *current {
                    assert_eq!(listener.as_deref(), Some("sshd"));
                }
                rule.clone()
            })
            .collect();
        assert_eq!(actual, ports.iter().copied().map(tcp).collect::<Vec<_>>());
        if real {
            let status = self.host.root("ufw status numbered");
            assert!(status.starts_with("Status: active"));
            let ordered: Vec<_> = status
                .lines()
                .filter(|s| !s.contains("(v6)"))
                .filter_map(|s| s.strip_prefix('['))
                .map(|s| {
                    let (_, entry) = s.split_once(']').unwrap();
                    assert!(entry.contains("ALLOW IN") && entry.contains("Anywhere"), "{entry}");
                    entry.split_whitespace().next().unwrap().strip_suffix("/tcp").unwrap().parse::<u16>().unwrap()
                })
                .collect();
            assert_eq!(ordered, ports, "{status}");
            assert_eq!(self.host.root("ufw version").lines().next().unwrap(), format!("ufw {}", state.version));
        }
    }

    fn snapshot(&self) -> String {
        self.host.root(
            r#"set -e
            sha256sum /etc/ufw/user.rules /etc/ufw/user6.rules /etc/ufw/ufw.conf /etc/default/ufw
            ufw status
            ufw show added
            for tool in iptables-save ip6tables-save; do
                rules=$("$tool" -t filter)
                echo "$rules" | sed -E '/^#/d; s/\[[0-9]+:[0-9]+\]/[0:0]/g'
            done"#,
        )
    }

    async fn expire(&self, change: Change, real: bool) {
        let before = real.then(|| self.snapshot());
        let pending = self.apply(change, false).await.unwrap();
        assert!((1..=5).contains(&pending.seconds));
        if matches!(pending.change, GuardedChange::Firewall { change: Change::Disable }) {
            assert!(!self.state().await.enabled);
            assert_eq!(self.host.root("ufw status").trim(), "Status: inactive");
            assert!(!self.snapshot().contains("--dport 8443 -j ACCEPT"));
        } else {
            self.ufw_rules(&[22, 8443, 8500], real).await;
            if real {
                assert!(self.snapshot().contains("--dport 8500 -j ACCEPT"));
            }
        }
        sleep(Duration::from_secs(6)).await;
        let state = self.state().await;
        assert!(state.pending.is_none(), "{state:?}");
        let last = state.last.unwrap();
        assert_eq!(
            (last.id, last.change, last.kind),
            (pending.id, pending.change, LastKind::AutoReverted { other_changes: false })
        );
        self.ufw_rules(&[22, 8443], real).await;
        if let Some(before) = before {
            assert!(before.contains("--dport 22 -j ACCEPT") && before.contains("--dport 8443 -j ACCEPT"));
            assert_eq!(self.snapshot(), before);
        }
        assert!(self.host.manager.reachable(self.host.line(), None).await);
    }

    async fn ufw(&self, real: bool) {
        self.ufw_rules(&[22], real).await;
        self.confirm(add(8080)).await;
        self.ufw_rules(&[22, 8080], real).await;
        self.confirm(Change::Delete { rule: tcp(8080) }).await;
        self.ufw_rules(&[22], real).await;
        let deny = Rule {
            direction: Direction::In,
            action: RuleAction::Deny,
            ports: vec![],
            protocol: None,
            source: Some(self.link.client.clone()),
            label: None,
            comment: None,
        };
        self.blocked(Change::Add { rule: deny, first: true }, false).await;
        self.confirm(add(8080)).await;
        self.confirm(Change::Replace {
            old: tcp(8080),
            new: tcp(8443),
            first: false,
        })
        .await;
        self.ufw_rules(&[22, 8443], real).await;
        let delete = Change::Delete { rule: tcp(22) };
        assert_eq!(self.apply(delete.clone(), false).await, Err(ManageError::SshLockout));
        self.blocked(delete, true).await;
        self.confirm(Change::Disable).await;
        assert!(!self.state().await.enabled);
        if real {
            assert_eq!(self.host.root("ufw status").trim(), "Status: inactive");
        }
        self.confirm(Change::Enable { allow_ssh: false }).await;
        self.ufw_rules(&[22, 8443], real).await;
        self.short_deadline();
        self.expire(add(8500), real).await;
        if real {
            self.expire(Change::Disable, true).await;
            self.confirm(Change::Disable).await;
            let before = self.snapshot();
            self.apply(Change::Enable { allow_ssh: false }, false).await.unwrap();
            assert!(self.state().await.enabled);
            sleep(Duration::from_secs(6)).await;
            let state = self.state().await;
            assert!(!state.enabled && state.pending.is_none());
            assert_eq!(self.host.root("ufw status").trim(), "Status: inactive");
            assert_eq!(before, self.snapshot());
        }
    }

    fn short_deadline(&self) {
        self.host.root(
            r#"set -e
            cd /opt/rokan-agent/bin
            ./rokan-agent stop
            ROKAN_E2E_FIREWALL_CONFIRM=5 ./bench /opt/rokan-agent </dev/null >/run/short-agent.log 2>&1 &
            for i in $(seq 100); do
                ./rokan-agent status >/dev/null 2>&1 && exit 0
                sleep .05
            done
            cat /run/short-agent.log >&2
            exit 1"#,
        );
    }

    async fn samples(&self) {
        self.host.root(
            r#"set -e
            ufw --force reset
            ufw allow OpenSSH
            ufw allow 80,443/tcp
            ufw deny 123/udp
            ufw reject 8000:8010/tcp
            ufw allow from 10.0.0.5/8 to any port 5432 proto tcp comment 'db from lan'
            ufw limit 2222/tcp
            ufw allow from 2001:db8::/64
            ufw --force enable"#,
        );
        let added = self.host.root("ufw show added");
        let status = self.host.root("ufw status");
        assert_eq!(
            added.trim(),
            include_str!("../../../agent/tests/fixtures/firewall/ufw-added").trim(),
            "{status}"
        );
        assert_eq!(
            status.split_whitespace().collect::<Vec<_>>(),
            include_str!("../../../agent/tests/fixtures/firewall/ufw-status")
                .split_whitespace()
                .collect::<Vec<_>>(),
            "{status}"
        );
        let state = self.state().await;
        assert_eq!(state.entries.len(), 7);
        assert!(state.entries.iter().all(|entry| matches!(entry, FirewallEntry::Rule { .. })), "{state:?}");
        assert!(self.host.manager.reachable(self.host.line(), None).await);
    }

    async fn firewalld(&self, real: bool) {
        let state = self.state().await;
        assert_eq!(state.kind, Some(FirewallKind::Firewalld));
        assert!(state.enabled && !state.version.is_empty());
        let present = |s: &FirewallState| s.entries.iter().any(|e| matches!(e, FirewallEntry::Rule { rule, .. } if *rule == tcp(8080)));
        assert!(!present(&state));
        self.confirm(add(8080)).await;
        assert!(present(&self.state().await));
        self.host.root("firewall-cmd --permanent --zone=public --query-port=8080/tcp");
        if real {
            let deny = Rule {
                action: RuleAction::Reject,
                source: Some(self.link.client.clone()),
                ..tcp(22)
            };
            self.blocked(Change::Add { rule: deny, first: false }, false).await;
        }
        self.confirm(Change::Delete { rule: tcp(8080) }).await;
        assert!(!present(&self.state().await));
        if real {
            let reject = Rule {
                action: RuleAction::Reject,
                ..tcp(443)
            };
            let drop = Rule {
                action: RuleAction::Drop,
                ..tcp(444)
            };
            let has = |s: &FirewallState, r: &Rule| s.entries.iter().any(|e| matches!(e, FirewallEntry::Rule { rule, .. } if rule == r));
            self.confirm(Change::Add {
                rule: reject.clone(),
                first: false,
            })
            .await;
            assert!(has(&self.state().await, &reject));
            self.confirm(Change::Replace {
                old: reject.clone(),
                new: drop.clone(),
                first: false,
            })
            .await;
            let state = self.state().await;
            assert!(!has(&state, &reject) && has(&state, &drop));
            self.confirm(Change::Delete { rule: drop.clone() }).await;
            assert!(!has(&self.state().await, &drop));
            let range = Rule {
                ports: vec![PortRange { from: 8000, to: 8100 }],
                ..tcp(8022)
            };
            let both = Rule { protocol: None, ..tcp(8022) };
            let port_and_range = Rule {
                ports: vec![PortRange { from: 8022, to: 8022 }, PortRange { from: 8000, to: 8100 }],
                ..tcp(8022)
            };
            let overlapping = Rule {
                ports: vec![PortRange { from: 7990, to: 8050 }],
                ..tcp(8022)
            };
            let replace = |old: Rule, new| Change::Replace { old, new, first: false };
            let add = |rule| Change::Add { rule, first: false };
            for (old, change) in [
                (tcp(8022), replace(tcp(8022), both)),
                (tcp(8022), replace(tcp(8022), range.clone())),
                (range.clone(), replace(range.clone(), tcp(8022))),
                (tcp(8022), replace(tcp(8022), port_and_range)),
                (tcp(8022), add(range.clone())),
                (overlapping, add(range)),
            ] {
                self.confirm(add(old.clone())).await;
                let ports = || self.host.root("firewall-cmd --zone=public --list-ports");
                let before = ports();
                let pending = self.apply(change, false).await.unwrap();
                assert_ne!(ports(), before);
                let _: Reverted = self.host.request(Request::GuardedRevert { id: pending.id }).await.unwrap();
                assert_eq!(ports(), before, "after undoing {:?}", pending.change);
                self.confirm(Change::Delete { rule: old }).await;
            }
            self.short_deadline();
            let permanent = self.host.root("firewall-cmd --permanent --list-all-zones");
            self.host.root("firewall-cmd --zone=public --add-port=2222/tcp");
            let pending = self.apply(Change::Disable, false).await.unwrap();
            self.host.root("test -f /run/disabled && test ! -f /run/firewalld.pid");
            for _ in 0..40 {
                sleep(Duration::from_millis(500)).await;
                if !self.host.root("test -e /opt/rokan-agent/data/firewall/pending.json || echo cleared").is_empty() {
                    break;
                }
            }
            let restored = self.state().await;
            assert!(restored.enabled && restored.pending.is_none(), "{restored:?}");
            assert_eq!(restored.last.unwrap().id, pending.id);
            self.host.root("firewall-cmd --zone=public --query-port=2222/tcp");
            assert_eq!(permanent, self.host.root("firewall-cmd --permanent --list-all-zones"));
            assert!(self.host.manager.reachable(self.host.line(), None).await);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh --run e2e_panel"]
async fn e2e_panel_firewall() {
    let _turn = TURN.lock().await;
    let host = env("panel", false);
    let _terminal = host.terminal(1).await;
    let fw = Firewall::new(&host).await;
    host.docker("root", "cat > /run/rokan-client", fw.link.client.as_bytes());
    fw.ufw(false).await;
    fw.confirm(Change::Disable).await;
    host.root("touch /run/rokan-firewalld");
    fw.firewalld(false).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh --run e2e_firewall_real"]
async fn e2e_firewall_real() {
    let _turn = TURN.lock().await;
    let host = env("panel", false);
    let _terminal = host.terminal(1).await;
    let fw = Firewall::new(&host).await;
    match std::env::var("ROKAN_E2E_FIREWALL").unwrap().as_str() {
        "ufw" => {
            host.root("test \"$(command -v ufw)\" = /usr/sbin/ufw");
            fw.ufw(true).await;
            fw.samples().await;
        }
        "firewalld" => {
            host.root("test \"$(command -v firewall-cmd)\" = /usr/bin/firewall-cmd");
            fw.firewalld(true).await;
        }
        _ => panic!("unexpected firewall"),
    }
}

const NAME: &str = "panel.example.test";
impl Env {
    async fn certs(&self) -> CertList {
        self.request(Request::CertList).await.unwrap()
    }

    async fn renew(&self, mode: RenewMode) {
        self.request::<()>(Request::CertRenew { name: NAME.into(), mode }).await.unwrap();
    }

    async fn renewal(&self, mode: RenewMode, outcome: RenewOutcome, reload: Option<Reload>) {
        let (tx, mut rx) = mpsc::channel(16);
        timeout(WAIT, self.manager.manage(self.line(), Request::CertRenewView, Some(tx)))
            .await
            .unwrap()
            .unwrap();
        let mut chunks = Vec::new();
        while let Some(bytes) = rx.recv().await {
            chunks.push(decode::<RenewChunk>(&bytes).unwrap());
        }
        assert_eq!(chunks.remove(0), RenewChunk::Started { name: NAME.into(), mode });
        assert_eq!(
            chunks.pop().unwrap(),
            RenewChunk::Done {
                name: NAME.into(),
                mode,
                outcome,
                code: Some(0),
                reload
            }
        );
        let text: String = chunks
            .into_iter()
            .map(|chunk| match chunk {
                RenewChunk::Output { text } => text,
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(text.contains("Processing") && text.contains("success"), "{text}");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh --run e2e_panel"]
async fn e2e_panel_certs() {
    let _turn = TURN.lock().await;
    let host = env("panel", false);
    let terminal = host.terminal(1).await;
    let list = host.certs().await;
    assert_eq!(list.certs.len(), 2, "{list:?}");
    assert_eq!(list.certbot.as_deref(), Some("2.11.0"));
    assert_eq!(list.nginx, NginxRead::Read);
    assert!(list.unreadable.is_empty());
    for (name, file) in [
        (NAME, "/etc/letsencrypt/live/panel.example.test/cert.pem"),
        ("other.example.test", "/etc/nginx/other.pem"),
    ] {
        let cert = list.certs.iter().find(|c| c.names[0] == name).unwrap();
        let raw = host.root(&format!(
            r#"set -e
            f={file}
            openssl x509 -in "$f" -noout -issuer -nameopt RFC2253 -serial -fingerprint -sha256
            for field in startdate enddate; do
                date -u -d "$(openssl x509 -in "$f" -noout -"$field" | cut -d= -f2-)" +%s
            done
            openssl x509 -in "$f" -noout -subject -nameopt RFC2253
            openssl x509 -in "$f" -noout -text | grep -F 'NIST CURVE: P-256'"#
        ));
        let fields: Vec<_> = raw.lines().collect();
        assert_eq!(fields[0], format!("issuer=CN={}", cert.issuer));
        assert_eq!(fields[1].strip_prefix("serial=").unwrap().to_lowercase(), cert.serial.replace(':', ""));
        assert_eq!(fields[2].split_once('=').unwrap().1.to_lowercase(), cert.fingerprint);
        assert_eq!(fields[3], cert.not_before.to_string());
        assert_eq!(fields[4], cert.not_after.to_string());
        assert_eq!(fields[5], format!("subject=CN={}", cert.names[0]));
        assert_eq!(cert.key, "ECDSA P-256");
        assert_eq!(cert.paths, [file]);
        assert_eq!(cert.sites[0].names, [name]);
        assert_eq!(cert.certbot.is_some(), name == NAME);
    }
    let fingerprint = |list: CertList| list.certs.into_iter().find(|c| c.certbot.is_some()).unwrap().fingerprint;
    let initial = fingerprint(list);
    host.renew(RenewMode::Test).await;
    host.renewal(RenewMode::Test, RenewOutcome::Passed, None).await;
    assert_eq!(fingerprint(host.certs().await), initial);
    host.root("test ! -e /run/rokan-reloaded");
    host.renew(RenewMode::Normal).await;
    host.renewal(RenewMode::Normal, RenewOutcome::Renewed, Some(Reload::Done)).await;
    let renewed = fingerprint(host.certs().await);
    assert_ne!(renewed, initial);
    assert_eq!(host.root("cat /run/rokan-reloaded").trim(), "reload nginx");
    host.root("touch /run/hold-renewal");
    host.renew(RenewMode::Force).await;
    host.root("for i in $(seq 100); do test -e /run/renewing && exit 0; sleep .05; done; exit 1");
    drop(terminal);
    drop(host);
    let next = env("panel", false);
    next.root(
        r#"for i in $(seq 100); do
            if awk '$2 ~ /:0016$/ && $4 == "01" {live=1} END {exit live}' /proc/net/tcp /proc/net/tcp6; then
                rm /run/hold-renewal
                exit $?
            fi
            sleep .1
        done
        exit 1"#,
    );
    let _terminal = next.terminal(2).await;
    next.renewal(RenewMode::Force, RenewOutcome::Renewed, Some(Reload::Done)).await;
    assert_ne!(fingerprint(next.certs().await), renewed);
}
