//! Isolated CA signs the CSR submitted over TLS. No test can reach a public
//! directory. Failure messages never include requests or key material.
use super::{
    sites::{proxy, save, writable},
    *,
};
use crate::manage::acme;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rokan_collect::sites::*;
use serde_json::{Value, json};
use std::{net::TcpListener, os::unix::fs::MetadataExt, process::Command};

fn issue(validation: Validation, wildcard: bool, renew: Option<String>, site: Option<IssueSite>) -> ManageRequest {
    let mut domains = vec!["example.org".into()];
    if wildcard {
        domains.push("*.example.org".into())
    }
    ManageRequest::CertIssue {
        domains,
        validation,
        email: None,
        staging: false,
        renew,
        site,
    }
}
fn start(f: &Fixture, r: ManageRequest) -> String {
    let ManageReply::Data { data, .. } = ManageReply::<String>::decode(&f.request(r)).unwrap() else {
        panic!("start failed")
    };
    assert_eq!(data.len(), 32);
    data
}
fn view(f: &Fixture) -> IssueState {
    let mut stream = f.stream("manage.cert_issue_view", "{}");
    loop {
        let bytes = frame(&mut stream);
        let text = std::str::from_utf8(&bytes).unwrap();
        for forbidden in ["PRIVATE KEY", "protected", "signature", "sentinel-token"] {
            assert!(!text.contains(forbidden))
        }
        let ManageReply::Data { data, .. } = ManageReply::<IssueState>::decode(&bytes).unwrap() else {
            panic!("view failed")
        };
        if !matches!(data, IssueState::Running { .. }) {
            if !matches!(data, IssueState::WaitingDns { .. }) {
                assert!(frame(&mut stream).is_empty());
            }
            return data;
        }
    }
}
fn proceed(f: &Fixture, id: String, abort: bool) {
    assert!(matches!(
        ManageReply::<()>::decode(&f.request(ManageRequest::CertIssueContinue { id, abort })),
        Ok(ManageReply::Data { .. })
    ));
}
fn http(f: &mut Fixture, code: u16) {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let manager = &mut f.server_mut().manager;
    manager.probe_port = socket.local_addr().unwrap().port();
    let root = manager.www.join("rokan-acme");
    std::thread::spawn(move || {
        let mut reader = BufReader::new(socket.accept().unwrap().0);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let file = root.join(&line.split_whitespace().nth(1).unwrap()[1..]);
        assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o644);
        let mut host = false;
        for h in reader.by_ref().lines() {
            let h = h.unwrap();
            if h.is_empty() {
                break;
            }
            host |= h == "Host: example.org";
        }
        assert!(host);
        let body = if code == 200 {
            fs::read_to_string(file).unwrap()
        } else {
            "unknown".repeat(80)
        };
        // In one write: the client can hang up on an error status without reading the body.
        let reply = format!("HTTP/1.1 {code} reply\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        reader.get_mut().write_all(reply.as_bytes()).unwrap();
    });
}
fn authority(f: &mut Fixture, wildcard: bool, count: usize) {
    let mut responded = false;
    let root = f.server.manager.www.join("rokan-acme/.well-known/acme-challenge");
    let dir = f.dir.path().to_owned();
    let (base, roots) = acme::server::serve(count, move |base, path, body| {
        let mut headers = String::new();
        let reply = match path {
            "/dir" => json!({"newAccount":format!("{base}/account"),"newNonce":format!("{base}/nonce"),"newOrder":format!("{base}/new")}),
            "/account" => {
                headers = format!("Location: {base}/kid\r\n");
                json!({})
            }
            "/new" => {
                responded = false;
                headers = format!("Location: {base}/order\r\n");
                let mut auth = vec![format!("{base}/root")];
                if wildcard {
                    auth.push(format!("{base}/wild"))
                }
                json!({"status":"pending","authorizations":auth,"finalize":format!("{base}/finalize")})
            }
            "/root" | "/wild" => {
                json!({"identifier":{"type":"dns","value":"example.org"},"wildcard":path=="/wild","status":if responded{"valid"}else{"pending"},"challenges":[{"type":if wildcard{"dns-01"}else{"http-01"},"token":if path=="/wild"{"sentinel-token-two"}else{"sentinel-token-one"},"url":format!("{base}/check")}]})
            }
            "/check" => {
                assert_eq!(root.join("sentinel-token-one").exists(), !wildcard);
                responded = true;
                json!({"status":"pending"})
            }
            "/order" => json!({"status":"ready"}),
            "/finalize" => {
                let jws: Value = serde_json::from_slice(body).unwrap();
                let payload: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(jws["payload"].as_str().unwrap()).unwrap()).unwrap();
                let csr = URL_SAFE_NO_PAD.decode(payload["csr"].as_str().unwrap()).unwrap();

                fs::write(dir.join("request.der"), csr).unwrap();
                let intermediate = dir.join("intermediate.pem").exists();
                for args in [
                    &[
                        "req",
                        "-new",
                        "-x509",
                        "-newkey",
                        "ec",
                        "-pkeyopt",
                        "ec_paramgen_curve:P-256",
                        "-nodes",
                        "-subj",
                        "/CN=Test",
                        "-keyout",
                        "ca.key",
                        "-out",
                        "ca.pem",
                    ][..],
                    &[
                        "x509",
                        "-req",
                        "-in",
                        "request.der",
                        "-inform",
                        "DER",
                        "-CA",
                        if intermediate { "intermediate.pem" } else { "ca.pem" },
                        "-CAkey",
                        if intermediate { "intermediate.key" } else { "ca.key" },
                        "-copy_extensions",
                        "copy",
                        "-out",
                        "cert.pem",
                    ],
                ] {
                    if args[0] == "req" && dir.join("ca.pem").exists() {
                        continue;
                    }
                    assert!(Command::new("openssl").args(args).current_dir(&dir).output().unwrap().status.success())
                }
                json!({"status":"valid","certificate":format!("{base}/cert")})
            }
            "/cert" => {
                if fs::remove_file(dir.join("fail-download")).is_ok() {
                    return "HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\n\r\n".to_owned();
                }
                if fs::remove_file(dir.join("fail-write")).is_ok() {
                    let certs = dir.join("etc/nginx/rokan/certs");
                    let pending = fs::read_dir(certs).unwrap().next().unwrap().unwrap().path().join("pending");
                    fs::create_dir(pending.join("fullchain.pem")).unwrap();
                }
                Value::String(fs::read_to_string(dir.join("cert.pem")).unwrap())
            }
            _ => panic!("unexpected CA path"),
        };
        let data = match reply {
            Value::String(s) => s,
            _ => reply.to_string(),
        };
        format!(
            "HTTP/1.1 200 OK\r\nReplay-Nonce: nonce\r\n{headers}Content-Length: {}\r\n\r\n{data}",
            data.len()
        )
    });
    f.server_mut().manager.test_ca = Some((format!("{base}/dir"), roots));
}
#[test]
fn probe_stops_before_ca_and_removes_files() {
    for code in [301, 404] {
        let mut f = writable();
        http(&mut f, code);
        start(&f, issue(Validation::Http, false, None, None));
        assert!(matches!(view(&f),IssueState::Failed{reason:IssueFault::Probe{status:Some(s),body,..}} if s==code&&body.len()==200));
        assert_eq!(
            fs::read_dir(f.server.manager.www.join("rokan-acme/.well-known/acme-challenge"))
                .unwrap()
                .count(),
            0
        );
    }
    let f = writable();
    start(&f, issue(Validation::Http, true, None, None));
    assert_eq!(
        view(&f),
        IssueState::Failed {
            reason: IssueFault::WildcardNeedsDns
        }
    );
}
#[test]
fn dns_wait_is_owned_and_expires() {
    for timeout in [false, true] {
        let mut f = writable();
        authority(&mut f, true, 5);
        if timeout {
            f.server_mut().manager.dns_wait = Duration::ZERO
        }
        let req = issue(Validation::Dns, true, None, None);
        let id = start(&f, req.clone());
        if !timeout {
            let IssueState::WaitingDns { records, .. } = view(&f) else {
                panic!("missing DNS records")
            };
            assert_eq!(records.len(), 2);
            assert_eq!(records[0].name, "_acme-challenge.example.org");
            assert_eq!(records[0].name, records[1].name);
            assert_ne!(records[0].value, records[1].value);
            assert_eq!(error(&f.request(req)), ManageError::Busy);
            assert_eq!(acme::renew::check(&f.server.manager, crate::now()), Err(ManageError::Busy));
            let mut head = String::new();
            f.stream("agent.upgrade", "{}").read_line(&mut head).unwrap();
            assert_eq!(head, "error busy\n");
            assert_eq!(
                error(&f.request(ManageRequest::CertIssueContinue {
                    id: "wrong".into(),
                    abort: true
                })),
                ManageError::NotFound
            );
            proceed(&f, id, true);
        }
        assert_eq!(
            view(&f),
            IssueState::Failed {
                reason: if timeout { IssueFault::DnsTimeout } else { IssueFault::Aborted }
            }
        );
        assert!(fs::read_dir(f.root().join("rokan/certs")).unwrap().next().is_none());
    }
}
fn run_http(f: &mut Fixture, site: Option<IssueSite>, renew: Option<String>) -> IssueState {
    if f.server.manager.test_ca.is_none() {
        authority(f, false, 9);
    }
    http(f, 200);
    start(f, issue(Validation::Http, false, renew, site));
    view(f)
}
#[test]
fn binding_checks_revision_and_renewal_keeps_old_chain() {
    let mut f = writable();
    save(&f, proxy(), None).unwrap();
    let state = run_http(
        &mut f,
        Some(IssueSite {
            port: 8443,
            redirect: true,
            hsts: true,
            http2: true,
            name: "web".into(),
            revision: 7,
        }),
        None,
    );
    let IssueState::Done {
        cert,
        bound: Some(BindOutcome::Conflict),
        ..
    } = state
    else {
        panic!("{state:?}")
    };
    let dir = f.root().join("rokan/certs").join(&cert);
    assert_eq!(dir.join("privkey.pem").metadata().unwrap().mode() & 0o777, 0o600);
    assert_eq!(f.root().join("rokan/acme/production/account.key").metadata().unwrap().mode() & 0o777, 0o600);
    assert!(!fs::read_to_string(f.root().join("conf.d/rokan-web.conf")).unwrap().contains("ssl_certificate"));
    let chain = fs::read(dir.join("fullchain.pem")).unwrap();
    http(&mut f, 404);
    start(&f, issue(Validation::Http, false, Some(cert.clone()), None));
    assert!(matches!(
        view(&f),
        IssueState::Failed {
            reason: IssueFault::Probe { .. }
        }
    ));
    assert_eq!(chain, fs::read(dir.join("fullchain.pem")).unwrap());
    let meta = crate::manage::certs::store::metadata(&dir).unwrap().issued.unwrap();
    let attempt = meta.last_attempt.unwrap();
    assert!(!attempt.ok && meta.next_attempt.unwrap() >= attempt.at + 86400);
}
#[test]
fn restarted_before_signing_cleans_challenge() {
    let f = writable();
    let m = &f.server.manager;
    let dir = f.root().join("rokan");
    fs::create_dir_all(dir.join("acme")).unwrap();
    fs::create_dir_all(dir.join("certs/ab/pending")).unwrap();
    let path = m.www.join("rokan-acme/.well-known/acme-challenge");
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("probe"), "value").unwrap();
    fs::write(dir.join("acme/challenges.json"), r#"["probe"]"#).unwrap();
    fs::write(
        dir.join("acme/task.json"),
        serde_json::to_vec(&("id", "ab", IssueState::Running { step: IssueStep::Validate })).unwrap(),
    )
    .unwrap();
    acme::recover(m);
    assert_eq!(view(&f), IssueState::Failed { reason: IssueFault::Restarted });
    assert!(!path.join("probe").exists() && !dir.join("certs/ab/pending").exists());
}
#[test]
fn retry_deployment_after_restart_without_ca() {
    let mut f = writable();
    save(&f, proxy(), None).unwrap();
    authority(&mut f, false, 17);
    fs::write(f.dir.path().join("reject"), "").unwrap();
    let state = run_http(
        &mut f,
        Some(IssueSite {
            port: 8443,
            redirect: true,
            hsts: true,
            http2: true,
            name: "web".into(),
            revision: 1,
        }),
        None,
    );
    let IssueState::Issued { cert, .. } = state else { panic!("{state:?}") };
    fs::remove_file(f.dir.path().join("reject")).unwrap();
    fs::write(
        f.dir.path().join("listeners"),
        "LISTEN 0 128 *:80 *:* users:((\"nginx\",pid=1,fd=2))\nLISTEN 0 128 *:8443 *:* users:((\"nginx\",pid=1,fd=2))\n",
    )
    .unwrap();
    fs::write(
        f.dir.path().join("etc/nginx/rokan/acme/task.json"),
        serde_json::to_vec(&("id", &cert, IssueState::Running { step: IssueStep::Deploy })).unwrap(),
    )
    .unwrap();
    let m = &mut f.server_mut().manager;
    m.issue = Arc::default();
    acme::recover(m);
    assert!(matches!(
        view(&f),
        IssueState::Issued {
            deploy: DeployFault::Restarted,
            ..
        }
    ));
    start(&f, ManageRequest::CertIssueDeploy { cert: cert.clone() });
    assert_eq!(
        view(&f),
        IssueState::Done {
            cert: cert.clone(),
            bound: Some(BindOutcome::Bound),
            staging: false
        }
    );
    let path = f.root().join("rokan/certs").join(&cert).join("fullchain.pem");
    let config = fs::read_to_string(f.root().join("conf.d/rokan-web.conf")).unwrap();
    let (http, https) = config.split_once("listen 8443 ssl http2;").unwrap();
    assert!(http.contains("location ^~ /.well-known/acme-challenge/ {"));
    assert!(http.contains("location / {\n        return 301 https://$host:8443$request_uri;"));
    assert!(https.contains("Strict-Transport-Security"));
    let before = fs::read(&path).unwrap();
    fs::write(f.dir.path().join("reject"), "").unwrap();
    assert!(matches!(run_http(&mut f, None, Some(cert.clone())), IssueState::Issued { .. }));
    assert_eq!(fs::read(&path).unwrap(), before);
    fs::remove_file(f.dir.path().join("reject")).unwrap();
    start(&f, ManageRequest::CertIssueDeploy { cert: cert.clone() });
    assert_eq!(
        view(&f),
        IssueState::Done {
            cert,
            bound: None,
            staging: false
        }
    );
    assert_ne!(fs::read(&path).unwrap(), before);
}

