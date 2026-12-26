//! Only run on disposable systemd targets. The separate client also serves the
//! forwarding destination. Docker publishes SSH on random loopback ports, so
//! verification dials the published port while sshd sees the container port.
//! Keep the 60-second expiry case last to avoid delaying other failure reports.
//! An offline apt fixture exposes the preinstalled Debian client only after
//! rokan.local exists. Startup, configuration validation and jails use systemd
//! and the distribution binaries, without reaching package repositories.
use super::{Env, TURN, artefact, common, fresh, sites};
use rokan_collect::manage::*;
use rokan_collect::sites::{ApplyOutcome, SiteApplied, SiteLimit, SiteOrigin, SiteType};
use std::time::{Duration, Instant};

fn peer(script: &str) -> String {
    common::docker(&std::env::var("ROKAN_E2E_TARGET_NAME").unwrap(), "root", script, b"")
}
fn client_ip() -> String {
    peer("hostname -i").split_whitespace().next().unwrap().to_owned()
}
fn eventually(label: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !check() {
        assert!(Instant::now() < deadline, "{label}");
        std::thread::sleep(Duration::from_millis(250));
    }
}
fn connected(port: u16) -> bool {
    peer(&format!("nc -w 1 -z security-host {port} && echo yes || :")).trim() == "yes"
}
async fn apply(env: &Env, change: GuardedChange) -> String {
    let link = env.manager.ssh_link(env.line()).await.unwrap();
    let p: PendingChange = env
        .request(ManageRequest::GuardedApply {
            change,
            link: Some(link),
            force: false,
        })
        .await
        .unwrap();
    p.id
}
pub(super) async fn change_firewall(env: &Env, change: FirewallChange) -> String {
    apply(env, GuardedChange::Firewall { change }).await
}
pub(super) async fn firewall(env: &Env) -> FirewallState {
    env.request(ManageRequest::FirewallState {
        link: env.manager.ssh_link(env.line()).await,
    })
    .await
    .unwrap()
}
async fn revert(env: &Env, id: String) {
    env.request::<Reverted>(ManageRequest::GuardedRevert { id }).await.unwrap();
    assert!(firewall(env).await.pending.is_none());
}

