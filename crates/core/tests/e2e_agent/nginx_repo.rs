//! The only apt origin is the local HTTPS mirror. Downgrades use the same
//! signed index so the failing upgrade must preserve a live, older master.
use super::{Env, TURN, WAIT, artefact, fresh, panel};
use rokan_collect::manage::{ManageRequest, Package, PackageAction};
use rokan_collect::sites::{InstallChunk, InstallFailure, PackageSource, PackageVersion, SiteOverview};
use tokio::{sync::mpsc, time::timeout};

impl Env {
    pub(super) async fn package(&self, package: Package, action: PackageAction, expected: Option<InstallFailure>) -> InstallChunk {
        let link = if matches!(package, Package::Fail2ban { .. }) {
            self.manager.ssh_link(self.line()).await
        } else {
            None
        };
        self.request::<()>(ManageRequest::Package { package, action, link }).await.unwrap();
        let (tx, mut rx) = mpsc::channel(8);
        let stream = self.manager.manage(self.line(), ManageRequest::PackageView, Some(tx));
        let receive = async {
            let mut log = String::new();
            while let Some(body) = rx.recv().await {
                let chunk: InstallChunk = panel::decode(&body).unwrap();
                match &chunk {
                    InstallChunk::Started { package: p, action: a, .. } => assert_eq!((*p, *a), (package, action)),
                    InstallChunk::Output { text } => log.push_str(text),
                    InstallChunk::Done { failure, .. } => {
                        assert_eq!(failure, &expected, "{package:?} {action:?}: {log}");
                        return chunk;
                    }
                    InstallChunk::Slow => {}
                    InstallChunk::Idle => panic!("no package job"),
                }
            }
            panic!("incomplete package job: {log}")
        };
        let (result, done) = timeout(WAIT, async { tokio::join!(stream, receive) }).await.unwrap();
        result.unwrap();
        done
    }

    pub(super) async fn check_nginx(&self, installed: &str, available: &str) {
        let chunk = self.package(Package::Nginx, PackageAction::Check, None).await;
        let InstallChunk::Done { version, .. } = chunk else { unreachable!() };
        assert_eq!(
            version,
            Some(PackageVersion {
                installed: Some(installed.into()),
                available: Some(available.into())
            })
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "scripts/e2e.sh --run e2e_nginx_repo_real"]
async fn e2e_nginx_repo_real() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("root").await;
    env.install(artefact(env.target())).await;
    env.root("cd /srv/keys && cp nginx_signing.key /tmp/original && cat /tmp/foreign.asc >> nginx_signing.key");
    env.package(Package::Nginx, PackageAction::Install, Some(InstallFailure::UntrustedKey)).await;
    env.root("test ! -e /etc/apt/sources.list.d/nginx.list && test ! -e /etc/apt/preferences.d/99nginx && test ! -e /usr/share/keyrings/nginx-archive-keyring.gpg && mv /tmp/original /srv/keys/nginx_signing.key");
    env.package(Package::Nginx, PackageAction::Install, None).await;
    let overview: SiteOverview = env.request(ManageRequest::SiteList).await.unwrap();
    assert_eq!(overview.nginx_source, Some(PackageSource::Official));
    let older = env.root("cat /opt/older");
    let newer = env.root("cat /opt/newer");
    let installed = || env.root("dpkg-query -W -f='${Version}' nginx");
    let binary = || env.root("nginx -v 2>&1");
    let latest = format!("nginx version: nginx/{}", newer.trim().split('-').next().unwrap());
    assert_eq!(installed().trim(), newer.trim());
    assert_eq!(binary().trim(), latest);
    env.root("test -s /etc/apt/preferences.d/99nginx");
    let downgrade = || {
        env.root("apt-get install -y --allow-downgrades nginx=$(cat /opt/older) && systemctl restart nginx");
        assert_eq!(installed().trim(), older.trim());
    };
    downgrade();
    env.check_nginx(older.trim(), newer.trim()).await;
    env.package(Package::Nginx, PackageAction::Update, None).await;
    assert_eq!(installed().trim(), newer.trim());
    assert_eq!(binary().trim(), latest);
    downgrade();
    let pid = || env.root("cat /run/nginx.pid");
    let original = pid();
    env.response("http://localhost/", "", 200, "Welcome to nginx");
    env.root("echo invalid > /etc/nginx/conf.d/invalid.conf");
    env.package(Package::Nginx, PackageAction::Update, Some(InstallFailure::Other)).await;
    assert_eq!(installed().trim(), newer.trim());
    assert_eq!(binary().trim(), latest);
    assert_eq!(pid(), original);
    env.response("http://localhost/", "", 200, "Welcome to nginx");
}