#[test]
fn staging_dns_continues_without_publishing() {
    let mut f = writable();
    authority(&mut f, true, 12);
    let mut req = issue(Validation::Dns, true, None, None);
    if let ManageRequest::CertIssue { staging, .. } = &mut req {
        *staging = true
    }
    let id = start(&f, req);
    assert!(matches!(view(&f), IssueState::WaitingDns { .. }));
    proceed(&f, id, false);
    assert_eq!(
        view(&f),
        IssueState::Done {
            cert: String::new(),
            staging: true,
            bound: None
        }
    );
    assert!(f.root().join("rokan/acme/staging/account.key").exists());
    assert!(!f.root().join("rokan/acme/production").exists());
    assert!(!f.root().join("rokan/certs").exists());
}

#[test]
fn daily_check_attempts_http_when_due() {
    let mut f = writable();
    fs::write(f.root().join("conf.d/manual.conf"), "server { listen 127.0.0.1:80; server_name Example.ORG; }").unwrap();
    let IssueState::Done { cert, .. } = run_http(&mut f, None, None) else {
        panic!("issuance failed")
    };
    let dir = f.root().join("rokan/certs").join(&cert);
    let leaf = crate::manage::certs::x509::read(&dir.join("fullchain.pem")).unwrap();
    acme::renew::check(&f.server.manager, leaf.not_before).unwrap();
    assert!(matches!(view(&f), IssueState::Done { .. }));
    http(&mut f, 404);
    acme::renew::check(&f.server.manager, leaf.not_after - 1).unwrap();
    assert!(matches!(
        view(&f),
        IssueState::Failed {
            reason: IssueFault::Probe { .. }
        }
    ));
    let meta = crate::manage::certs::store::metadata(&dir).unwrap();
    assert!(!meta.issued.unwrap().last_attempt.unwrap().ok);
}

