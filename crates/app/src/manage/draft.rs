//! Field patches keep incomplete inputs local to the form. The editor never
//! stores passwords. Bind the original revision and identity before a write.
//! nginx names a file as it was included, which may be a link to the edited one, so `error_line` also matches by name.
use super::*;
use crate::i18n::{self, Arg, t, tf};
use rokan_core::collect::sites::{SiteFault, SitePart, domain_key};

#[derive(Clone, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SiteEdit {
    Name {
        text: String,
    },
    Domains {
        text: String,
    },
    Custom {
        text: String,
    },
    Listen {
        http: String,
        https: bool,
        port: String,
        binding: Option<CertRef>,
        issue: bool,
        redirect: bool,
        hsts: bool,
        http2: bool,
    },
    Routes {
        kind: SiteType,
        proxies: Vec<SiteProxy>,
        rules: Vec<SiteRule>,
        root: String,
        index: String,
        redirect: SiteRedirect,
    },
    Users {
        names: Vec<String>,
        provided: Vec<bool>,
    },
    Limits {
        limited: bool,
        rate: String,
        burst: String,
        ban: Option<SiteBan>,
        proxied: bool,
        custom: bool,
        ranges: String,
    },
    Stats {
        enabled: bool,
    },
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct SiteEditor(Mutex<Form>);
struct Form {
    site: SiteSettings,
    original: Option<SiteDetail>,
    provided: Vec<bool>,
    https: bool,
    port: u16,
    request: Option<IssueSite>,
    issues: Vec<(SitePart, Vec<SiteIssue>)>,
}
pub(super) fn issues(site: &SiteSettings, part: SitePart) -> Vec<SiteIssue> {
    let mut out = vec![];
    let _ = site.check_part(part, |field, fault| {
        let message = if matches!((&field, &fault), (SiteField::Ban, SiteFault::Limit)) {
            t("manage-ban-positive")
        } else {
            errors::issue(&fault).message
        };
        out.push(SiteIssue { field, message });
        Ok(())
    });
    out
}
fn lines(s: &str) -> Vec<String> {
    s.split(['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'])
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn removable_root(detail: SiteDetail) -> Option<String> {
    detail
        .settings
        .root
        .filter(|root| detail.owns_root && root == &format!("/var/www/{}", detail.settings.name))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn site_editor(mut original: Option<SiteDetail>) -> Arc<SiteEditor> {
    if let Some(d) = &mut original {
        for user in &mut d.settings.users {
            user.password = None;
        }
    }
    let site = original.as_ref().map(|d| d.settings.clone()).unwrap_or_else(|| SiteSettings {
        name: String::new(),
        kind: SiteType::Proxy,
        domains: vec![],
        http: Some(80),
        https: None,
        proxies: vec![SiteProxy {
            path: "/".into(),
            target: String::new(),
            websocket: false,
        }],
        root: None,
        index: vec![],
        redirect: None,
        rules: vec![],
        users: vec![],
        limit: None,
        origin: None,
        ban: None,
        custom: String::new(),
        stats: true,
    });
    use SitePart::*;
    let issues = [Name, Domains, Listen, Routes, Users, Limits, Custom]
        .into_iter()
        .map(|p| (p, issues(&site, p)))
        .collect();
    Arc::new(SiteEditor(Mutex::new(Form {
        provided: vec![false; site.users.len()],
        https: site.https.is_some(),
        port: site.https.as_ref().map_or(443, |v| v.port),
        site,
        original,
        request: None,
        issues,
    })))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl SiteEditor {
    pub fn settings(&self) -> SiteSettings {
        self.0.lock().unwrap().site.clone()
    }
    pub fn edit(&self, change: SiteEdit) {
        let f = &mut *self.0.lock().unwrap();
        let s = &mut f.site;
        let part = match change {
            SiteEdit::Name { text } => {
                s.name = text;
                SitePart::Name
            }
            SiteEdit::Domains { text } => {
                s.domains = lines(&text);
                SitePart::Domains
            }
            SiteEdit::Custom { text } => {
                s.custom = text;
                SitePart::Custom
            }
            SiteEdit::Listen {
                http,
                https,
                port,
                binding,
                issue,
                redirect,
                hsts,
                http2,
            } => {
                s.http = (!http.is_empty()).then(|| http.parse().unwrap_or(0));
                f.https = https;
                f.port = port.parse().unwrap_or(0);
                f.request = (https && issue && binding.is_none() && f.original.is_none()).then(|| IssueSite {
                    name: s.name.clone(),
                    revision: 0,
                    port: f.port,
                    redirect,
                    hsts,
                    http2,
                });
                s.https = binding.filter(|_| https).map(|cert| SiteTls {
                    port: f.port,
                    cert,
                    redirect,
                    hsts,
                    http2,
                });
                SitePart::Listen
            }
            SiteEdit::Routes {
                kind,
                proxies,
                rules,
                root,
                index,
                redirect,
            } => {
                s.kind = kind;
                s.proxies = if kind == SiteType::Proxy { proxies } else { vec![] };
                s.rules = if kind == SiteType::Redirect { vec![] } else { rules };
                s.redirect = (kind == SiteType::Redirect).then_some(redirect);
                s.root = (kind == SiteType::Static).then_some(root);
                s.index = if kind == SiteType::Static {
                    index.split_whitespace().map(str::to_owned).collect()
                } else {
                    vec![]
                };
                SitePart::Routes
            }
            SiteEdit::Users { names, provided } => {
                s.users = names.into_iter().map(|name| SiteUser { name, password: None }).collect();
                f.provided = provided;
                SitePart::Users
            }
            SiteEdit::Limits {
                limited,
                rate,
                burst,
                ban,
                proxied,
                custom,
                ranges,
            } => {
                s.limit = limited.then(|| SiteLimit {
                    rate: rate.parse().unwrap_or(0),
                    burst: burst.parse().unwrap_or(u32::MAX),
                });
                s.ban = ban.filter(|_| limited);
                s.origin = proxied.then(|| {
                    if custom {
                        SiteOrigin::Custom { ranges: lines(&ranges) }
                    } else {
                        SiteOrigin::Cloudflare
                    }
                });
                SitePart::Limits
            }
            SiteEdit::Stats { enabled } => {
                s.stats = enabled;
                return;
            }
        };
        if let Some((_, errors)) = f.issues.iter_mut().find(|(p, _)| *p == part) {
            *errors = issues(s, part)
        }
    }
    pub fn uncovered(&self, names: Vec<String>) -> Vec<String> {
        let patterns: Vec<_> = names.iter().map(|s| domain_key(s)).collect();
        self.0
            .lock()
            .unwrap()
            .site
            .domains
            .iter()
            .filter(|d| {
                let name = domain_key(d);
                !patterns.iter().any(|p| {
                    p == &name
                        || p.strip_prefix("*.")
                            .is_some_and(|suffix| name.split_once('.').is_some_and(|(_, rest)| rest == suffix))
                })
            })
            .cloned()
            .collect()
    }
    pub fn proxy_example(&self, has_path: bool) -> String {
        let s = &self.0.lock().unwrap().site;
        let Some(p) = s.proxies.first() else { return String::new() };
        let suffix = if p.path.ends_with('/') { "users" } else { "/users" };
        let path = format!("{}{suffix}", p.path);
        tf(
            "ui-site-proxy-example",
            &[
                ("source", Arg::Str(format!("{}{path}", s.domains.first().map_or("", String::as_str)))),
                ("target", Arg::Str(format!("{}{}", p.target, if has_path { suffix } else { &path }))),
            ],
        )
    }
}

impl Form {
    fn check(&self, state: &State, submit: bool) -> Vec<SiteIssue> {
        let s = &self.site;
        let mut out = if submit {
            issues(s, SitePart::All)
        } else {
            self.issues.iter().flat_map(|(_, v)| v.iter().cloned()).collect()
        };
        let mut set = |field, message: String| {
            out.retain(|i| i.field != field);
            if !message.is_empty() {
                out.push(SiteIssue { field, message })
            }
        };
        if self.request.is_some() {
            if s.http != Some(80) {
                set(SiteField::Http, t("ui-issue-port"))
            }
            if !self.issues.iter().any(|(p, v)| *p == SitePart::Domains && !v.is_empty()) {
                let check = check_order(s.domains.join("\n"), String::new());
                if check.wildcard {
                    set(SiteField::Domains, t("manage-issue-wildcard"))
                } else if let Some(problem) = check.problem {
                    set(SiteField::Domains, problem)
                }
            }
            if state.refused(&ManageAction::Issue { staging: false }) {
                set(SiteField::Cert, t("manage-busy"))
            }
        } else if self.https {
            if let Some(tls) = &s.https {
                if !state
                    .certs
                    .as_ref()
                    .is_some_and(|v| v.certs.iter().any(|c| c.binding.as_ref() == Some(&tls.cert) && c.can_bind))
                {
                    set(SiteField::Cert, t("manage-site-cert"))
                }
            } else {
                set(SiteField::Cert, t("ui-site-select-cert"));
                if s.http.is_none() {
                    set(SiteField::Http, String::new())
                }
            }
        }
        if self.https && s.https.is_none() {
            if self.port == 0 {
                set(SiteField::Https, t("manage-site-port"))
            } else if s.http == Some(self.port) {
                set(SiteField::Https, t("manage-site-listen"))
            }
        }
        if !s.users.is_empty() && state.sites.as_ref().is_some_and(|v| !v.worker_group) {
            set(SiteField::Users, t("manage-site-no-worker"))
        }
        for (i, u) in s.users.iter().enumerate() {
            if self.provided.get(i) != Some(&true) && !self.original.as_ref().is_some_and(|d| d.settings.users.iter().any(|old| old.name == u.name)) {
                set(
                    SiteField::Password { row: i as u32 },
                    tf("manage-site-user-password", &[("value", Arg::Str(u.name.clone()))]),
                )
            }
        }
        out
    }
}

#[derive(Default)]
pub(super) struct Editing {
    pub detail: Option<SiteDetail>,
    editor: Option<Arc<SiteEditor>>,
    file: Option<SiteFile>,
    result: EditResult,
    result_ticket: Option<u64>,
    #[cfg(any(test, feature = "mock"))]
    injected: Option<(Option<u64>, ManageFailure)>,
}
#[cfg(any(test, feature = "mock"))]
impl Editing {
    pub(super) fn take_failure(&mut self, upload: Option<u64>) -> Option<ManageFailure> {
        self.injected.take_if(|(target, _)| *target == upload).map(|(_, error)| error)
    }
}
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EditResult {
    pub saved: Option<SavedSite>,
    pub failure: Option<DraftFailure>,
}
#[derive(Clone, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DraftFailure {
    pub title: Option<String>,
    pub message: String,
    pub output: Option<String>,
    pub line: Option<u32>,
    pub conflict: bool,
}

fn error_line(output: &str, path: &str) -> Option<u32> {
    let name = path.rsplit('/').next();
    let mut errors: Vec<(&str, u32)> = output
        .lines()
        .filter(|line| !line.contains("[warn]"))
        .filter_map(|line| line.rsplit_once(" in ")?.1.rsplit_once(':'))
        .filter_map(|(file, line)| Some((file, line.trim().parse().ok()?)))
        .collect();
    errors.sort_by_key(|(file, _)| *file != path);
    errors.into_iter().find(|(file, _)| file.rsplit('/').next() == name).map(|(_, line)| line)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn site_impact(file: &SiteFile, sites: &[SiteItem]) -> Option<String> {
    let named = |name: &str, port: &str| tf("ui-site-port-name", &[("name", Arg::Str(name.into())), ("port", Arg::Str(port.into()))]);
    let mut rows: Vec<_> = sites.iter().filter(|r| r.file == file.path).collect();
    rows.sort_by_key(|r| r.line);
    let mut rows = rows.into_iter();
    let names: Vec<_> = file
        .sites
        .iter()
        .map(|name| {
            let row = rows.next().filter(|r| r.domains.first() == Some(name) && !r.ports.is_empty());
            let listed = name.strip_suffix(')').and_then(|s| s.rsplit_once(" ("));
            match listed.filter(|(_, port)| port.parse::<u16>().is_ok()) {
                Some((name, port)) => named(name, port),
                None => row.map_or_else(|| name.clone(), |r| named(name, &r.ports)),
            }
        })
        .collect();
    (names.len() > 1).then(|| {
        tf(
            "ui-site-impact",
            &[
                ("count", Arg::Str(names.len().to_string())),
                ("sites", Arg::Str(i18n::list(&names, &i18n::current()))),
            ],
        )
    })
}

impl DraftFailure {
    pub(super) fn new(e: ManageFailure, site: Option<&SiteSettings>, path: Option<&str>) -> Self {
        let mut failure = Self {
            message: e.to_string(),
            title: None,
            output: None,
            line: None,
            conflict: false,
        };
        match e {
            ManageFailure::Conflict { .. } => {
                failure.conflict = true;
                failure.message = t("ui-site-conflict")
            }
            ManageFailure::Diagnostic { message, detail, kind } => {
                if let Some(site) = site
                    && kind == DiagnosticKind::Reload
                {
                    let ports: Vec<_> = [site.http, site.https.as_ref().map(|v| v.port)]
                        .into_iter()
                        .flatten()
                        .map(|v| v.to_string())
                        .collect();
                    failure.title = Some(if detail == "timeout" {
                        tf("ui-site-timeout", &[("ports", Arg::Str(i18n::list(&ports, &i18n::current())))])
                    } else {
                        message
                    });
                    failure.message = t("ui-site-logs-help")
                }
                failure.line = path.and_then(|path| error_line(&detail, path));
                failure.output = Some(detail)
            }
            ManageFailure::Site { issue } => {
                failure.title = match issue.field {
                    SiteField::DomainTaken => Some(t("ui-site-used")),
                    SiteField::PortBusy => Some(t("ui-site-busy")),
                    SiteField::NoWorker => Some(t("ui-site-worker")),
                    _ => None,
                }
            }
            _ => {}
        }
        failure
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OrderCheck {
    pub names: Vec<String>,
    pub wildcard: bool,
    /// The problem is in the domains, not in the email.
    pub invalid: bool,
    pub problem: Option<String>,
}
fn valid_domain(value: &str) -> bool {
    let host = value.strip_prefix("*.").unwrap_or(value);
    let mut labels = host.split('.');
    dns::valid_host(host) && !(labels.clone().count() == 4 && labels.all(|s| s.parse::<u8>().is_ok()))
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn check_order(domains: String, email: String) -> OrderCheck {
    let names: Vec<_> = lines(&domains).iter().map(|n| domain_key(n)).filter(|n| !n.is_empty()).collect();
    let wildcard = names.iter().any(|n| n.starts_with("*."));
    let mut seen = std::collections::HashSet::new();
    let address = email.trim();
    let invalid = names.is_empty() || names.len() > 100 || names.iter().any(|s| !valid_domain(s) || !seen.insert(s));
    let problem = if invalid {
        Some(t("ui-issue-invalid"))
    } else if !address.is_empty()
        && (address.len() > 254
            || address.chars().any(char::is_whitespace)
            || !address
                .split_once('@')
                .is_some_and(|(user, host)| !user.is_empty() && !host.contains('@') && host.contains('.') && host.split('.').all(|l| !l.is_empty())))
    {
        Some(t("ui-issue-email-error"))
    } else {
        None
    };
    OrderCheck {
        names,
        wildcard,
        invalid,
        problem,
    }
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn rename_site(old: String, name: String, root: String) -> String {
    if root == format!("/var/www/{old}") {
        format!("/var/www/{name}")
    } else {
        root
    }
}
impl State {
    pub(super) fn editable(&self, form: bool) -> bool {
        self.page.section == ManageSection::Sites && self.sites.as_ref().is_some_and(|v| if form { v.permissions.form } else { v.permissions.files })
    }
}

enum Write {
    Save(Box<SiteSettings>, Option<u64>, Option<IssueSite>),
    File(String, String, FileChange),
    Change(String, u64, SiteChange),
    Cleanup(String, Option<u64>),
}
impl Write {
    fn label(&self) -> &'static str {
        match self {
            Self::Save(_, None, _) => "manage-site-create",
            Self::Save(..) => "manage-site-save",
            Self::File(..) => "manage-site-file-write",
            Self::Cleanup(..) => "manage-security-jail",
            Self::Change(_, _, change) => site_change_key(change),
        }
    }
}
impl ManageModel {
    fn write_edit(&self, op: Write, valid: impl FnOnce(&State) -> bool) -> Arc<ManageWork> {
        let file = matches!(op, Write::File(..));
        let reports = file || matches!(op, Write::Save(..));
        let label = t(op.label());
        let path = if let Write::File(path, ..) = &op { Some(path.clone()) } else { None };
        let forget = match &op {
            Write::Change(_, _, SiteChange::Delete { .. }) => true,
            Write::Save(site, revision, _) => revision.is_none() || site.https.is_some(),
            _ => false,
        };
        let pending = std::cell::Cell::new(None);
        let failure = std::cell::Cell::<Option<ManageFailure>>::default();
        #[cfg(any(test, feature = "mock"))]
        let saving = matches!(op, Write::Save(..));
        let order = if let Write::Save(site, None, Some(target)) = &op {
            Some((site.name.clone(), site.domains.clone(), target.clone()))
        } else {
            None
        };
        self.write_from(
            ManageAction::Site,
            if reports { String::new() } else { label.clone() },
            |s, ticket| {
                if !s.editable(!file) || !valid(s) {
                    return None;
                }
                if let Some((name, domains, mut target)) = order {
                    if s.refused(&ManageAction::Issue { staging: false }) {
                        return None;
                    }
                    target.name = name;
                    let order = s.site_order(IssueRequest {
                        domains,
                        dns: None,
                        email: None,
                        site: Some(target),
                        renew: None,
                        staging: false,
                    })?;
                    pending.set(Some(order));
                }
                #[cfg(any(test, feature = "mock"))]
                if saving {
                    failure.set(s.page.editing.take_failure(None));
                }
                s.page.editing.result = Default::default();
                s.page.editing.result_ticket = Some(ticket);
                Some(())
            },
            |m| {
                let pending = pending.take();
                let injected = failure.take();
                async move {
                    let mut name = String::new();
                    let result = if let Some(e) = injected {
                        Err(e)
                    } else {
                        match op {
                            Write::Save(site, revision, _) => {
                                name = site.name.clone();
                                m.site_save(*site, revision).await
                            }
                            Write::File(path, digest, change) => m.site_file_write(path, digest, change).await,
                            Write::Change(n, revision, change) => {
                                name = n.clone();
                                m.site_change(n, revision, change).await
                            }
                            Write::Cleanup(n, revision) => {
                                name = n.clone();
                                if let Some(revision) = revision {
                                    match m.site(n).await {
                                        Ok(d) => m.site_save(d.settings, Some(revision)).await,
                                        Err(e) => Err(e),
                                    }
                                } else {
                                    m.site_ban_cleanup(n).await
                                }
                            }
                        }
                    };
                    let mut launch = None;
                    let (id, done) = (m.id(), result.is_ok());
                    m.finish(|s| {
                        if let Some(ticket) = pending {
                            launch = s.saved_order(ticket, result.as_ref().ok().and_then(|v| v.revision)).map(|r| (ticket, r));
                        } else if result.is_ok() && forget {
                            s.forget_site(&name);
                        }
                        let editing = &mut s.page.editing;
                        let open = editing.result_ticket == Some(id);
                        match result {
                            Ok(result) => {
                                if file {
                                    editing.file = None
                                }
                                if !name.is_empty() {
                                    s.site_pick.target = Some(SiteTarget::Saved { name: name.clone() });
                                }
                                let saved = SavedSite { name, result };
                                editing.result.saved = Some(saved.clone());
                                s.saved_site = Some(saved);
                                s.page.site_version += 1;
                            }
                            Err(e) => {
                                let form = editing.editor.as_ref().map(|o| o.0.lock().unwrap());
                                let f = DraftFailure::new(e, form.as_ref().map(|f| &f.site), path.as_deref());
                                if !open || !reports {
                                    s.page.issue = Some(ManageIssue {
                                        message: f.message.clone(),
                                        action: label,
                                        detail: f.output.clone(),
                                    });
                                }
                                editing.result.failure = Some(f);
                            }
                        }
                    });
                    if done && m.inspect(|s| s.page.section) == Some(ManageSection::Sites) {
                        let list = m.same();
                        m.inner.core.spawn(async move { list.load_page(false).await });
                    }
                    if let Some((ticket, req)) = launch {
                        m.run_order(ticket, req, None).await;
                    }
                }
            },
        )
    }
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn bind_site(&self, editor: Option<Arc<SiteEditor>>) {
        self.change(|s| {
            s.page.editing.editor = editor;
            false
        })
    }
    pub fn check_draft(&self, editor: Arc<SiteEditor>) -> Vec<SiteIssue> {
        let state = self.inner.state.lock().unwrap();
        editor.0.lock().unwrap().check(&state, false)
    }
    pub fn save_site(&self, editor: Arc<SiteEditor>, users: Vec<SiteUser>) -> Arc<ManageWork> {
        let prepared =
            self.visible(|s| {
                let f = editor.0.lock().unwrap();
                if !f.check(s, true).is_empty()
                    || f.site.users.len() != users.len()
                    || users.iter().zip(&f.site.users).enumerate().any(|(i, (new, old))| {
                        new.name != old.name || f.provided.get(i) != Some(&new.password.as_ref().is_some_and(|p| !p.expose().is_empty()))
                    })
                {
                    return None;
                }
                let mut site = Box::new(f.site.clone());
                site.users = users;
                Some(Write::Save(site, f.original.as_ref().map(|d| d.revision), f.request.clone()))
            });
        let Some(op) = prepared else {
            return ManageWork::rejected(ManageFailure::invalid());
        };
        self.write_edit(op, |s| {
            let f = editor.0.lock().unwrap();
            s.page.editing.editor.as_ref().is_some_and(|o| Arc::ptr_eq(o, &editor))
                && f.original
                    .as_ref()
                    .is_none_or(|old| s.page.editing.detail.as_ref() == Some(old) && old.settings.name == f.site.name)
        })
    }
    pub fn change_site(&self, name: String, revision: u64, change: SiteChange) -> Arc<ManageWork> {
        self.write_edit(Write::Change(name.clone(), revision, change), |s| {
            s.page
                .editing
                .detail
                .as_ref()
                .is_some_and(|d| d.revision == revision && d.settings.name == name)
        })
    }
    pub fn retry_ban(&self, name: String, revision: Option<u64>) -> Arc<ManageWork> {
        self.write_edit(Write::Cleanup(name, revision), |_| true)
    }
    pub fn edit_result(&self, work: Arc<ManageWork>) -> EditResult {
        self.visible(|s| {
            let e = &s.page.editing;
            if work.ticket.is_some() && work.ticket == e.result_ticket {
                return e.result.clone();
            }
            let failure = work.rejected.clone().unwrap_or(ManageFailure::Conflict {
                message: t("ui-site-conflict"),
            });
            EditResult {
                failure: Some(DraftFailure::new(failure, None, None)),
                ..Default::default()
            }
        })
    }
    pub fn open_config(&self, path: String) -> Arc<ManageWork> {
        self.read(
            Scope::Config,
            |s| {
                if !s.editable(false) {
                    return None;
                }
                s.page.editing.file = None;
                Some(false)
            },
            |m| async move {
                let result = m.site_file(path.clone()).await;
                m.change(|s| match result {
                    Ok(file) if file.path == path => {
                        s.page.editing.file = Some(file);
                        false
                    }
                    Ok(_) | Err(ManageFailure::Invalid { .. }) => s.page.error(ManageFailure::Invalid {
                        message: tf("ui-site-file-invalid", &[("path", Arg::Str(path))]),
                    }),
                    Err(e) => s.page.error(e),
                })
            },
        )
    }
    pub fn config_file(&self) -> Option<SiteFile> {
        self.visible(|s| s.page.editing.file.clone())
    }
    pub fn save_config(&self, path: String, digest: String, change: FileChange) -> Arc<ManageWork> {
        self.write_edit(Write::File(path.clone(), digest.clone(), change), |s| {
            s.page.editing.file.as_ref().is_some_and(|f| f.path == path && f.digest == digest)
        })
    }
}

#[cfg(any(test, feature = "mock"))]
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn sample_failure(&self, error: ManageFailure) {
        let page = &mut self.inner.state.lock().unwrap().page;
        page.editing.injected = Some((page.upload.as_ref().map(|u| u.ticket), error));
    }
}
