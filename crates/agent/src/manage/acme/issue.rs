//! The current task number is a capability and is never part of a view frame.
//! Persist a running marker before acknowledging a start. Publishing the pending
//! order URL before finalization lets a retry retrieve the chain even if the
//! certificate URL or chain could not be persisted. Never repeat finalization.
//! An abort during file issuance withdraws only the optional binding. Serialize
//! it with plan persistence and close that window before deploying.
//! The nginx lock covers reservation and deployment, never network or DNS waits.
use super::{
    Client,
    jws::{AccountKey, thumbprint},
};
use crate::{
    manage::{
        Manager, Operation, Reply,
        certs::store,
        files::{create_new, dir_mode, trusted, under_parent, write_mode},
        nginx,
        sites::{self, apply},
    },
    serve::lock,
};
use IssueFault::*;
use IssueState::*;
use ring::rand::{SecureRandom, SystemRandom};
use rokan_collect::{
    manage::{ManageError, ManageReply, ManageRequest},
    sites::*,
};
use rokan_https::{Method, Request};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
use store::metadata;
use x509_cert::der::pem;

type Saved = (String, String, IssueState);
type Download = (String, Option<String>);
type Result<T, E = IssueFault> = std::result::Result<T, E>;
pub(crate) struct Task {
    id: String,
    cert: String,
    state: Mutex<IssueState>,
    signal: Mutex<Option<mpsc::Sender<bool>>>,
    site: Mutex<Option<IssueSite>>,
}
impl Task {
    fn step(&self, step: IssueStep) {
        *lock(&self.state) = Running { step };
    }
    fn wait(&self, records: Vec<DnsRecord>, timeout: Duration) -> Result<()> {
        if timeout.is_zero() {
            return Err(DnsTimeout);
        }
        let (tx, rx) = mpsc::channel();
        *lock(&self.signal) = Some(tx);
        *lock(&self.state) = WaitingDns {
            records,
            deadline: crate::now() + timeout.as_secs(),
        };
        let action = rx.recv_timeout(timeout);
        lock(&self.signal).take();
        match action {
            Ok(false) => Ok(()),
            Ok(true) => Err(Aborted),
            Err(_) => Err(DnsTimeout),
        }
    }
    fn save(&self, m: &Manager, state: &IssueState) -> Result<()> {
        let bytes = serde_json::to_vec(&(&self.id, &self.cert, state)).map_err(|_| Storage)?;
        write(&home(m).join("task.json"), &bytes)
    }
}
fn home(m: &Manager) -> PathBuf {
    apply::root(m).join("acme")
}
fn challenges(m: &Manager) -> PathBuf {
    m.www.join("rokan-acme/.well-known/acme-challenge")
}
fn write(path: &Path, data: &[u8]) -> Result<()> {
    write_mode(path, data, 0o600, None).map_err(|_| Storage)
}
fn random() -> Result<String, ManageError> {
    let mut data = [0; 16];
    SystemRandom::new().fill(&mut data).map_err(|_| ManageError::UNAVAILABLE)?;
    Ok(hex::encode(data))
}
fn saved(m: &Manager) -> Option<Saved> {
    trusted(&home(m)).ok()?;
    serde_json::from_slice(&fs::read(home(m).join("task.json")).ok()?).ok()
}
fn valid_domain(domain: &str) -> bool {
    let name = domain.strip_prefix("*.").unwrap_or(domain);
    name.len() <= 253
        && name.contains('.')
        && name.parse::<std::net::IpAddr>().is_err()
        && name
            .split('.')
            .all(|l| (1..=63).contains(&l.len()) && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}
pub(crate) fn start(m: &Manager, mut request: ManageRequest) -> Result<String, ManageError> {
    m.limits.check()?;
    if m.issue.running() {
        return Err(ManageError::Busy);
    }
    let mut step = IssueStep::Account;
    let cert = match &mut request {
        ManageRequest::CertIssue {
            domains,
            renew,
            validation,
            site,
            staging,
            email,
        } => {
            if *validation == Validation::Http {
                step = IssueStep::Probe
            }
            if site
                .as_ref()
                .is_some_and(|s| !valid_name(&s.name) || renew.is_some() || *validation != Validation::Http)
                || email
                    .as_ref()
                    .is_some_and(|e| e.len() > 254 || !e.contains('@') || e.chars().any(|c| c.is_whitespace() || c.is_control()))
            {
                return Err(ManageError::Invalid);
            }
            for d in domains.iter_mut() {
                *d = domain_key(d)
            }
            let id = if let Some(id) = renew {
                let dir = store::directory(m, id)?;
                let meta = metadata(&dir)?;
                if meta.issued.is_none_or(|i| i.validation != *validation) || meta.domains != *domains || *staging {
                    return Err(ManageError::Conflict);
                }
                id.clone()
            } else {
                random()?
            };
            if domains.is_empty() || domains.len() > 100 || domains.iter().enumerate().any(|(i, d)| !valid_domain(d) || domains[..i].contains(d)) {
                return Err(ManageError::Invalid);
            }
            id
        }
        ManageRequest::CertIssueDeploy { cert } => {
            let dir = store::directory(m, cert)?;
            trusted(&dir).map_err(|_| ManageError::NotFound)?;
            step = match store::pending(&dir).ok_or(ManageError::NotFound)? {
                DeployFault::Download => IssueStep::Download,
                _ => IssueStep::Deploy,
            };
            cert.clone()
        }
        _ => return Err(ManageError::Invalid),
    };
    let id = random()?;
    let site = match &mut request {
        ManageRequest::CertIssue { site, .. } => site.take(),
        ManageRequest::CertIssueDeploy { cert } => store::plan(&store::directory(m, cert)?.join("pending"))?.1,
        _ => None,
    };
    let task = Arc::new(Task {
        site: Mutex::new(site),
        id: id.clone(),
        cert,
        state: Mutex::new(Running { step }),
        signal: Mutex::default(),
    });
    let manager = m.clone();
    let (tx, rx) = mpsc::channel();
    m.issue.start(&m.limits, task.clone(), move |_| {
        let init = dir_mode(&apply::root(&manager), 0o755, None)
            .and_then(|()| dir_mode(&home(&manager), 0o700, None))
            .map_err(|_| Storage)
            .and_then(|()| task.save(&manager, &Running { step }));
        let _ = tx.send(init.is_ok());
        let state = match init.and_then(|()| execute(&manager, &task, request)) {
            Ok(s) => s,
            Err(reason) => Failed { reason },
        };
        if task.save(&manager, &state).is_ok()
            && matches!(state, Done { staging: false, .. })
            && let Ok(dir) = store::directory(&manager, &task.cert)
        {
            let _ = discard(&dir.join("pending"));
        }
        *lock(&task.state) = state;
        task
    })?;
    if rx.recv() != Ok(true) {
        return Err(ManageError::UNAVAILABLE);
    }
    Ok(id)
}
pub(crate) fn resume(m: &Manager, id: &str, abort: bool) -> Result<(), ManageError> {
    let task = m.issue.started().filter(|task| task.id == id).ok_or(ManageError::NotFound)?;
    let mut state = lock(&task.state);
    if abort && matches!(*state, Running{step} if step!=IssueStep::Deploy) {
        let mut site = lock(&task.site);
        if site.is_none() {
            return Err(ManageError::Conflict);
        }
        let pending = store::directory(m, &task.cert)?.join("pending");
        let path = pending.join("meta.json");
        if path.try_exists().map_err(super::super::file_error)? {
            let (meta, _) = store::plan(&pending)?;
            write(&path, &serde_json::to_vec(&(meta, None::<IssueSite>)).map_err(|_| ManageError::Invalid)?).map_err(|_| ManageError::UNAVAILABLE)?;
        }
        *site = None;
        return Ok(());
    }
    if !matches!(*state, WaitingDns { .. }) {
        return Err(ManageError::Conflict);
    }
    lock(&task.signal)
        .take()
        .ok_or(ManageError::Conflict)?
        .send(abort)
        .map_err(|_| ManageError::Conflict)?;
    *state = Running { step: IssueStep::Validate };
    Ok(())
}
pub(crate) fn view(op: &mut Operation<'_>, id: Option<&str>) -> Reply {
    let current = op.manager.issue.started();
    let (known, state) = match current.as_ref() {
        Some(t) => (t.id.clone(), lock(&t.state).clone()),
        None => saved(op.manager).map(|(i, _, s)| (i, s)).unwrap_or((String::new(), Idle)),
    };
    if id.is_some_and(|id| id != known || known.is_empty()) {
        return Err(ManageError::NotFound);
    }
    let mut last = None;
    loop {
        let data = current.as_ref().map_or_else(|| state.clone(), |t| lock(&t.state).clone());
        let active = matches!(data, Running { .. } | WaitingDns { .. });
        if last.as_ref() != Some(&data) {
            op.chunk(&ManageReply::Data { data: &data, truncated: false }.encode()?)?;
            last = Some(data);
        }
        if !active {
            return Ok(vec![]);
        }
        std::thread::sleep(Duration::from_millis(50));
        op.check()?;
    }
}

#[cfg(all(feature = "net-test", not(test)))]
pub(crate) fn test_roots() -> Result<rustls::RootCertStore> {
    use rustls::pki_types::{CertificateDer, pem::PemObject};
    let mut test_roots = rustls::RootCertStore::empty();
    let path = std::env::var_os("ROKAN_ACME_ROOTS").ok_or(Storage)?;
    for cert in CertificateDer::pem_file_iter(path).map_err(|_| Storage)? {
        test_roots.add(cert.map_err(|_| Storage)?).map_err(|_| Storage)?;
    }
    Ok(test_roots)
}

fn client(_m: &Manager, _staging: bool) -> Result<Client> {
    #[cfg(test)]
    let (directory, roots) = _m.test_ca.clone().ok_or(CaUnreachable)?;
    #[cfg(not(test))]
    let (directory, roots) = {
        let url = if _staging {
            "https://acme-staging-v02.api.letsencrypt.org/directory"
        } else {
            "https://acme-v02.api.letsencrypt.org/directory"
        };
        let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[cfg(feature = "net-test")]
        if let Ok(directory) = std::env::var("ROKAN_ACME_DIRECTORY") {
            let test_roots = test_roots()?;
            return Client::new(&directory, rokan_https::Client::new(test_roots, Duration::from_secs(20)));
        }
        (url.to_owned(), roots)
    };
    Client::new(&directory, rokan_https::Client::new(roots, Duration::from_secs(20)))
}
fn account(m: &Manager, client: &mut Client, staging: bool, email: Option<&str>) -> Result<(AccountKey, String)> {
    let dir = home(m).join(if staging { "staging" } else { "production" });
    dir_mode(&dir, 0o700, None).map_err(|_| Storage)?;
    let key_path = dir.join("account.key");
    let info = dir.join("account.json");
    let key = match fs::read(&key_path) {
        Ok(data) => AccountKey::from_pkcs8(&data).map_err(|_| Storage)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if info.try_exists().map_err(|_| Storage)? {
                return Err(Storage);
            }
            let (key, der) = AccountKey::generate();
            create_new(&key_path, &der, 0o600).map_err(|_| Storage)?;
            key
        }
        _ => return Err(Storage),
    };
    let kid = match fs::read(&info) {
        Ok(data) => serde_json::from_slice::<serde_json::Value>(&data).map_err(|_| Storage)?["kid"]
            .as_str()
            .ok_or(Storage)?
            .to_owned(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let kid = client.account(&key, email)?;
            write(&info, serde_json::json!({"kid":kid}).to_string().as_bytes())?;
            kid
        }
        _ => return Err(Storage),
    };
    Ok((key, kid))
}
fn cleanup(m: &Manager) -> Result<()> {
    let list = home(m).join("challenges.json");
    let bytes = match fs::read(&list) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        _ => return Err(Storage),
    };
    let names: Vec<String> = serde_json::from_slice(&bytes).map_err(|_| Storage)?;
    for name in names {
        if !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) {
            return Err(Storage);
        }
        if let Err(e) = under_parent(&challenges(m).join(name), |p| fs::remove_file(p))
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(Storage);
        }
    }
    fs::remove_file(list).map_err(|_| Storage)
}
fn publish(m: &Manager, files: &[(String, String)]) -> Result<()> {
    let dir = challenges(m);
    for path in [m.www.join("rokan-acme"), m.www.join("rokan-acme/.well-known"), dir.clone()] {
        dir_mode(&path, 0o755, None).map_err(|_| Storage)?
    }
    let mut names = vec![];
    for (name, _) in files {
        if dir.join(name).symlink_metadata().is_ok() {
            return Err(Storage);
        }
        names.push(name);
    }
    write(&home(m).join("challenges.json"), &serde_json::to_vec(&names).map_err(|_| Storage)?)?;
    for (name, value) in files {
        create_new(&dir.join(name), value.as_bytes(), 0o644).map_err(|_| Storage)?
    }
    Ok(())
}
fn probe(m: &Manager, domains: &[String]) -> Result<()> {
    if domains.iter().any(|d| d.starts_with("*.")) {
        return Err(WildcardNeedsDns);
    }
    let token = random().map_err(|_| Storage)?;
    let value = random().map_err(|_| Storage)?;
    publish(m, &[(token.clone(), value.clone())])?;
    let scan = nginx::scan(m);
    let http = rokan_https::Client::plain_local(m.probe_port);
    for domain in domains {
        let r = http
            .request(Request {
                method: Method::Get,
                url: &format!("http://127.0.0.1/.well-known/acme-challenge/{token}"),
                headers: &[("Host", domain)],
                body: &[],
            })
            .ok();
        if !r.as_ref().is_some_and(|r| r.status == 200 && r.body == value.as_bytes()) {
            let body = r
                .as_ref()
                .map(|r| {
                    String::from_utf8_lossy(&r.body[..r.body.len().min(200)])
                        .replace(&value, "")
                        .replace(&token, "")
                })
                .unwrap_or_default();
            return Err(Probe {
                domain: domain.clone(),
                status: r.map(|r| r.status),
                body,
            });
        }
        if !scan.servers.iter().any(|server| {
            server.listen.iter().any(|l| nginx::parse::tcp_port(l) == Some(80))
                && store::covered(domain, &server.names.iter().map(|n| domain_key(n)).collect::<Vec<_>>())
        }) {
            return Err(Probe {
                domain: domain.clone(),
                status: None,
                body: String::new(),
            });
        }
    }
    cleanup(m)
}
fn execute(m: &Manager, task: &Task, req: ManageRequest) -> Result<IssueState> {
    let dir = store::directory(m, &task.cert).map_err(|_| Storage)?;
    let pending = dir.join("pending");
    let ManageRequest::CertIssue {
        domains,
        validation,
        email,
        staging,
        renew,
        ..
    } = req
    else {
        if !pending.join("fullchain.pem").is_file() {
            if retrieve(m, &pending).is_err() {
                return Ok(Issued {
                    cert: task.cert.clone(),
                    deploy: DeployFault::Download,
                });
            }
            task.step(IssueStep::Deploy);
        }
        return Ok(deploy(m, &task.cert, &pending));
    };
    if !staging {
        let _guard = apply::lock(m).map_err(|_| Busy)?;
        dir_mode(&apply::root(m).join("certs"), 0o700, None).map_err(|_| Storage)?;
        if renew.is_some() {
            let old = metadata(&dir).map_err(|_| Storage)?;
            if old.issued.is_none_or(|i| i.validation != validation) || old.domains != domains {
                return Err(Storage);
            }
        }
        if pending.try_exists().map_err(|_| Storage)? {
            return Err(Busy);
        }
        dir_mode(&dir, 0o700, None).map_err(|_| Storage)?;
        dir_mode(&pending, 0o700, None).map_err(|_| Storage)?;
    }
    let mut valid = false;
    let result: Result<IssueState> = (|| {
        cleanup(m)?;
        if validation == Validation::Http {
            probe(m, &domains)?
        }
        task.step(IssueStep::Account);
        let mut ca = client(m, staging)?;
        let (key, kid) = account(m, &mut ca, staging, email.as_deref())?;
        let (_, der) = AccountKey::generate();
        let private = Secret::from(pem::encode_string("PRIVATE KEY", pem::LineEnding::LF, &der).map_err(|_| Storage)?);
        if !staging {
            write(&pending.join("privkey.pem"), private.expose().as_bytes())?
        }
        task.step(IssueStep::Order);
        let order = ca.order(&key, &kid, &domains)?;
        let auth = ca.authorizations(&key, &kid, &order, &domains, validation)?;
        let authorization = |token: &str| format!("{token}.{}", key.jwk_thumbprint());
        if !auth.is_empty() {
            match validation {
                Validation::Http => publish(m, &auth.iter().map(|c| (c.token.clone(), authorization(&c.token))).collect::<Vec<_>>())?,
                Validation::Dns => {
                    let records = auth
                        .iter()
                        .map(|c| DnsRecord {
                            name: format!("_acme-challenge.{}", c.domain),
                            value: thumbprint(authorization(&c.token).as_bytes()),
                        })
                        .collect();
                    task.wait(records, m.dns_wait.min(ca.remaining()))?;
                }
            }
        }
        task.step(IssueStep::Validate);
        ca.respond(&key, &kid, &auth)?;
        if !staging {
            let issued = IssuedMeta {
                validation,
                staging_account: false,
                auto_renew: validation == Validation::Http,
                last_attempt: renew.as_ref().map(|_| Attempt {
                    at: crate::now(),
                    ok: true,
                    reason: None,
                }),
                next_attempt: None,
            };
            let meta = CertMeta {
                origin: CertOrigin::Issued,
                domains: domains.clone(),
                issued: Some(issued),
            };
            let site = lock(&task.site);
            write(&pending.join("meta.json"), &serde_json::to_vec(&(meta, &*site)).map_err(|_| Storage)?)?;

            save_order(&pending, &order.url, None)?;
        }
        task.step(IssueStep::Finalize);
        let url = ca.finalize(&key, &kid, &order, &super::csr::build(&der, &domains))?;
        if !staging {
            valid = true;
            save_order(&pending, &order.url, Some(&url))?;
        }
        task.step(IssueStep::Download);
        let chain = ca.certificate(&key, &kid, &url)?;
        store::validate_issued(&chain, &private, &domains).map_err(|_| CaResponse)?;
        if staging {
            return Ok(Done {
                cert: String::new(),
                staging: true,
                bound: None,
            });
        }
        store::check_trust(m, &chain).map_err(|_| CaResponse)?;
        write(&pending.join("fullchain.pem"), chain.as_bytes())?;
        task.step(IssueStep::Deploy);
        Ok(deploy(m, &task.cert, &pending))
    })();
    let cleaned = cleanup(m);
    if let Err(reason) = &result
        && !staging
    {
        if valid {
            if renew.is_some() {
                let _ = failed(&dir, reason.clone());
            }
            return Ok(Issued {
                cert: task.cert.clone(),
                deploy: store::pending(&dir).unwrap_or(DeployFault::Download),
            });
        }
        let recorded = if renew.is_some() { failed(&dir, reason.clone()) } else { Ok(()) };
        discard(&pending)?;
        recorded?;
        if renew.is_none() {
            let _ = fs::remove_dir(&dir);
        }
    }
    if result.is_err() {
        cleaned?;
    }
    result
}
fn save_order(pending: &Path, order: &str, cert: Option<&str>) -> Result<()> {
    write(&pending.join("order.json"), &serde_json::to_vec(&(order, cert)).map_err(|_| Storage)?)
}
fn retrieve(m: &Manager, pending: &Path) -> Result<()> {
    let (meta, _) = store::plan(pending).map_err(|_| Storage)?;
    let (order, url): Download = serde_json::from_slice(&fs::read(pending.join("order.json")).map_err(|_| Storage)?).map_err(|_| Storage)?;
    let mut ca = client(m, false)?;
    let (key, kid) = account(m, &mut ca, false, None)?;
    let url = match url {
        Some(url) => url,
        None => {
            let order_data = ca.poll_order(&key, &kid, &order, "valid")?;
            let url = order_data["certificate"].as_str().ok_or(CaResponse)?;
            save_order(pending, &order, Some(url))?;
            url.to_owned()
        }
    };
    let chain = ca.certificate(&key, &kid, &url)?;
    let private = Secret::from(fs::read_to_string(pending.join("privkey.pem")).map_err(|_| Storage)?);
    store::validate_issued(&chain, &private, &meta.domains).map_err(|_| CaResponse)?;
    store::check_trust(m, &chain).map_err(|_| CaResponse)?;
    write(&pending.join("fullchain.pem"), chain.as_bytes())
}
fn discard(pending: &Path) -> Result<()> {
    under_parent(pending, |p| fs::remove_dir_all(p)).map_err(|_| Storage)
}
fn failed(dir: &Path, reason: IssueFault) -> Result<()> {
    let mut meta = metadata(dir).map_err(|_| Storage)?;
    let issued = meta.issued.as_mut().ok_or(Storage)?;
    let at = crate::now();
    let retry = if let RateLimited { next } = reason { next } else { 0 };
    issued.next_attempt = Some((at + 86400).max(retry));
    issued.last_attempt = Some(Attempt {
        at,
        ok: false,
        reason: Some(reason),
    });
    write(&dir.join("meta.json"), &serde_json::to_vec(&meta).map_err(|_| Storage)?)
}
fn deploy(m: &Manager, id: &str, pending: &Path) -> IssueState {
    let attempt = || -> Result<Option<BindOutcome>, DeployFault> {
        let _guard = apply::lock(m).map_err(|_| DeployFault::Busy)?;
        trusted(pending).map_err(|_| DeployFault::Storage)?;
        let read = |name: &str| fs::read_to_string(pending.join(name)).map_err(|_| DeployFault::Storage);
        let (meta, site) = store::plan(pending).map_err(|_| DeployFault::Storage)?;
        let chain = read("fullchain.pem")?;
        let key = Secret::from(read("privkey.pem")?);
        store::issued(m, id, &chain, &key, &meta).map_err(|e| match e {
            ManageError::ReloadFailed { .. } => DeployFault::Reload,
            ManageError::Rejected { .. } | ManageError::Broken { .. } => DeployFault::Config,
            _ => DeployFault::Storage,
        })?;
        let bound = site.map(|s| sites::bind(m, &s, id, &meta.domains)).transpose().map_err(|_| DeployFault::Bind)?;
        Ok(bound)
    };
    match attempt() {
        Ok(bound) => Done {
            cert: id.into(),
            staging: false,
            bound,
        },
        Err(mut deploy) => {
            if let Some(dir) = pending.parent()
                && dir.join("meta.json").is_file()
                && deploy != DeployFault::Bind
                && failed(dir, Deployment).is_err()
            {
                deploy = DeployFault::Storage
            }
            if let Ok(bytes) = serde_json::to_vec(&deploy) {
                let _ = write(&pending.join("fault.json"), &bytes);
            }
            Issued { cert: id.into(), deploy }
        }
    }
}
pub(crate) fn recover(m: &Manager) {
    if m.native_mac() || trusted(&home(m)).is_err() {
        return;
    }
    let _ = cleanup(m);
    let Some((id, cert, previous)) = saved(m) else { return };
    let Ok(dir) = store::directory(m, &cert) else { return };
    let pending = dir.join("pending");
    if matches!(previous, Done { staging: false, .. }) {
        if trusted(&pending).is_ok() {
            let _ = discard(&pending);
        }
        return;
    }
    if !matches!(previous, Running { .. }) {
        return;
    }
    let state = if let Some(retry) = store::pending(&dir) {
        Issued {
            cert: cert.clone(),
            deploy: if retry == DeployFault::Download { retry } else { DeployFault::Restarted },
        }
    } else {
        if trusted(&pending).is_ok() {
            let _ = discard(&pending);
            if dir.join("meta.json").exists() {
                let _ = failed(&dir, Restarted);
            } else {
                let _ = fs::remove_dir(&dir);
            }
        }
        Failed { reason: Restarted }
    };
    if let Ok(bytes) = serde_json::to_vec(&(id, cert, state)) {
        let _ = write(&home(m).join("task.json"), &bytes);
    }
}