#[test]
fn default_server_200_cannot_authorize_an_unconfigured_domain() {
    let mut f = writable();
    fs::write(
        f.root().join("conf.d/default.conf"),
        "server { listen 80 default_server; server_name _; } server { listen 443; server_name example.org; }",
    )
    .unwrap();
    assert!(matches!(run_http(&mut f,None,None), IssueState::Failed{reason:IssueFault::Probe{domain,..}} if domain=="example.org"));
    assert!(!f.root().join("rokan/acme/production").exists());
}

fn recover_download(failure: &str, restart: bool) {
    let mut f = writable();
    save(&f, proxy(), None).unwrap();
    authority(&mut f, false, 11);
    fs::write(f.dir.path().join(failure), "").unwrap();
    let state = run_http(&mut f, None, None);
    let IssueState::Issued { cert, .. } = state else {
        panic!("lost valid order: {state:?}")
    };
    let pending = f.root().join("rokan/certs").join(&cert).join("pending");
    assert!(pending.join("privkey.pem").is_file());
    assert!(pending.join("order.json").is_file());
    if failure == "fail-write" {
        fs::remove_dir(pending.join("fullchain.pem")).unwrap();
    }
    if restart {
        fs::write(
            f.root().join("rokan/acme/task.json"),
            serde_json::to_vec(&("id", &cert, IssueState::Running { step: IssueStep::Download })).unwrap(),
        )
        .unwrap();
        let m = &mut f.server_mut().manager;
        m.issue = Arc::default();
        acme::recover(m);
        assert!(matches!(view(&f), IssueState::Issued { .. }));
    }
    start(&f, ManageRequest::CertIssueDeploy { cert: cert.clone() });
    assert!(matches!(view(&f),IssueState::Done{cert:id,..} if id==cert));
    assert!(!pending.exists());
}
#[test]
fn retry_failed_download() {
    recover_download("fail-download", false)
}
#[test]
fn retry_failed_chain_write() {
    recover_download("fail-write", false)
}
#[test]
fn restart_after_valid_order() {
    recover_download("fail-download", true)
}

