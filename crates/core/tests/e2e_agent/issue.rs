//! The disposable systemd host trusts only this run's Pebble endpoint. Check the
//! leaf actually served by nginx, including after a failed deployment and retry.
use super::{Env, TURN, artefact, fresh, sites::site};
use rokan_collect::manage::{
    CertList as Certificates,
    ManageRequest::{self, *},
};
use rokan_collect::sites::*;
use std::time::{Duration, Instant};
use tokio::{sync::mpsc, time::timeout};

const NAME: &str = "issue.example.test";

fn http(renew: Option<String>, site: Option<IssueSite>) -> ManageRequest {
    CertIssue {
        domains: vec![NAME.into()],
        validation: Validation::Http,
        email: None,
        staging: false,
        renew,
        site,
    }
}

impl Env {
    async fn issue(&self, req: ManageRequest) -> IssueState {
        let mixed = matches!(&req,CertIssue{domains,..} if domains.iter().any(|d|d=="fresh.example.test"));
        let dns = matches!(
            req,
            CertIssue {
                validation: Validation::Dns,
                ..
            }
        );
        let id: String = self.request(req).await.unwrap();
        let (tx, mut rx) = mpsc::channel(8);
        let stream = self.manager.manage(self.line(), CertIssueView { id: Some(id.clone()) }, Some(tx));
        let receive = async {
            let mut answered = false;
            while let Some(body) = rx.recv().await {
                let state: IssueState = super::panel::decode(&body).unwrap();
                match state {
                    IssueState::Running { .. } => {}
                    IssueState::WaitingDns { records, .. } => {
                        assert!(dns && !answered);
                        if mixed {
                            assert_eq!(records.len(), 1)
                        } else {
                            assert_eq!(records.len(), 2);
                            assert_ne!(records[0].value, records[1].value);
                        }
                        for record in records {
                            assert_eq!(
                                record.name,
                                if mixed {
                                    "_acme-challenge.fresh.example.test"
                                } else {
                                    "_acme-challenge.dns.example.test"
                                }
                            );
                            let body = serde_json::json!({"host":format!("{}.",record.name),"value":record.value}).to_string();
                            self.docker(
                                "root",
                                "curl -fsS --max-time 5 -H 'Content-Type: application/json' --data-binary @- http://chall:8055/set-txt",
                                body.as_bytes(),
                            );
                        }
                        self.request::<()>(CertIssueContinue { id: id.clone(), abort: false }).await.unwrap();
                        answered = true;
                    }
                    terminal => {
                        if dns && matches!(terminal, IssueState::Done { .. }) {
                            assert!(answered)
                        }
                        return terminal;
                    }
                }
            }
            panic!("issue stream ended without a terminal state")
        };
        let (result, state) = timeout(Duration::from_secs(120), async { tokio::join!(stream, receive) }).await.unwrap();
        result.unwrap();
        state
    }

    fn leaf(&self) -> String {
        self.root("openssl s_client -connect 127.0.0.1:443 -servername issue.example.test </dev/null 2>/dev/null | openssl x509 -noout -serial -issuer")
    }