async fn firewall_checks(env: &Env, ufw: bool) {
    if ufw {
        env.root("ufw allow 22/tcp && ufw --force enable");
    } else {
        env.root("systemctl start firewalld && firewall-cmd --state");
    }
    if !ufw {
        env.root("firewall-cmd --add-port=2222/tcp");
        let link = env.manager.ssh_link(env.line()).await.unwrap();
        let result = env
            .request::<PendingChange>(ManageRequest::GuardedApply {
                change: GuardedChange::Firewall {
                    change: FirewallChange::Policy {
                        direction: Direction::In,
                        action: PolicyAction::Allow,
                    },
                },
                link: Some(link),
                force: false,
            })
            .await;
        assert_eq!(result, Err(ManageError::RuntimeDiffers));
        env.root("firewall-cmd --query-port=2222/tcp && firewall-cmd --remove-port=2222/tcp");
    } else {
        let old = env.root("cat /proc/sys/net/ipv4/ip_forward");
        let local = Forward {
            port: 8182,
            protocol: RuleProtocol::Tcp,
            source: None,
            to_address: None,
            to_port: 80,
        };
        assert!(!connected(80));
        let id = change_firewall(env, FirewallChange::AddForward { forward: local.clone() }).await;
        assert!(connected(8182) && !connected(80));
        assert_eq!(env.root("cat /proc/sys/net/ipv4/ip_forward"), old);
        revert(env, id).await;
        assert!(!connected(8182));
        env.root("ufw allow 80/tcp");
        for undo in [true, false] {
            let id = change_firewall(env, FirewallChange::AddForward { forward: local.clone() }).await;
            assert!(connected(8182));
            if undo {
                revert(env, id).await;
            } else {
                env.request::<()>(ManageRequest::GuardedConfirm { id }).await.unwrap();
                let id = change_firewall(env, FirewallChange::DeleteForward { forward: local.clone() }).await;
                env.request::<()>(ManageRequest::GuardedConfirm { id }).await.unwrap();
            }
            assert!(connected(80) && !connected(8182), "undo: {undo}");
        }
        env.root("ufw delete allow 80/tcp");
    }
    let initial = firewall(env).await;
    assert!(initial.enabled && initial.outbound);
    assert_eq!(initial.kind, Some(if ufw { FirewallKind::Ufw } else { FirewallKind::Firewalld }));
    let id = change_firewall(
        env,
        FirewallChange::Policy {
            direction: Direction::In,
            action: PolicyAction::Allow,
        },
    )
    .await;
    assert_eq!(firewall(env).await.incoming, Some(RuleAction::Allow));
    revert(env, id).await;
    assert_eq!(firewall(env).await.incoming, initial.incoming);
    let ip = client_ip();
    let outbound = || env.root(&format!("nc -w 1 -z {ip} 80 && echo yes || :")).trim() == "yes";
    assert!(outbound());
    let rule = Rule {
        direction: Direction::Out,
        action: RuleAction::Reject,
        ports: vec![PortRange { from: 80, to: 80 }],
        protocol: Some(RuleProtocol::Tcp),
        source: Some(ip.clone()),
        comment: None,
        label: None,
    };
    let id = change_firewall(env, FirewallChange::Add { rule, first: true }).await;
    assert!(!outbound(), "outbound port remains reachable");
    revert(env, id).await;
    assert!(outbound());
    let forward = Forward {
        port: 8181,
        protocol: RuleProtocol::Tcp,
        source: None,
        to_address: Some(ip.clone()),
        to_port: 80,
    };
    assert!(!connected(8181));
    let listed = || if ufw { env.root("ufw status") } else { String::new() };
    let rules = listed();
    for (source, allowed) in [(None, true), (Some(ip), true), (Some("192.0.2.0/24".into()), false)] {
        let forward = Forward { source, ..forward.clone() };
        let id = change_firewall(env, FirewallChange::AddForward { forward: forward.clone() }).await;
        assert!(firewall(env).await.forwards.contains(&forward));
        assert_eq!(listed(), rules);
        if allowed {
            eventually("forwarded HTTP", || {
                peer("curl -sf --max-time 2 http://security-host:8181/proof || :").trim() == "forwarded"
            });
        } else {
            assert!(!connected(8181));
        }
        revert(env, id).await;
        assert!(!connected(8181));
    }
    let ping = || peer("ping -c1 -W1 security-host >/dev/null && echo yes || :").trim() == "yes";
    assert!(ping());
    let id = change_firewall(env, FirewallChange::Ping { block: true }).await;
    assert!(!ping());
    revert(env, id).await;
    assert!(ping());
    if ufw {
        env.root("ufw --force disable");
    }
}