#[test]
fn pending_survives_another_order_and_reconnect() {
    let mut f = writable();
    save(&f, proxy(), None).unwrap();
    authority(&mut f, false, 17);
    fs::write(f.dir.path().join("reject"), "").unwrap();
    let state = run_http(
        &mut f,
        Some(IssueSite {
            name: "web".into(),
            revision: 1,
            port: 443,
            redirect: false,
            hsts: false,
            http2: false,
        }),
        None,
    );
    let IssueState::Issued { cert, .. } = state else { panic!("missing pending") };
    fs::remove_file(f.dir.path().join("reject")).unwrap();
    let dir = f.root().join("rokan/certs").join(&cert);
    for file in ["meta.json", "fullchain.pem", "privkey.pem"] {
        if dir.join(file).exists() {
            fs::remove_file(dir.join(file)).unwrap()
        }
    }
    assert!(matches!(run_http(&mut f, None, None), IssueState::Done { .. }));
    f.server_mut().manager.issue = Arc::default();
    let list = crate::manage::certs::list(&f.server.manager).unwrap();
    assert!(list.certs.iter().any(|c| c.rokan.as_ref().is_some_and(|r| r.id == cert)));
    assert!(list.pending.iter().any(|p| p.cert == cert));
    fs::write(
        f.dir.path().join("listeners"),
        "LISTEN 0 128 *:80 *:* users:((\"nginx\",pid=1,fd=2))\nLISTEN 0 128 *:443 *:* users:((\"nginx\",pid=1,fd=2))\n",
    )
    .unwrap();
    start(&f, ManageRequest::CertIssueDeploy { cert });
    assert!(matches!(view(&f), IssueState::Done { .. }));
}

