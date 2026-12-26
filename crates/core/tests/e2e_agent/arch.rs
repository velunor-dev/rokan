//! systemd 262 cannot pin its executor under x86 emulation on Apple Silicon.
//! Use direct sshd and agent processes and exercise the actual offline pacman
//! transactions. Updating ufw upgrades nginx too, without a service restart.
use super::{TURN, env, security};
use rokan_collect::manage::{FirewallChange, FirewallKind, ManageRequest, Package, PackageAction};
use rokan_collect::sites::*;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "scripts/e2e.sh --run e2e_arch_real"]
async fn e2e_arch_real() {
    let _turn = TURN.lock().await;
    let env = env("root", false);
    let _terminal = env.terminal(1).await;
    env.root("mv /srv/repo/nginx-*.pkg.tar.zst /tmp/");
    env.package(Package::Nginx, PackageAction::Install, Some(InstallFailure::Other)).await;
    env.root("cd /srv/repo && repo-remove localrepo.db.tar.gz nginx && pacman -Syy");
    env.package(Package::Nginx, PackageAction::Install, Some(InstallFailure::StaleMirror)).await;
    env.root("cd /srv/repo && mv /tmp/nginx-*.pkg.tar.zst . && repo-add localrepo.db.tar.gz nginx-*.pkg.tar.zst && pacman -Syy");

    env.root("pacman -S --noconfirm nginx && nginx -t");
    let manual: SiteOverview = env.request(ManageRequest::SiteList).await.unwrap();
    assert!(matches!(manual.include, IncludeState::Needed { .. }), "{manual:?}");
    assert_eq!(manual.nginx_source, Some(PackageSource::System));
    assert!(manual.worker_group);

    assert_eq!(security::firewall(&env).await.kind, None);
    let done = env.package(Package::Ufw, PackageAction::Install, None).await;
    assert!(matches!(
        done,
        InstallChunk::Done {
            installed: true,
            enabled: false,
            started: false,
            ..
        }
    ));
    let state = security::firewall(&env).await;
    assert_eq!(state.kind, Some(FirewallKind::Ufw));
    assert!(!state.enabled);
    let id = security::change_firewall(&env, FirewallChange::Enable { allow_ssh: true }).await;
    assert!(env.manager.reachable(env.line(), None).await);
    env.request::<()>(ManageRequest::GuardedConfirm { id }).await.unwrap();
    assert!(security::firewall(&env).await.enabled);

    let current = || env.root("pacman -Q nginx | cut -d' ' -f2");
    let sync = || env.root("sha256sum /var/lib/pacman/sync/localrepo.db");
    let before = sync();
    env.root("cd /srv/repo && cp /srv/next/*.pkg.tar.zst . && repo-add localrepo.db.tar.gz /srv/next/*.pkg.tar.zst");
    let next = env.root("cat /srv/next/version");
    env.check_nginx(current().trim(), next.trim()).await;
    assert_eq!(sync(), before);
    let previous = current();
    env.root("cd /srv/repo && mv nginx-$(cat /srv/next/version)-*.pkg.tar.zst /tmp/");
    env.package(Package::Ufw, PackageAction::Update, Some(InstallFailure::Other)).await;
    assert_eq!(current(), previous);
    env.package(Package::Fail2ban { epel: false }, PackageAction::Install, Some(InstallFailure::UpgradeRequired))
        .await;
    env.root("test ! -e /usr/bin/fail2ban-client && mv /tmp/nginx-*.pkg.tar.zst /srv/repo/");
    env.package(Package::Ufw, PackageAction::Update, None).await;
    assert_eq!(current().trim(), next.trim());
    env.root("grep -F -- '-Syu --noconfirm' /var/log/pacman.log");
    let latest = env.package(Package::Nginx, PackageAction::Check, None).await;
    assert!(matches!(
        latest,
        InstallChunk::Done {
            version: Some(PackageVersion {
                installed: None,
                available: None
            }),
            ..
        }
    ));

    env.root("test ! -e /var/lib/pacman/db.lck && touch /var/lib/pacman/db.lck");
    env.package(Package::Fail2ban { epel: false }, PackageAction::Install, Some(InstallFailure::Locked))
        .await;
    env.root("test -f /var/lib/pacman/db.lck");
}