async fn bans(env: &Env) -> BanList {
    env.request(ManageRequest::SecurityBans { rule: None }).await.unwrap()
}
async fn unban(env: &Env, address: &str) {
    env.request::<()>(ManageRequest::SecurityUnban { address: address.into() }).await.unwrap();
}
async fn ssh_bans(env: &Env) {
    let link = env.manager.ssh_link(env.line()).await.unwrap();
    let settings = JailSettings {
        maxretry: 5,
        findtime: 600,
        bantime: 3600,
    };
    let applied: SecurityApplied = env
        .request(ManageRequest::SecurityJail {
            jail: JailKind::Sshd,
            settings,
            enabled: true,
            link: link.clone(),
        })
        .await
        .unwrap();
    assert!(applied.added_self.is_none());
    let ip = client_ip();
    let failures = || {
        peer(
            r#"for i in 1 2 3 4 5 6; do sshpass -p fixture-invalid ssh -q -o StrictHostKeyChecking=no -o ConnectTimeout=2 -o PreferredAuthentications=password -o NumberOfPasswordPrompts=1 plain@security-host true && exit 1; done; exit 0"#,
        )
    };
    assert!(connected(22));
    failures();
    eventually("SSH ban", || !connected(22));
    assert!(bans(env).await.bans.iter().any(|b| b.address == ip));
    unban(env, &ip).await;
    eventually("SSH unban", || connected(22));
    let state: SecurityState = env.request(ManageRequest::SecurityState).await.unwrap();
    let Fail2banState::Ready { allow, .. } = state.fail2ban else {
        panic!("fail2ban not ready")
    };
    let mut addresses = allow.clone();
    addresses.push(ip.clone());
    env.request::<SecurityApplied>(ManageRequest::SecurityAllow { addresses }).await.unwrap();
    failures();
    std::thread::sleep(Duration::from_secs(3));
    assert!(connected(22));
    assert!(!bans(env).await.bans.iter().any(|b| b.address == ip));
    let logins: Logins = env.request(ManageRequest::SecurityLogins).await.unwrap();
    assert!(logins.attackers.iter().any(|a| a.address == ip && a.failed >= 6));
    env.request::<SecurityApplied>(ManageRequest::SecurityAllow { addresses: allow }).await.unwrap();
    let mut expires = None;
    for (address, hours) in [("192.0.2.71", 1), ("192.0.2.72", 24)] {
        env.request::<SecurityApplied>(ManageRequest::SecurityBan {
            address: address.into(),
            hours,
            link: link.clone(),
        })
        .await
        .unwrap();
        let list = bans(env).await;
        let current = list.bans.iter().find(|b| b.address == address).unwrap();
        assert_eq!(current.until, Some(current.at + u64::from(hours) * 3600));
        let old = list.bans.iter().find(|b| b.address == "192.0.2.71").unwrap();
        assert_eq!(old.until, *expires.get_or_insert(old.until));
    }
    for address in ["192.0.2.71", "192.0.2.72"] {
        unban(env, address).await;
    }
}
async fn site_bans(env: &Env) {
    let ip = client_ip();
    for origin in [false, true] {
        let name = if origin { "proxy.test" } else { "direct.test" };
        let mut site = sites::site(name, SiteType::Static);
        site.root = Some("/var/www/html".into());
        site.index = vec!["proof".into()];
        site.limit = Some(SiteLimit { rate: 1, burst: 0 });
        site.ban = Some(JailSettings {
            maxretry: 2,
            findtime: 60,
            bantime: 8,
        });
        if origin {
            site.origin = Some(SiteOrigin::Custom { ranges: vec![ip.clone()] });
        }
        let result: SiteApplied = env
            .request(ManageRequest::SiteSave {
                site,
                revision: None,
                link: env.manager.ssh_link(env.line()).await,
            })
            .await
            .unwrap();
        assert_eq!(result.outcome, ApplyOutcome::Applied);
        assert!(!result.ban_pending, "{}", env.root("fail2ban-client -t 2>&1 || :"));
        let curl =
            format!("curl -s --max-time 1 -o /dev/null -w '%{{http_code}}' -H 'Host: {name}' -H 'X-Forwarded-For: 192.0.2.91' http://security-host/proof");
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(peer(&curl), "200");
        let burst = peer(&format!("for i in 1 2 3 4 5; do {curl} || :; done"));
        assert!(burst.contains("503"), "{burst}");
        if origin {
            eventually("nginx 403", || peer(&curl) == "403");
            assert!(env.root("cat /var/log/nginx/rokan-proxy.test.access.log").contains("192.0.2.91"));
            assert_eq!(peer(&curl.replace("192.0.2.91", "192.0.2.92")), "200");
            eventually("nginx expiry", || peer(&curl) == "200");
            env.root("echo '192.0.2.91 1;' > /etc/nginx/rokan/bans/proxy.test.conf && systemctl reload nginx && systemctl restart fail2ban");
            eventually("expired tickets cleared on fail2ban restart", || {
                env.root("test ! -s /etc/nginx/rokan/bans/proxy.test.conf && echo clean || :").trim() == "clean"
            });
            eventually("nginx after restart", || peer(&curl) == "200");
        } else {
            eventually("HTTP ban", || !connected(80));
            assert!(connected(22));
            unban(env, &ip).await;
            eventually("HTTP unban", || connected(80));
        }
    }
}