#[test]
fn production_rejects_missing_intermediate_before_replacing() {
    let mut f = writable();
    save(&f, proxy(), None).unwrap();
    authority(&mut f, false, 19);
    let IssueState::Done { cert, .. } = run_http(&mut f, None, None) else {
        panic!("initial")
    };
    let dir = f.root().join("rokan/certs").join(&cert);
    let old = fs::read(dir.join("fullchain.pem")).unwrap();
    let ca = f.dir.path();
    fs::write(ca.join("extensions"), "basicConstraints=critical,CA:TRUE\nkeyUsage=keyCertSign\n").unwrap();
    for args in [
        "req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj /CN=Intermediate -keyout intermediate.key -out intermediate.csr",
        "x509 -req -in intermediate.csr -CA ca.pem -CAkey ca.key -extfile extensions -out intermediate.pem",
    ] {
        assert!(
            Command::new("openssl")
                .args(args.split_whitespace())
                .current_dir(ca)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let state = run_http(&mut f, None, Some(cert.clone()));
    assert!(matches!(
        state,
        IssueState::Issued {
            deploy: DeployFault::Download,
            ..
        }
    ));
    assert_eq!(old, fs::read(dir.join("fullchain.pem")).unwrap());
    let ca = f.dir.path();
    let full = fs::read_to_string(ca.join("cert.pem")).unwrap() + &fs::read_to_string(ca.join("intermediate.pem")).unwrap();
    fs::write(ca.join("cert.pem"), &full).unwrap();
    start(&f, ManageRequest::CertIssueDeploy { cert });
    assert!(matches!(view(&f), IssueState::Done { .. }));
    assert_eq!(full, fs::read_to_string(dir.join("fullchain.pem")).unwrap());
}

#[test]
fn close_site_during_probe_keeps_signed_certificate_without_binding() {
    let mut f = writable();
    save(&f, proxy(), None).unwrap();
    authority(&mut f, false, 9);
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    f.server_mut().manager.probe_port = socket.local_addr().unwrap().port();
    let site = IssueSite {
        name: "web".into(),
        revision: 1,
        port: 443,
        redirect: true,
        hsts: false,
        http2: true,
    };
    let id = start(&f, issue(Validation::Http, false, None, Some(site)));
    let mut reader = BufReader::new(socket.accept().unwrap().0);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let file = f.server.manager.www.join("rokan-acme").join(&line.split_whitespace().nth(1).unwrap()[1..]);
    let body = fs::read_to_string(file).unwrap();
    for line in reader.by_ref().lines() {
        if line.unwrap().is_empty() {
            break;
        }
    }
    let result = f.request(ManageRequest::CertIssueContinue { id, abort: true });
    write!(reader.get_mut(), "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    drop(reader);
    let state = view(&f);
    assert!(matches!(state, IssueState::Done { bound: None, .. }));
    assert!(matches!(ManageReply::<()>::decode(&result), Ok(ManageReply::Data { .. })));
    assert_eq!(crate::manage::certs::list(&f.server.manager).unwrap().certs.len(), 1);
    assert!(!fs::read_to_string(f.root().join("conf.d/rokan-web.conf")).unwrap().contains("ssl_certificate"));
}