    fn await_leaf(&self, expected: &str) {
        let end = Instant::now() + Duration::from_secs(5);
        while self.leaf() != expected {
            assert!(Instant::now() < end, "nginx has not switched certificates");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh --run e2e_issue_real"]
async fn e2e_issue_real() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("nopass").await;
    env.root("test -s /etc/pebble.crt && test -f /etc/systemd/system/rokan-agent.service.d/pebble.conf");
    env.install(artefact(env.target())).await;
    env.root("echo 'server { listen 80; server_name blocked.example.test; return 301 https://blocked.example.test; }' >/etc/nginx/conf.d/blocked.conf && nginx -s reload");
    env.response("http://blocked.example.test/", "", 301, "Location:");
    let mut blocked = http(None, None);
    if let CertIssue { domains, .. } = &mut blocked {
        domains[0] = "blocked.example.test".into()
    }
    assert!(matches!(
        env.issue(blocked).await,
        IssueState::Failed {
            reason: IssueFault::Probe { status: Some(301), .. }
        }
    ));
    env.root("test ! -e /etc/nginx/rokan/acme/production/account.json");

    let mut web = site(NAME, SiteType::Static);
    web.root = Some(format!("/var/www/{NAME}"));
    web.index.push("index.html".into());
    let revision = env.save_site(&web, None).await;
    env.response("http://issue.example.test/", "", 200, "Site ready.");
    let bind = IssueSite {
        name: NAME.into(),
        revision,
        port: 443,
        redirect: true,
        http2: true,
        hsts: true,
    };
    let result = env.issue(http(None, Some(bind))).await;
    let IssueState::Done {
        cert,
        bound: Some(BindOutcome::Bound),
        staging: false,
    } = result
    else {
        panic!("file issuance: {result:?}")
    };
    env.response("http://issue.example.test/", "", 301, "https://issue.example.test/");
    env.root("echo renewal >/var/www/rokan-acme/.well-known/acme-challenge/proof");
    env.response("http://issue.example.test/.well-known/acme-challenge/proof", "", 200, "renewal");
    env.root("rm /var/www/rokan-acme/.well-known/acme-challenge/proof");
    let reply = env.response("https://issue.example.test/", "", 200, "Site ready.");
    assert!(reply.to_ascii_lowercase().contains("strict-transport-security: max-age=31536000"));
    let initial = env.leaf();
    assert!(initial.contains("Pebble"));
    env.root("curl -fsS --cacert /etc/pebble.crt https://pebble:15000/roots/0 >/tmp/issuer.pem && curl -fsS --cacert /tmp/issuer.pem --resolve issue.example.test:443:127.0.0.1 https://issue.example.test/ >/dev/null");

    let dns = env
        .issue(CertIssue {
            domains: vec!["dns.example.test".into(), "*.dns.example.test".into()],
            validation: Validation::Dns,
            email: None,
            staging: false,
            renew: None,
            site: None,
        })
        .await;
    let IssueState::Done { cert: dns_id, .. } = dns else {
        panic!("DNS issuance: {dns:?}")
    };
    let list: Certificates = env.request(CertList).await.unwrap();
    let dns_cert = list.certs.iter().find(|c| c.rokan.as_ref().is_some_and(|r| r.id == dns_id)).unwrap();
    assert!(dns_cert.names.iter().any(|n| n == "*.dns.example.test"));
    assert!(dns_cert.names.iter().any(|n| n == "dns.example.test"));

    let mixed = env
        .issue(CertIssue {
            domains: vec!["dns.example.test".into(), "fresh.example.test".into()],
            validation: Validation::Dns,
            email: None,
            staging: false,
            renew: None,
            site: None,
        })
        .await;
    assert!(matches!(mixed, IssueState::Done { .. }));
    let renew = http(Some(cert.clone()), None);
    let done = IssueState::Done {
        cert: cert.clone(),
        staging: false,
        bound: None,
    };
    assert_eq!(env.issue(renew.clone()).await, done);
    let dir = format!("/etc/nginx/rokan/certs/{cert}");
    let renewed = env.root(&format!("openssl x509 -in {dir}/fullchain.pem -noout -serial -issuer"));
    assert_ne!(initial.lines().next(), renewed.lines().next());
    env.await_leaf(&renewed);
    env.root("echo 'invalid_directive;' >/etc/nginx/conf.d/broken.conf");
    let pending = env.issue(renew).await;
    assert!(matches!(&pending,IssueState::Issued{cert:id,..} if *id==cert), "{pending:?}");
    assert_eq!(env.leaf(), renewed);
    let signed = env.root(&format!("openssl x509 -in {dir}/pending/fullchain.pem -noout -serial -issuer"));
    assert_ne!(signed, renewed);
    env.root("rm /etc/nginx/conf.d/broken.conf && mv /etc/pebble.crt /tmp/pebble.off");
    assert_eq!(env.issue(CertIssueDeploy { cert }).await, done);
    env.await_leaf(&signed);
}