async fn ssh_change(env: &Env, ports: Vec<u16>) -> String {
    apply(
        env,
        GuardedChange::Ssh {
            change: SshChange {
                settings: SshSettings {
                    ports,
                    password: false,
                    pubkey: true,
                    root: RootLogin::ProhibitPassword,
                },
                open: vec![],
                close: vec![],
            },
        },
    )
    .await
}
async fn ssh_checks(env: &Env, socket: bool) {
    let state: SecurityState = env.request(ManageRequest::SecurityState).await.unwrap();
    let ssh = state.ssh.unwrap();
    assert_eq!(ssh.socket, if socket { SocketMode::Generator } else { SocketMode::None });
    assert!(ssh.effective.password);
    let published = std::env::var("ROKAN_E2E_NEW_PORT").unwrap().parse().unwrap();
    let id = ssh_change(env, vec![22, 2222]).await;
    assert!(env.manager.reachable(env.line(), Some(published)).await);
    assert!(connected(22) && connected(2222));
    env.request::<()>(ManageRequest::GuardedConfirm { id }).await.unwrap();
    assert!(env.manager.save_ssh_port(env.line(), published).await);
    let _new = env.terminal(2).await;
    assert_eq!(env.manager.ssh_link(env.line()).await.unwrap().port, 2222);
    let id = ssh_change(env, vec![2222]).await;
    assert!(env.manager.reachable(env.line(), Some(published)).await);
    env.request::<()>(ManageRequest::GuardedConfirm { id }).await.unwrap();
    assert!(!connected(22) && connected(2222));
    assert!(env.root("sshd -T").contains("passwordauthentication no"));
    if !socket {
        let id = ssh_change(env, vec![2222, 2223]).await;
        assert!(connected(2223));
        env.root("iptables -I INPUT -p tcp --dport 2223 -j REJECT");
        let blocked = std::env::var("ROKAN_E2E_BLOCKED_PORT").unwrap().parse().unwrap();
        assert!(!env.manager.reachable(env.line(), Some(blocked)).await);
        let deadline = Instant::now() + Duration::from_secs(70);
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let state = firewall(env).await;
            if state.pending.is_none() {
                let last = state.last.unwrap();
                assert_eq!(last.id, id);
                assert!(matches!(last.kind, LastKind::AutoReverted { .. }));
                break;
            }
            assert!(Instant::now() < deadline, "SSH was not reverted");
        }
        env.root("iptables -D INPUT -p tcp --dport 2223 -j REJECT");
        assert!(!connected(2223) && connected(2222));
        assert!(env.manager.reachable(env.line(), Some(published)).await);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "scripts/e2e.sh --run e2e_security_real"]
async fn e2e_security_real() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("root").await;
    env.install(artefact(env.target())).await;
    let ufw = std::env::var("ROKAN_E2E_FIREWALL").unwrap() == "ufw";
    if ufw {
        env.root(
            r#"systemctl stop fail2ban
rm /etc/fail2ban/jail.d/fixture.conf
mv /usr/bin/fail2ban-client /run/fixture-client
printf '%s\n' '#!/bin/sh' 'test -s /etc/fail2ban/jail.d/rokan.local || exit 7' 'mv /run/fixture-client /usr/bin/fail2ban-client' > /usr/local/bin/apt-get
chmod 755 /usr/local/bin/apt-get"#,
        );
        let link = env.manager.ssh_link(env.line()).await.unwrap();
        env.request::<()>(ManageRequest::Package {
            action: PackageAction::Install,
            package: Package::Fail2ban { epel: false },
            link: Some(link.clone()),
        })
        .await
        .unwrap();
        eventually("first fail2ban start", || env.root("fail2ban-client ping 2>/dev/null || :").contains("pong"));
        let deadline = Instant::now() + Duration::from_secs(35);
        let state: SecurityState = loop {
            assert!(Instant::now() < deadline, "installation did not finish");
            match env.request(ManageRequest::SecurityState).await {
                Err(ManageError::Busy) => tokio::time::sleep(Duration::from_millis(200)).await,
                other => break other.unwrap(),
            }
        };
        let Fail2banState::Ready { allow, rules, .. } = state.fail2ban else {
            panic!("installation failed")
        };
        assert!(allow.contains(&link.client));
        assert!(rules.iter().any(|r| r.kind == JailKind::Recidive && r.enabled));
        assert!(
            rules
                .iter()
                .any(|r| r.kind == JailKind::Sshd && r.enabled && r.settings == Some(SecuritySettings::default().sshd))
        );
        assert!(env.root("cat /etc/fail2ban/jail.d/rokan.local").contains("backend = systemd"));
        ssh_bans(&env).await;
        site_bans(&env).await;
    }
    firewall_checks(&env, ufw).await;
    ssh_checks(&env, !ufw).await;
    env.root("systemctl stop fail2ban");
    let stopped: SecurityState = env.request(ManageRequest::SecurityState).await.unwrap();
    assert!(matches!(stopped.fail2ban, Fail2banState::Ready { running: false, .. }));
    assert!(stopped.ssh.is_some());
}
