//! Mirrors SiteDraft (ManageSites.swift) and SiteForm (SiteSheets.swift).
//! The fields take their content height until the dialog
//! comes within spacing[4] of the dialog room's edges (ui::dialog_room); then only the top area shrinks and scrolls.
//! With a failure the top area keeps three rows, not SiteSheets.swift's four: the room below the title bar leaves the
//! banner and output no space for a fourth in the minimum window.
//! chrome counts form_dialog's header, footer, field padding and four separators.
//! While the top area overflows, an h28 fade over its bottom edge and matching bottom padding show there is
//! more. A canvas after the scroll div reads that frame's max offset, less the padding, and re-renders when
//! the answer flips, so the padding never keeps itself on. The fade is pixel-snapped because GPUI snaps padding.
//! A keyboard reveal that scrolls down stops the control above the fade (Reveal). gpui-base drops a reveal whose
//! viewport does not contain the control's clip, so the viewport itself can't shrink, and a control already inside
//! the viewport but under the fade is not moved. Expanding a section scrolls it into view once its body is laid out
//! (the expand animation starts at 0 with the body absent): its bottom above the fade, or its header at the top when
//! it is taller than the view. The section's prepaint reads its bounds, so the scroll lands on the next frame.
//! With a failure shown, the diagnostic output gives way after the top area reaches its minimum.
//! Flex shrink is weighted by basis, so the area's factor of 1000 leaves the output a pixel or two of the
//! shrink until the area freezes at its minimum; then the output takes the rest.
//! Secret owns a Zeroizing<String>. GPUI also retains editable text, so clear
//! masked fields and their undo stacks on submit, dismissal and lock epoch changes.
use super::*;
use base::input::{EditorState, InputEvent, InputState};
use std::rc::Rc;
use ui::{
    ButtonKind::{Primary, Secondary, Text as TextButton},
    ButtonState::{Disabled, Normal},
    Choice,
    ControlSize::{Compact, Regular},
};
type Input = Entity<InputState>;
type Area = Entity<EditorState>;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Name,
    Domains,
    Listen,
    Routes,
    Rules,
    Limits,
    Users,
    Custom,
    Stats,
}
struct Pair {
    left: Input,
    right: Input,
    flag: bool,
    password: Option<Secret>,
}
pub(super) struct Form {
    root: Entity<Store>,
    model: Arc<ManageModel>,
    original: Option<u64>,
    editor: Arc<SiteEditor>,
    revision: u64,
    reread_id: u64,
    errors: Vec<SiteIssue>,
    invalid: HashMap<gpui_kit::EntityId, gpui_kit::SharedString>,
    messages: HashMap<&'static str, gpui_kit::SharedString>,
    root_hint: String,
    failure: Option<DraftFailure>,
    output: Option<common::Output>,
    fields: HashMap<&'static str, Input>,
    domains: Area,
    ranges: Area,
    custom: Area,
    kind: SiteType,
    name: String,
    https: bool,
    binding: Option<CertRef>,
    issue: bool,
    redirect_tls: bool,
    hsts: bool,
    http2: bool,
    certs: Arc<[CertItem]>,
    cert_index: Option<usize>,
    proxies: Vec<Pair>,
    rules: Vec<Pair>,
    users: Vec<Pair>,
    permanent: bool,
    keep_path: bool,
    limited: bool,
    banning: bool,
    proxied: bool,
    custom_proxy: bool,
    window: u32,
    duration: u32,
    stats: bool,
    expanded: [bool; 4],
    expanding: Option<usize>,
    example: String,
    ban_unavailable: Option<String>,
    upload: Option<u64>,
    has_custom: bool,
    pub(super) menu_sample: Option<Rc<ui::MenuSample>>,
    scroll: Rc<gpui_kit::ScrollHandle>,
    overflow: bool,
}
struct Reveal(Rc<gpui_kit::ScrollHandle>, gpui_kit::Pixels);
impl base::ScrollbarHandle for Reveal {
    fn viewport_bounds(&self) -> gpui_kit::Bounds<gpui_kit::Pixels> {
        self.0.bounds()
    }
    fn offset(&self) -> gpui_kit::Point<gpui_kit::Pixels> {
        self.0.offset()
    }
    fn set_offset(&self, offset: gpui_kit::Point<gpui_kit::Pixels>) {
        let down = offset.y < self.0.offset().y;
        self.0.set_offset(if down { gpui_kit::point(offset.x, offset.y - self.1) } else { offset })
    }
    fn content_size(&self) -> gpui_kit::Size<gpui_kit::Pixels> {
        base::ScrollbarHandle::content_size(self.0.as_ref())
    }
}
pub(super) fn open(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) {
    if store.read(cx).model.request_new_site() {
        mount(store, None, w, cx)
    }
}
pub(super) fn edit(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) {
    if let Some(detail) = store.read(cx).sites.pane.detail.clone() {
        mount(store, Some(detail), w, cx)
    }
}
fn mount(store: &Entity<ManageStore>, detail: Option<SiteDetail>, w: &mut Window, cx: &mut App) {
    let Some(shell) = sheet::root(w, cx) else { return };
    let root = shell.read(cx).store.clone();
    let model = store.read(cx).model.clone();
    let form = cx.new(|cx| Form::new(root, model, detail, w, cx));
    store.update(cx, |m, cx| {
        m.sites.form = Some(form);
        cx.notify()
    })
}
pub(super) fn wanted(m: &ManageStore, keys: &mut Vec<SheetKey>) {
    if let Some(form) = &m.sites.form {
        keys.push(SheetKey::Site(form.entity_id().as_u64()))
    }
}
pub(super) fn build(key: &SheetKey, store: &Entity<ManageStore>, _: &mut Window, cx: &mut App) -> Option<AnyView> {
    if !matches!(key, SheetKey::Site(_)) {
        return None;
    }
    Some(store.read(cx).sites.form.clone()?.into())
}
fn input(key: &str, value: &str, masked: bool, w: &mut Window, cx: &mut App) -> Input {
    let field = ui::input_state(t(key), "", masked, w, cx);
    ui::fill_input(&field, value.to_owned(), w, cx);
    field
}
impl Form {
    fn new(root: Entity<Store>, model: Arc<ManageModel>, detail: Option<SiteDetail>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        use Group::*;
        let original = detail.as_ref().map(|d| d.revision);
        let editor = site_editor(detail);
        model.bind_site(Some(editor.clone()));
        let s = editor.settings();
        let tls = s.https.as_ref();
        let mut fields = HashMap::new();
        for (key, value, group) in [
            ("ui-manage-name", s.name.clone(), Name),
            ("ui-site-http", s.http.map(|v| v.to_string()).unwrap_or_default(), Listen),
            ("ui-site-https-port", tls.map_or(443, |t| t.port).to_string(), Listen),
            ("ui-container-folder", s.root.unwrap_or_else(|| format!("/var/www/{}", s.name)), Routes),
            (
                "ui-site-index",
                if original.is_none() {
                    "index.html index.htm".into()
                } else {
                    s.index.join(" ")
                },
                Routes,
            ),
            ("ui-site-target", s.redirect.as_ref().map(|r| r.target.clone()).unwrap_or_default(), Routes),
            ("ui-site-rate", s.limit.map_or(20, |l| l.rate).to_string(), Limits),
            ("ui-site-burst", s.limit.map_or(40, |l| l.burst).to_string(), Limits),
            ("ui-sec-attempts", s.ban.as_ref().map_or(30, |b| b.maxretry).to_string(), Limits),
        ] {
            let field = input(key, &value, false, w, cx);
            if group == Name && original.is_some() {
                field.update(cx, |i, cx| i.set_disabled(true, cx))
            }
            cx.subscribe_in(&field, w, move |f, i, e: &InputEvent, w, cx| {
                if matches!(e, InputEvent::Change) {
                    if group == Name {
                        let name = ui::input_value(i, cx).to_string();
                        let old = f.text("ui-container-folder", cx);
                        let next = rename_site(f.name.clone(), name.clone(), old.clone());
                        f.name = name;
                        if old != next {
                            ui::fill_input(&f.fields["ui-container-folder"], next, w, cx);
                            f.patch(Routes, cx)
                        }
                    }
                    f.patch(group, cx)
                }
            })
            .detach();
            fields.insert(key, field);
        }
        let mut area = |key: &str, value: String, group| {
            let field = ui::site_text_state(t(key), value, w, cx);
            cx.subscribe(&field, move |f, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    f.patch(group, cx)
                }
            })
            .detach();
            field
        };
        let domains = area("ui-cert-domains", s.domains.join("\n"), Domains);
        let custom = area("ui-site-custom", s.custom, Custom);
        let ranges = area(
            "ui-sec-ranges",
            match &s.origin {
                Some(SiteOrigin::Custom { ranges }) => ranges.join("\n"),
                _ => String::new(),
            },
            Limits,
        );
        let proxies = s
            .proxies
            .into_iter()
            .map(|r| Self::pair(Routes, &r.path, &r.target, r.websocket, w, cx))
            .collect();
        let rules = s
            .rules
            .into_iter()
            .map(|r| Self::pair(Routes, &r.path, &r.target, r.permanent, w, cx))
            .collect();
        let users = s.users.into_iter().map(|r| Self::pair(Users, &r.name, "", false, w, cx)).collect();
        let epoch = root.read(cx).lock_epoch;
        cx.observe_in(&root, w, move |f, r, w, cx| {
            if r.read(cx).lock_epoch != epoch {
                f.wipe(w, cx)
            }
        })
        .detach();
        let manage = root.read(cx).features.manage.clone();
        let mut disabled = false;
        let versions = |s: &ManageSnapshot| (s.certs_version, s.sites_version);
        let mut version = versions(&manage.read(cx).snapshot);
        let mut order_version = manage.read(cx).snapshot.order_version;
        cx.observe(&manage, move |f, store, cx| {
            let m = store.read(cx);
            if m.sites.form.as_ref() != Some(&cx.entity()) {
                return;
            }
            if disabled != m.sites.saving {
                disabled = m.sites.saving;
                for (key, field) in &f.fields {
                    if *key != "ui-manage-name" || f.original.is_none() {
                        field.update(cx, |i, cx| i.set_disabled(disabled, cx));
                    }
                }
                for pair in f.proxies.iter().chain(&f.rules).chain(&f.users) {
                    for field in [&pair.left, &pair.right] {
                        field.update(cx, |i, cx| i.set_disabled(disabled, cx));
                    }
                }
                for area in [&f.domains, &f.ranges, &f.custom] {
                    area.update(cx, |i, cx| i.set_disabled(disabled, cx));
                }
            }
            let m = store.read(cx);
            if version != versions(&m.snapshot) {
                version = versions(&m.snapshot);
                f.certs = Self::certs(m);
                f.cert_index = f.certs.iter().position(|c| c.binding == f.binding);
                f.validate();
            }
            if order_version != m.snapshot.order_version {
                order_version = m.snapshot.order_version;
                if f.issue {
                    f.validate()
                }
            }
            cx.notify()
        })
        .detach();
        let certs = Self::certs(manage.read(cx));
        let user = root
            .read(cx)
            .core()
            .hosts()
            .row(manage.read(cx).snapshot.connection.clone())
            .map(|r| r.user)
            .unwrap_or_default();
        let ban_unavailable = model.security_state().ban_unavailable;
        let mut form = Self {
            upload: None,
            has_custom: !ui::input_value(&custom, cx).is_empty(),
            root,
            model,
            original,
            editor,
            revision: 0,
            reread_id: 0,
            errors: vec![],
            invalid: HashMap::new(),
            messages: HashMap::new(),
            root_hint: tf("ui-site-root-hint", &[("user", Arg::Str(user))]),
            failure: None,
            output: None,
            fields,
            domains,
            ranges,
            custom,
            kind: s.kind,
            name: s.name,
            https: tls.is_some(),
            binding: tls.map(|t| t.cert.clone()),
            issue: false,
            redirect_tls: tls.is_none_or(|t| t.redirect),
            hsts: tls.is_some_and(|t| t.hsts),
            http2: tls.is_none_or(|t| t.http2),
            certs,
            cert_index: None,
            proxies,
            rules,
            users,
            permanent: s.redirect.as_ref().is_none_or(|r| r.permanent),
            keep_path: s.redirect.as_ref().is_none_or(|r| r.keep_path),
            limited: s.limit.is_some(),
            banning: s.ban.is_some(),
            proxied: s.origin.is_some(),
            custom_proxy: matches!(s.origin, Some(SiteOrigin::Custom { .. })),
            window: s.ban.as_ref().map_or(60, |b| b.findtime),
            duration: s.ban.as_ref().map_or(3600, |b| b.bantime),
            stats: s.stats,
            expanded: [false; 4],
            expanding: None,
            example: String::new(),
            ban_unavailable,
            menu_sample: None,
            scroll: Default::default(),
            overflow: false,
        };
        form.cert_index = form.certs.iter().position(|c| c.binding == form.binding);
        form.validate();
        form.example(cx);
        form
    }
    pub(super) fn certs(m: &ManageStore) -> Arc<[CertItem]> {
        m.certs.view.iter().flat_map(|v| &v.certs).filter(|c| c.can_bind).cloned().collect()
    }
    fn pair(group: Group, a: &str, b: &str, flag: bool, w: &mut Window, cx: &mut Context<Self>) -> Pair {
        let user = group == Group::Users;
        let left = input(if user { "ui-editor-user" } else { "ui-files-path" }, a, false, w, cx);
        let right = input(if user { "ui-auth-password" } else { "ui-site-target" }, b, user, w, cx);
        if user && !a.is_empty() {
            right.update(cx, |i, cx| i.set_placeholder(t("ui-site-unchanged"), w, cx))
        }
        for field in [&left, &right] {
            cx.subscribe(field, move |f, i, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    if user && let Some(row) = f.users.iter_mut().find(|u| u.right == i) {
                        let mut v = ui::input_secret(&i, cx);
                        row.password = (!v.is_empty()).then(|| std::mem::take(&mut *v).into())
                    }
                    f.patch(group, cx)
                }
            })
            .detach()
        }
        Pair {
            left,
            right,
            flag,
            password: None,
        }
    }
    fn add(&mut self, g: Group, w: &mut Window, cx: &mut Context<Self>) {
        let pair = Self::pair(g, "", "", g == Group::Rules, w, cx);
        match g {
            Group::Rules => self.rules.push(pair),
            Group::Users => self.users.push(pair),
            Group::Routes => self.proxies.push(pair),
            _ => unreachable!(),
        }
        self.patch(g, cx)
    }
    fn text(&self, key: &str, cx: &App) -> String {
        ui::input_value(&self.fields[key], cx).to_string()
    }
    fn example(&mut self, cx: &App) {
        self.example = match self.kind {
            SiteType::Proxy => self
                .proxies
                .first()
                .and_then(|p| {
                    let target = ui::input_value(&p.right, cx);
                    let (_, host) = target.split_once("://")?;
                    (!host.is_empty()).then(|| self.editor.proxy_example(host.contains('/')))
                })
                .unwrap_or_default(),
            SiteType::Redirect => {
                let target = self.text("ui-site-target", cx);
                let domains = ui::input_value(&self.domains, cx);
                if target.is_empty() || domains.is_empty() {
                    String::new()
                } else {
                    tf(
                        "ui-site-redirect-example",
                        &[
                            ("source", Arg::Str(format!("{}/a?b=1", domains.lines().next().unwrap_or_default()))),
                            ("target", Arg::Str(target + if self.keep_path { "/a?b=1" } else { "" })),
                        ],
                    )
                }
            }
            _ => String::new(),
        }
    }
    fn patch(&mut self, group: Group, cx: &mut Context<Self>) {
        use SiteEdit::*;
        let text = |k| self.text(k, cx);
        let value = |i: &Input| ui::input_value(i, cx).to_string();
        let change = match group {
            Group::Name => Name { text: self.name.clone() },
            Group::Domains => Domains {
                text: ui::input_value(&self.domains, cx).to_string(),
            },
            Group::Custom => {
                let text = ui::input_value(&self.custom, cx).to_string();
                self.has_custom = !text.is_empty();
                Custom { text }
            }
            Group::Listen => Listen {
                http: text("ui-site-http"),
                https: self.https,
                port: text("ui-site-https-port"),
                binding: self.binding.clone(),
                issue: self.issue,
                redirect: self.redirect_tls,
                hsts: self.hsts,
                http2: self.http2,
            },
            Group::Stats => Stats { enabled: self.stats },
            Group::Users => Users {
                names: self.users.iter().map(|p| value(&p.left)).collect(),
                provided: self.users.iter().map(|u| u.password.is_some()).collect(),
            },
            Group::Limits => Limits {
                limited: self.limited,
                rate: text("ui-site-rate"),
                burst: text("ui-site-burst"),
                ban: self.banning.then(|| SiteBan {
                    maxretry: text("ui-sec-attempts").parse().unwrap_or_default(),
                    findtime: self.window,
                    bantime: self.duration,
                }),
                proxied: self.proxied,
                custom: self.custom_proxy,
                ranges: ui::input_value(&self.ranges, cx).to_string(),
            },
            Group::Routes | Group::Rules => Routes {
                kind: self.kind,
                proxies: self
                    .proxies
                    .iter()
                    .map(|p| SiteProxy {
                        path: value(&p.left),
                        target: value(&p.right),
                        websocket: p.flag,
                    })
                    .collect(),
                rules: self
                    .rules
                    .iter()
                    .map(|p| SiteRule {
                        path: value(&p.left),
                        target: value(&p.right),
                        permanent: p.flag,
                    })
                    .collect(),
                root: text("ui-container-folder"),
                index: text("ui-site-index"),
                redirect: SiteRedirect {
                    target: text("ui-site-target"),
                    permanent: self.permanent,
                    keep_path: self.keep_path,
                },
            },
        };
        self.editor.edit(change);
        self.revision += 1;
        self.validate();
        if matches!(group, Group::Routes | Group::Domains) {
            self.example(cx)
        }
        cx.notify()
    }
    fn validate(&mut self) {
        use SiteField::*;
        self.errors = self.model.check_draft(self.editor.clone());
        self.invalid.clear();
        self.messages.clear();
        for e in &self.errors {
            let message = gpui_kit::SharedString::from(e.message.clone());
            let group = match e.field {
                Domains | DomainTaken => "domains",
                Cert => "cert",
                Proxies => "proxies",
                Rules => "rules",
                RulePath { .. } | RuleTarget { .. } => "rule-row",
                Origin => "origin",
                Users | NoWorker => "users",
                Limit => "limit",
                User { .. } | Password { .. } | Rate | Burst | Ban => "access-row",
                Custom => "custom",
                _ => "",
            };
            if !group.is_empty() {
                self.messages.entry(group).or_insert_with(|| message.clone());
            }
            let input = match e.field {
                Name => &self.fields["ui-manage-name"],
                Http | PortBusy => &self.fields["ui-site-http"],
                Https => &self.fields["ui-site-https-port"],
                Root => &self.fields["ui-container-folder"],
                Index => &self.fields["ui-site-index"],
                Redirect => &self.fields["ui-site-target"],
                Rate => &self.fields["ui-site-rate"],
                Burst => &self.fields["ui-site-burst"],
                Ban => &self.fields["ui-sec-attempts"],
                ProxyPath { row } => &self.proxies[row as usize].left,
                ProxyTarget { row } => &self.proxies[row as usize].right,
                RulePath { row } => &self.rules[row as usize].left,
                RuleTarget { row } => &self.rules[row as usize].right,
                User { row } => &self.users[row as usize].left,
                Password { row } => &self.users[row as usize].right,
                _ => continue,
            };
            self.invalid.insert(input.entity_id(), message);
        }
    }
    fn fail(&mut self, mut error: DraftFailure) {
        self.output = error.output.take().map(Into::into);
        self.failure = Some(error);
    }
    fn wipe(&mut self, w: &mut Window, cx: &mut App) {
        for user in &mut self.users {
            user.password = None;
            ui::fill_input(&user.right, "", w, cx);
        }
    }
    fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let store = self.root.read(cx).features.manage.clone();
        if store.read(cx).sites.saving {
            return;
        }
        self.wipe(w, cx);
        if let Some(ticket) = self.upload.take() {
            self.model.cancel_upload(ticket)
        }
        self.model.bind_site(None);
        store.update(cx, |m, cx| {
            m.sites.form = None;
            cx.notify()
        });
    }
    pub(super) fn request_issue(&mut self, cx: &mut Context<Self>) {
        self.https = true;
        self.binding = None;
        self.cert_index = None;
        self.issue = true;
        self.patch(Group::Listen, cx)
    }
    pub(super) fn uploaded(&mut self, ticket: u64, id: &str, certs: Arc<[CertItem]>, cx: &mut Context<Self>) {
        if self.upload != Some(ticket) {
            return;
        }
        self.upload = None;
        self.certs = certs;
        if let Some(i) = self.certs.iter().position(|c| certs::id(c) == Some(id)) {
            self.select_cert(i, cx)
        }
    }
    fn select_cert(&mut self, index: usize, cx: &mut Context<Self>) {
        self.binding = self.certs[index].binding.clone();
        self.cert_index = Some(index);
        self.issue = false;
        self.patch(Group::Listen, cx)
    }
    fn pick(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if index < self.certs.len() {
            self.select_cert(index, cx)
        } else if index == self.certs.len() && self.original.is_none() {
            self.request_issue(cx)
        } else {
            upload::open(&self.root.read(cx).features.manage.clone(), None, w, cx);
            self.upload = self.model.upload_state().map(|u| u.ticket)
        }
    }
    pub(super) fn bind(&mut self, site: &IssueSite, id: String, w: &mut Window, cx: &mut Context<Self>) {
        self.https = true;
        self.binding = Some(CertRef::Rokan { id });
        self.issue = false;
        self.cert_index = self.certs.iter().position(|c| c.binding == self.binding);
        ui::fill_input(&self.fields["ui-site-https-port"], site.port.to_string(), w, cx);
        self.redirect_tls = site.redirect;
        self.hsts = site.hsts;
        self.http2 = site.http2;
        self.patch(Group::Listen, cx)
    }
    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.https
            && let Some(cert) = self.cert_index.and_then(|i| self.certs.get(i))
        {
            let missing = self.editor.uncovered(cert.dns_names.as_ref().unwrap_or(&cert.names).clone());
            if !missing.is_empty() {
                let message = tf("manage-cert-uncovered", &[("domains", Arg::Str(missing.join(&t("list-separator"))))]);
                let owner = cx.weak_entity();
                let revision = self.revision;
                sheet::ask(
                    move |_| ui::confirm_dialog(t("ui-site-uncovered"), message.clone(), t("ui-site-bind"), true),
                    |_| true,
                    move |yes, w, cx| {
                        if yes {
                            let _ = owner.update(cx, |f, cx| {
                                if f.revision == revision {
                                    f.save(w, cx)
                                }
                            });
                        }
                    },
                    w,
                    cx,
                );
                return;
            }
        }
        self.save(w, cx)
    }
    pub(super) fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let store = self.root.read(cx).features.manage.clone();
        let m = store.read(cx);
        if !m.can_edit() || m.sites.form.as_ref() != Some(&cx.entity()) || !self.errors.is_empty() {
            return;
        }
        let users = self
            .users
            .iter_mut()
            .map(|u| SiteUser {
                name: ui::input_value(&u.left, cx).to_string(),
                password: u.password.take(),
            })
            .collect();
        let issue = self.https && self.issue;
        let work = self.model.save_site(self.editor.clone(), users);
        self.wipe(w, cx);
        if !self.users.is_empty() {
            self.patch(Group::Users, cx)
        }
        let owner = cx.entity();
        store.update(cx, |m, cx| {
            if issue {
                m.sites.form = None
            }
            m.finish_edit(work, cx, move |m, result, cx| {
                if result.saved.is_none() {
                    m.sites.form = Some(owner.clone())
                }
                if let Some(error) = result.failure {
                    owner.update(cx, |f, cx| {
                        f.fail(error);
                        cx.notify()
                    });
                } else if result.saved.is_some() {
                    m.sites.form = None;
                    m.model.bind_site(None)
                }
            });
        });
    }
    fn fill(&mut self, name: &str, domains: &str, target: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.name = name.into();
        for (key, v) in [("ui-manage-name", name.to_string()), ("ui-container-folder", format!("/var/www/{name}"))] {
            ui::fill_input(&self.fields[key], v, w, cx);
        }
        ui::fill_input(&self.domains, domains.to_owned(), w, cx);
        ui::fill_input(&self.proxies[0].right, target.to_owned(), w, cx);
        for g in [Group::Name, Group::Domains, Group::Routes] {
            self.patch(g, cx)
        }
    }
    fn reread(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let store = self.root.read(cx).features.manage.clone();
        let m = store.read(cx);
        let Some(row) = m
            .sites
            .view
            .as_ref()
            .and_then(|v| v.sites.iter().find(|r| r.name.as_ref() == Some(&self.name)))
            .cloned()
        else {
            return;
        };
        self.reread_id += 1;
        let request = self.reread_id;
        let revision = self.revision;
        let name = self.name.clone();
        let work = m.model.select_site(&row);
        let generation = m.generation;
        cx.spawn_in(w, async move |weak, cx| {
            work.wait().await;
            let _ = cx.update(|w, cx| {
                store.update(cx, |m, cx| m.update(cx));
                let m = store.read(cx);
                if m.generation != generation || m.sites.form.as_ref().map(Entity::downgrade) != Some(weak.clone()) {
                    return;
                }
                if let Some(detail) = &m.sites.pane.detail
                    && detail.settings.name == name
                    && m.sites.form.as_ref().is_some_and(|form| {
                        let f = form.read(cx);
                        f.revision == revision && f.reread_id == request && f.name == name
                    })
                {
                    let _ = weak.update(cx, |f, cx| f.wipe(w, cx));
                    edit(&store, w, cx);
                }
            });
        })
        .detach()
    }
    fn picker(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let id = gpui_kit::ElementId::from("site-cert-menu");
        let theme = self.root.read(cx).theme();
        let certs = self.certs.clone();
        let create = self.original.is_none();
        let selected = self.cert_index.or(self.issue.then_some(self.certs.len())).unwrap_or(0);
        let owner = cx.entity();
        let current = self.cert_index;
        let entries = move || {
            let mut items = Vec::new();

            let pick = |index| {
                let owner = owner.clone();
                let inventory = certs.clone();
                move |w: &mut Window, cx: &mut App| {
                    owner.update(cx, |f, cx| {
                        if Arc::ptr_eq(&inventory, &f.certs) {
                            f.pick(index, w, cx)
                        }
                    })
                }
            };
            for (i, cert) in certs.iter().enumerate() {
                let mut entry = ui::MenuItem::choice(cert_primary_name(cert), current == Some(i), pick(i));
                entry.shortcut = Some(cert_expiry(cert.status, cert.days, false));
                items.push(entry)
            }
            if create {
                let mut entry = ui::MenuItem::new(t("manage-issue-start") + "…", Glyph::Plus, pick(items.len()));
                entry.id = Some("site-cert-issue".into());
                items.push(entry)
            }
            let mut upload = ui::MenuItem::new(t("manage-cert-upload") + "…", Glyph::Export, pick(items.len()));
            upload.id = Some("site-cert-upload".into());
            items.push(upload);
            items
        };
        let name = if self.issue {
            t("manage-issue-start") + "…"
        } else if let Some(cert) = self.cert_index.map(|i| &self.certs[i]) {
            format!("{} · {}", cert.issuer, cert_site_expiry(cert))
        } else {
            t("ui-site-select-cert")
        };

        let trigger = ui::dropdown_trigger(t("ui-site-select-cert").into(), Some(&Choice::new(name)), busy, theme)
            .w_full()
            .when(self.messages.contains_key("cert"), |b| {
                b.border(px(theme.metrics.accent_line)).border_color(theme.color(StatusWarn))
            })
            .debug_selector(|| "site-cert-picker".into());
        let mut body = div().flex().flex_col().gap(px(theme.metrics.spacing[1])).flex_1().min_w_0().child(
            div()
                .text_color(theme.color(TextTertiary))
                .text_size(px(theme.metrics.caption))
                .child(t("ui-cert-file")),
        );
        let mut menu = ui::deferred_menu(id, trigger, selected, self.root.clone(), cx, entries);
        menu.sample = self.menu_sample.clone();
        body = body.child(menu);
        if self.issue {
            body = body.child(
                div()
                    .text_color(theme.color(TextTertiary))
                    .text_size(px(theme.metrics.caption))
                    .child(t("ui-issue-site-note")),
            )
        }
        body.children(self.error("cert", theme))
    }
    fn error(&self, key: &'static str, theme: &Theme) -> Option<gpui_kit::Stateful<Div>> {
        self.messages.get(key).map(|msg| {
            ui::alert_text(format!("site-{key}-error"), msg.clone(), theme)
                .text_size(px(theme.metrics.caption))
                .debug_selector(move || format!("site-{key}-error"))
        })
    }
}

impl Render for Form {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use Group::*;
        let root = self.root.clone();
        let store = root.read(cx).features.manage.clone();
        let busy = store.read(cx).sites.saving;
        let can = store.read(cx).can_edit();
        let (real, worker) = store.read(cx).sites.view.as_ref().map_or((false, false), |v| (v.realip, v.worker_group));
        let picker = self.https.then(|| self.picker(busy, cx));
        let expanded = self.expanded[0] && self.kind != SiteType::Redirect || self.expanded[1..].contains(&true);
        let keys = ["ui-site-rules", "ui-sec-origin", "ui-site-access", "ui-site-custom"];
        let motion = root.read(cx).theme().motion;
        let progress = std::array::from_fn::<_, 4, _>(|i| ui::motion::expansion(keys[i], self.expanded[i], motion, w, cx));
        let theme = root.read(cx).theme();
        let m = &theme.metrics;
        let fade = w.pixel_snap(px(m.h28));
        let row = || div().flex().items_center().gap(px(m.spacing[1]));
        let col = || div().flex().flex_col().gap(px(m.spacing[1]));
        let hint = |msg: String| div().text_color(theme.color(TextTertiary)).text_size(px(m.caption)).child(msg);
        let text = |input: &Input, label: Option<&str>, mono| {
            let mut field = ui::text_input(input, theme).mono(mono);
            if let Some(key) = label {
                field = field.label(t(key))
            }
            if let Some(msg) = self.invalid.get(&input.entity_id()) {
                field = field.error(msg.clone())
            }
            field.build().into_any_element()
        };
        let field = |key: &'static str| {
            let label = if key == "ui-site-https-port" { "ui-editor-port" } else { key };
            let mono = !matches!(key, "ui-site-rate" | "ui-site-burst" | "ui-sec-attempts");
            div().min_w_0().child(text(&self.fields[key], Some(label), mono))
        };
        let area = |key: &'static str, i: &Area, height| {
            ui::site_text(i, height, self.messages.contains_key(key), Regular, theme, cx).debug_selector(move || format!("site-{key}"))
        };
        let separator = || div().flex_none().h(px(m.separator)).bg(theme.color(Hairline));
        let heading = |title: String| div().font_weight(ui::SEMIBOLD).text_size(px(m.title)).child(title);
        let state = if busy { Disabled } else { Normal };
        let choice = |title: &str| Choice::new(title.to_owned()).disabled(busy);
        let methods = |[permanent, temporary]: [&str; 2]| {
            vec![
                choice(permanent).help(t("ui-tip-redirect-301")),
                choice(temporary).help(t("ui-tip-redirect-302")),
            ]
        };
        let toggle = |key: &'static str, on, enabled: bool, group, set: fn(&mut Self, bool)| {
            let owner = cx.entity();
            ui::toggle(t(key), on, if enabled && !busy { Normal } else { Disabled }, theme).on_change(move |v, _, _, cx| {
                owner.update(cx, |f, cx| {
                    set(f, v);
                    f.patch(group, cx)
                })
            })
        };
        let check = |label: String, on, group, set: fn(&mut Self)| {
            let owner = cx.entity();
            ui::labeled_checkbox(label, on, false, state, theme).on_change(move |_, _, _, cx| {
                owner.update(cx, |f, cx| {
                    set(f);
                    f.patch(group, cx)
                })
            })
        };
        let mut main = col().px(px(m.spacing[0])).gap(px(m.spacing[2]));
        let kinds = [SiteType::Proxy, SiteType::Static, SiteType::Redirect];
        let width = px(m.h32 * 7.25);
        let kind = col()
            .w(width)
            .flex_none()
            .child(hint(t("ui-site-type")))
            .child(
                ui::seg_control(
                    "site-type",
                    [
                        ("manage-site-proxy", "ui-tip-site-proxy"),
                        ("manage-site-static", "ui-tip-site-static"),
                        ("manage-site-redirect-type", "ui-tip-site-redirect"),
                    ]
                    .map(|(k, help)| Choice::new(t(k)).help(t(help)).disabled(busy || self.original.is_some()))
                    .into(),
                    kinds.iter().position(|k| *k == self.kind).unwrap(),
                    Regular,
                    theme,
                    cx.listener(move |f, i: &usize, _, cx| {
                        f.kind = kinds[*i];
                        f.patch(Routes, cx)
                    }),
                )
                .self_start(),
            )
            .child(hint(t("ui-site-locked")));
        let name = col()
            .flex_1()
            .min_w_0()
            .child(field("ui-manage-name"))
            .child(hint(tf("ui-site-name-hint", &[("name", Arg::Str(self.name.clone()))])));
        main = main
            .child(row().items_start().gap(px(m.spacing[2])).child(kind).child(name))
            .child(
                col()
                    .child(hint(t("ui-cert-domains")))
                    .child(area("domains", &self.domains, m.h28 * 2.))
                    .children(self.error("domains", theme))
                    .child(hint(t("ui-site-domains-hint"))),
            )
            .child(
                col()
                    .child(div().w(width).child(field("ui-site-http")))
                    .child(hint(t(if self.issue && self.https { "ui-issue-port" } else { "ui-site-http-hint" }))),
            )
            .child(separator())
            .child(
                row()
                    .justify_between()
                    .child(heading("HTTPS".into()))
                    .child(toggle("ui-site-https", self.https, true, Listen, |f, v| f.https = v)),
            );
        if let Some(picker) = picker {
            main = main
                .child(
                    row()
                        .items_start()
                        .child(picker)
                        .child(div().w(px(m.h56 * 2.)).flex_none().child(field("ui-site-https-port"))),
                )
                .child(
                    row()
                        .gap(px(m.spacing[4]))
                        .child(check(t("ui-site-redirect-https"), self.redirect_tls, Listen, |f| {
                            f.redirect_tls = !f.redirect_tls
                        }))
                        .child(check("HTTP/2".into(), self.http2, Listen, |f| f.http2 = !f.http2))
                        .child(check("HSTS".into(), self.hsts, Listen, |f| f.hsts = !f.hsts)),
                );
            if self.hsts {
                main = main.child(hint(t("ui-site-hsts")).text_color(theme.color(StatusWarn)))
            }
        }
        let pairs = |rows: &[Pair], kind: Group| {
            let users = kind == Users;
            let rules = kind == Rules;
            let mut body = col().gap(px(m.spacing[2]));
            let left = px(if users { m.h32 * 5. } else { m.h56 * 2. });
            let mut add = Some(
                ui::button(t(if users { "ui-site-add-user" } else { "ui-fw-add" }), TextButton, Compact)
                    .disabled(busy)
                    .icon(Glyph::Plus)
                    .id(if users {
                        "add-user"
                    } else if rules {
                        "add-rule"
                    } else {
                        "add-proxy"
                    })
                    .on_click(cx.listener(move |f, _, w, cx| f.add(kind, w, cx)))
                    .build(theme),
            );
            if !users {
                body = body.child(
                    row()
                        .justify_between()
                        .child(heading(t(if rules { "ui-site-rules" } else { "manage-site-proxy" })))
                        .children(add.take()),
                );
            }
            if !rules && !rows.is_empty() {
                body = body.child(
                    row()
                        .child(hint(t(if users { "ui-editor-user" } else { "ui-files-path" })).w(left))
                        .child(hint(t(if users { "ui-auth-password" } else { "ui-site-target" }))),
                )
            }
            for (i, p) in rows.iter().enumerate() {
                let mut line = row()
                    .items_start()
                    .id((
                        if users {
                            "user"
                        } else if rules {
                            "rule"
                        } else {
                            "proxy"
                        },
                        i,
                    ))
                    .child(div().w(left).flex_none().child(text(&p.left, None, !users)))
                    .child(div().flex_1().min_w_0().child(text(&p.right, None, !users)));
                if rules {
                    line = line.child(ui::seg_control(
                        "method",
                        methods(["301", "302"]),
                        usize::from(!p.flag),
                        Compact,
                        theme,
                        cx.listener(move |f, v: &usize, _, cx| {
                            f.rules[i].flag = *v == 0;
                            f.patch(Routes, cx)
                        }),
                    ))
                } else if !users {
                    let owner = cx.entity();
                    line = line.child(ui::labeled_checkbox("WebSocket", p.flag, false, state, theme).on_change(move |_, _, _, cx| {
                        owner.update(cx, |f, cx| {
                            f.proxies[i].flag = !f.proxies[i].flag;
                            f.patch(Routes, cx)
                        })
                    }))
                }
                let label = tf(
                    if users {
                        "ui-site-remove-user"
                    } else if rules {
                        "ui-site-remove-rule"
                    } else {
                        "ui-site-remove-proxy"
                    },
                    &[("row", Arg::Str((i + 1).to_string()))],
                );
                body = body.child(
                    line.child(
                        ui::icon_button(label, Glyph::Trash, ui::IconButtonSize::Inline)
                            .id("site-remove")
                            .look(ui::IconLook::Bare)
                            .disabled(busy)
                            .on_click(cx.listener(move |f, _, w, cx| {
                                if users {
                                    let u = f.users.remove(i);
                                    ui::fill_input(&u.right, "", w, cx);
                                    f.patch(Users, cx)
                                } else {
                                    if rules {
                                        f.rules.remove(i);
                                    } else {
                                        f.proxies.remove(i);
                                    }
                                    f.patch(Routes, cx)
                                }
                            }))
                            .build(theme),
                    ),
                )
            }
            body.children(add.map(|button| button.self_start()))
        };
        main = main.child(separator());
        main = match self.kind {
            SiteType::Proxy => main.child(pairs(&self.proxies, Routes)).children(self.error("proxies", theme)),
            SiteType::Static => main
                .child(heading(t("ui-site-root")))
                .child(field("ui-container-folder"))
                .child(hint(self.root_hint.clone()))
                .child(field("ui-site-index"))
                .child(hint(t("ui-site-index-hint"))),
            SiteType::Redirect => main
                .child(heading(t("manage-site-redirect-type")))
                .child(field("ui-site-target"))
                .child(hint(t("ui-site-method")))
                .child(
                    ui::seg_control(
                        "redirect-method",
                        methods([&t("ui-site-permanent"), &t("ui-site-temporary")]),
                        usize::from(!self.permanent),
                        Regular,
                        theme,
                        cx.listener(|f, i: &usize, _, cx| {
                            f.permanent = *i == 0;
                            f.patch(Routes, cx)
                        }),
                    )
                    .self_start(),
                )
                .child(row().child(ui::tooltip(
                    "site-keep-tip",
                    t("ui-tip-redirect-keep"),
                    check(t("ui-site-keep"), self.keep_path, Routes, |f| f.keep_path = !f.keep_path),
                    theme,
                ))),
        };
        if !self.example.is_empty() {
            main = main.child(hint(self.example.clone()))
        }
        let mut options = col().px(px(m.spacing[0])).flex_none();
        for (i, key) in keys.into_iter().enumerate() {
            if i == 0 && self.kind == SiteType::Redirect {
                continue;
            }
            let status = match i {
                0 if !self.rules.is_empty() => self.rules.len().to_string(),
                0 => t("ui-shortcut-none"),
                1 | 2 => t(if if i == 1 { self.proxied } else { !self.users.is_empty() || self.limited } {
                    "ui-site-on"
                } else {
                    "ui-site-off"
                }),
                _ => t(if !self.has_custom { "ui-shortcut-none" } else { "ui-site-on" }),
            };
            if i != 2 {
                options = options.child(separator());
            }
            let title = t(key);
            let open = self.expanded[i];
            let heading = ui::disclosure(key, format!("{title} · {status}"), open)
                .caret(10. * m.scale, TextEmphasis)
                .build(theme)
                .justify_start()
                .disabled(busy)
                .flex_none()
                .h(px(m.h24))
                .w_full()
                .debug_selector(move || format!("{key}-header"))
                .child(div().debug_selector(move || key.into()).child(title))
                .child(div().flex_1())
                .child(hint(status).debug_selector(move || format!("{key}-status")))
                .on_click(cx.listener(move |f, _, _, cx| {
                    f.expanded[i] = !f.expanded[i];
                    f.expanding = if f.expanded[i] { Some(i) } else { f.expanding.filter(|&e| e != i) };
                    cx.notify()
                }));
            let mut section = div().flex().flex_col().flex_none().child(heading);
            if progress[i].shown() {
                let mut body = col().opacity(progress[i].progress);
                match i {
                    0 => body = body.child(pairs(&self.rules, Rules)),
                    1 => {
                        body = body
                            .child(ui::tooltip(
                                "site-origin-tip",
                                t("ui-tip-real-ip"),
                                row()
                                    .debug_selector(|| "site-origin-row".into())
                                    .justify_between()
                                    .child(t("ui-sec-proxy"))
                                    .child(toggle("ui-sec-proxy", self.proxied, real || self.proxied, Limits, |f, v| f.proxied = v)),
                                theme,
                            ))
                            .child(hint(t(if real { "ui-sec-real" } else { "manage-origin-unsupported" })));
                        if self.proxied {
                            body = body.child(t("ui-sec-provider")).child(
                                ui::seg_control(
                                    "origin",
                                    vec![choice("Cloudflare"), choice(&t("ui-sec-custom"))],
                                    self.custom_proxy as usize,
                                    Regular,
                                    theme,
                                    cx.listener(|f, i: &usize, _, cx| {
                                        f.custom_proxy = *i == 1;
                                        f.patch(Limits, cx)
                                    }),
                                )
                                .self_start(),
                            );
                            if self.custom_proxy {
                                body = body.child(t("ui-sec-ranges")).child(area("origin", &self.ranges, m.h32 * 2.))
                            }
                            body = body.child(hint(t(if self.custom_proxy { "ui-sec-ranges-note" } else { "ui-sec-cloud" })));
                        }
                    }
                    2 => {
                        let owner = cx.entity();
                        body = body.child(
                            row().justify_between().child(t("ui-site-password")).child(
                                ui::toggle(
                                    t("ui-site-password"),
                                    !self.users.is_empty(),
                                    if !busy && (worker || !self.users.is_empty()) { Normal } else { Disabled },
                                    theme,
                                )
                                .on_change(move |on, _, w, cx| {
                                    owner.update(cx, |f, cx| {
                                        if on {
                                            f.add(Users, w, cx)
                                        } else {
                                            f.wipe(w, cx);
                                            f.users.clear();
                                            f.patch(Users, cx)
                                        }
                                    })
                                }),
                            ),
                        );
                        if !worker {
                            body = body.child(hint(t("manage-site-no-worker")).text_color(theme.color(StatusWarn)))
                        }
                        if !self.users.is_empty() {
                            body = body.child(pairs(&self.users, Users)).child(hint(t("ui-site-password-note")))
                        }
                        let mut limits = ui::vstack(theme.metrics.spacing[0]).child(row().justify_between().child(t("ui-site-limit")).child(toggle(
                            "ui-site-limit",
                            self.limited,
                            true,
                            Limits,
                            |f, v| f.limited = v,
                        )));
                        if self.limited {
                            limits = limits
                                .child(
                                    row()
                                        .items_start()
                                        .child(field("ui-site-rate").debug_selector(|| "site-rate".into()).flex_1())
                                        .child(
                                            ui::vstack(theme.metrics.spacing[0])
                                                .flex_1()
                                                .min_w_0()
                                                .child(field("ui-site-burst"))
                                                .child(hint(t("ui-site-burst-note")).line_height(px(14. * m.scale))),
                                        ),
                                )
                                .child(row().justify_between().child(t("ui-sec-limit")).child(toggle(
                                    "ui-sec-limit",
                                    self.banning,
                                    self.ban_unavailable.is_none() || self.banning,
                                    Limits,
                                    |f, v| f.banning = v,
                                )));
                            if let Some(why) = &self.ban_unavailable {
                                limits = limits.child(hint(why.clone()))
                            }
                            if self.banning {
                                let duration = |seconds, window| {
                                    let change = cx.listener(move |f, v: &u32, _, cx| {
                                        if window {
                                            f.window = *v
                                        } else {
                                            f.duration = *v
                                        }
                                        f.patch(Limits, cx)
                                    });
                                    security_sheets::duration(seconds, window, busy, theme, change)
                                };
                                limits = limits
                                    .child(
                                        row()
                                            .child(field("ui-sec-attempts").debug_selector(|| "site-attempts".into()).flex_1())
                                            .child(duration(self.window, true))
                                            .child(duration(self.duration, false)),
                                    )
                                    .child(
                                        hint(t(if self.proxied { "ui-sec-web-proxy" } else { "ui-sec-web" }))
                                            .mt(px(m.spacing[0]))
                                            .line_height(px(m.caption))
                                            .debug_selector(|| "site-ban-hint".into()),
                                    )
                            }
                        }
                        body = body.child(limits);
                    }
                    _ => body = body.child(area("custom", &self.custom, m.h32 * 3.)).child(hint(t("ui-site-custom-note"))),
                }
                section = section.child(progress[i].body(("site-section", i), body));
                if self.expanding == Some(i) {
                    let (handle, owner) = (self.scroll.clone(), cx.weak_entity());
                    section = section.on_children_prepainted(move |parts, w, cx| {
                        if owner.update(cx, |f, _| f.expanding.take()).ok().flatten().is_none() {
                            return;
                        }
                        let (top, bottom, view, offset) = (parts[0].top(), parts[1].bottom(), handle.bounds(), handle.offset());
                        let shift = if top < view.top() || bottom - top > view.size.height - fade {
                            view.top() - top
                        } else {
                            (view.bottom() - fade - bottom).min(px(0.))
                        };
                        handle.set_offset(gpui_kit::point(offset.x, offset.y + shift));
                        let owner = owner.clone();
                        w.defer(cx, move |_, cx| {
                            let _ = owner.update(cx, |_, cx| cx.notify());
                        })
                    })
                }
            }
            options = options.child(section);
            let group = ["rules", "origin", "users", "custom"][i];
            options = options.children(self.error(group, theme));
            if i == 0 && !self.expanded[i] {
                options = options.children(self.error("rule-row", theme))
            }
            if i == 2 {
                options = options.children(self.error("limit", theme));
                if !self.expanded[i] {
                    options = options.children(self.error("access-row", theme))
                }
                if !self.users.is_empty() && (!self.https || self.binding.is_none()) {
                    options = options.child(
                        hint(t(if self.issue && self.https { "ui-issue-plain" } else { "ui-site-plain" }))
                            .text_color(theme.color(StatusWarn))
                            .debug_selector(|| "site-password-warning".into()),
                    )
                }
                options = options
                    .child(separator())
                    .child(
                        row()
                            .child(toggle("ui-site-stats-toggle", self.stats, true, Stats, |f, v| f.stats = v))
                            .child(t("ui-site-stats-toggle")),
                    )
                    .child(hint(t("ui-site-stats-toggle-note")))
            }
        }
        let scroll = ui::scroll(
            "site-form-fields",
            div().min_h_0().when(self.overflow, |e| e.pb(fade)).child(main),
            ui::ScrollAxis::Vertical,
        )
        .handle(&self.scroll)
        .reveal_with(Rc::new(Reveal(self.scroll.clone(), if self.overflow { fade } else { px(0.) })));
        let (scroll, pinned) = if expanded { (scroll.child(options), None) } else { (scroll, Some(options)) };
        let (handle, owner, overflow) = (self.scroll.clone(), cx.weak_entity(), self.overflow);
        let watch = gpui_kit::canvas(
            |_, _, _| (),
            move |_, _, w, cx| {
                let next = handle.max_offset().y > if overflow { fade } else { px(0.) };
                if next != overflow {
                    w.defer(cx, move |_, cx| {
                        let _ = owner.update(cx, |f, cx| {
                            f.overflow = next;
                            cx.notify()
                        });
                    })
                }
            },
        )
        .absolute()
        .size_0();
        let paper = theme.color(PanelRaised);
        let area = div()
            .relative()
            .flex()
            .flex_col()
            .map(|e| {
                if self.failure.is_some() {
                    e.min_h(px(m.h32 * 3.)).flex_shrink(1000.)
                } else {
                    e.min_h_0()
                }
            })
            .child(scroll)
            .child(watch)
            .when(self.overflow, |e| {
                e.child(
                    div()
                        .debug_selector(|| "site-form-fade".into())
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(fade)
                        .bg(gpui_kit::linear_gradient(
                            180.,
                            gpui_kit::linear_color_stop(paper.opacity(0.), 0.),
                            gpui_kit::linear_color_stop(paper, 1.),
                        )),
                )
            });
        let chrome = 2. * m.spacing[4] + m.h56 + m.editor_footer_height + 2. * m.spacing[3] + 4. * m.separator;
        let mut body = div()
            .flex()
            .flex_col()
            .max_h(ui::dialog_room(w, theme).height - px(chrome))
            .child(area)
            .children(pinned);
        if let Some(e) = &self.failure {
            let mut banner = ui::panel_banner(e.title.clone().unwrap_or_else(|| e.message.clone()), theme).warning();
            if e.title.is_some() {
                banner = banner.detail(e.message.clone())
            }
            if e.conflict && !busy {
                banner = banner.button("site-reread", t("ui-site-reread"), cx.listener(|f, _, w, cx| f.reread(w, cx)))
            }
            body = body.child(banner.into_element().mt(px(m.spacing[1])));
            if let Some(output) = &self.output {
                body = body.child(output.view("site-diagnostic", theme).mt(px(m.spacing[1])).flex_shrink_1().min_h_0())
            }
        }
        let title = if self.original.is_some() {
            format!("{} · {}", t("manage-site-save"), self.name)
        } else {
            t("manage-site-create")
        };
        let actions = row()
            .w_full()
            .when_some(self.output.as_ref(), |row, output| row.child(output.copy_button("site-copy-output", theme)))
            .when(self.failure.is_none(), |e| e.child(hint(t("ui-site-save-note")).flex_1()))
            .when(self.failure.is_some(), |e| e.child(div().flex_1()))
            .child(
                ui::button(t("ui-cancel"), Secondary, Regular)
                    .id("site-cancel")
                    .disabled(busy)
                    .on_click(cx.listener(|f, _, w, cx| f.close(w, cx)))
                    .build(theme),
            )
            .child(
                ui::button(
                    t(if self.issue && self.https { "ui-issue-site-save" } else { "ui-site-save" }),
                    Primary,
                    Regular,
                )
                .id("site-save")
                .disabled(!self.errors.is_empty() || !can || busy)
                .on_click(cx.listener(|f, _, w, cx| f.submit(w, cx)))
                .build(theme),
            );
        ui::form_dialog(
            title,
            None,
            body,
            actions,
            theme,
            cx.listener(|f, yes: &bool, w, cx| if *yes { f.submit(w, cx) } else { f.close(w, cx) }),
        )
        .width(ui::FORM_SMALL * m.scale)
    }
}

pub(super) fn sample(page: ShotPage, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> bool {
    use ShotPage::*;
    let security = matches!(
        page,
        ManageSecuritySite | ManageSecuritySiteCustom | ManageSecuritySiteDirect | ManageSecuritySiteMissing
    );
    let issue = matches!(page, ManageCertIssueSiteForm | ManageCertIssueSiteMenu);
    if !security && !issue && !matches!(page, ManageSitesForm | ManageSitesStatic | ManageSitesRedirect | ManageSitesRejected) {
        return false;
    }
    if page == ManageSecuritySiteMissing {
        store.update(cx, |m, _| m.sites.view.as_mut().unwrap().realip = false)
    }
    open(store, w, cx);
    let Some(form) = store.read(cx).sites.form.clone() else { return false };
    form.update(cx, |f, cx| {
        let domains = if security {
            "shop.example.com"
        } else if issue {
            "example.com\nwww.example.com"
        } else {
            "example.com\nwww.example.com\nstatic.example.com"
        };
        f.fill(if security { "shop" } else { "example.com" }, domains, "http://127.0.0.1:3000", w, cx);
        if issue {
            f.request_issue(cx);
            if page == ManageCertIssueSiteMenu {
                f.menu_sample = Some(Default::default());
                f.scroll.scroll_to_bottom();
            }
        } else if security {
            f.limited = true;
            f.banning = page != ManageSecuritySiteMissing;
            if !f.banning {
                f.ban_unavailable = Some(t("ui-sec-need"))
            }
            f.proxied = f.banning && page != ManageSecuritySiteDirect;
            f.custom_proxy = page == ManageSecuritySiteCustom;
            ui::fill_input(&f.ranges, "10.0.0.0/8\n192.0.2.10", w, cx);
            f.expanded = [false, true, true, false];
            f.scroll.scroll_to_top_of_item(1);
            f.patch(Group::Limits, cx)
        } else {
            match page {
                ManageSitesStatic => f.kind = SiteType::Static,
                ManageSitesRedirect => {
                    f.kind = SiteType::Redirect;
                    ui::fill_input(&f.fields["ui-site-target"], "https://api.example.com", w, cx);
                }
                _ => {
                    f.proxies.push(Form::pair(Group::Routes, "/ws/", "http://127.0.0.1:3001", true, w, cx));
                    f.https = true;
                    if let Some(i) = f.certs.iter().position(|c| c.names.iter().any(|n| n == "example.com")) {
                        f.pick(i, w, cx)
                    }
                    if page == ManageSitesRejected {
                        f.fail(DraftFailure {
                            title: None,
                            message: t("manage-site-rejected"),
                            conflict: false,
                            output: Some("nginx: [emerg] unknown directive in /etc/nginx/conf.d/rokan-api.example.com.conf:3".into()),
                            line: None,
                        })
                    }
                }
            }
            f.patch(Group::Routes, cx)
        }
    });
    true
}

pub(super) use super::sites::shot;
#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::Scene;
    use super::*;
    use crate::{
        bridge::{draw, lock_hidden},
        shell::tests::shutdown,
    };
    use futures::executor::block_on;
    use gpui_kit::Focusable as _;
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};

    impl Form {
        pub(in crate::manage) fn pick_upload(&mut self, w: &mut Window, cx: &mut Context<Self>) {
            self.https = true;
            self.pick(self.certs.len() + 1, w, cx);
            assert!(self.upload.is_some());
        }
        pub(in crate::manage) fn configure_request(&mut self, w: &mut Window, cx: &mut Context<Self>) {
            self.hsts = true;
            ui::fill_input(&self.fields["ui-site-https-port"], "8443", w, cx);
            ui::fill_input(&self.fields["ui-site-http"], "8080", w, cx);
            self.pick(self.certs.len(), w, cx);
            assert!(self.errors.iter().any(|i| i.field == SiteField::Http));
            ui::fill_input(&self.fields["ui-site-http"], "80", w, cx);
            self.patch(Group::Listen, cx);
            assert!(self.errors.is_empty() && self.editor.settings().https.is_none());
        }
        pub(in crate::manage) fn issues(&self) -> Vec<SiteField> {
            self.errors.iter().map(|i| i.field).collect()
        }
        pub(in crate::manage) fn check_binding(&self, id: String) {
            assert!(self.https);
            assert_eq!(self.binding, Some(CertRef::Rokan { id }));
        }
    }
    pub(in crate::manage) fn draft(s: &Scene, name: &str, cx: &mut VisualTestContext) -> Entity<Form> {
        cx.update(|w, cx| open(&s.store, w, cx));
        let form = s.store.read_with(cx, |m, _| m.sites.form.clone().unwrap());
        form.update_in(cx, |f, w, cx| {
            f.fill(name, name, "http://127.0.0.1:3000", w, cx);
        });
        draw(cx);
        form
    }
    pub(in crate::manage) fn reject_save(s: &Scene, form: &Entity<Form>, error: ManageFailure, cx: &mut VisualTestContext) {
        s.wait(cx, |m| m.model.settled());
        s.store.read_with(cx, |m, _| {
            assert!(m.sites.permissions().form && m.sites.form.as_ref() == Some(form));
        });
        form.update_in(cx, |f, w, cx| {
            assert!(f.errors.is_empty(), "{:?}", f.errors);
            f.model.sample_failure(error);
            f.save(w, cx);
        });
    }

    #[gpui_kit::test]
    fn site_draft_validation_rejection_and_firewall(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let form = draft(&s, "new.test", cx);
        assert!(cx.update(|w, cx| form.read(cx).fields["ui-manage-name"].focus_handle(cx).is_focused(w)));
        let domains = form.read_with(cx, |f, _| f.domains.clone());
        super::super::tests::assert_tab_leaves(&domains, cx);
        form.update_in(cx, |f, w, cx| {
            ui::fill_input(&f.fields["ui-site-http"], "8098", w, cx);
            f.fields["ui-site-http"].update(cx, |_, cx| cx.emit(InputEvent::Change));
            ui::fill_input(&f.domains, "", w, cx);
            f.domains.update(cx, |_, cx| cx.emit(InputEvent::Change));
        });
        draw(cx);
        form.update_in(cx, |f, w, cx| {
            assert!(f.errors.iter().any(|i| i.field == SiteField::Domains));
            ui::fill_input(&f.domains, "new.test", w, cx);
            f.domains.update(cx, |_, cx| cx.emit(InputEvent::Change));
        });
        draw(cx);
        reject_save(
            &s,
            &form,
            ManageFailure::Diagnostic {
                message: t("manage-site-rejected"),
                detail: "nginx: test:7".into(),
                kind: DiagnosticKind::Rejected,
            },
            cx,
        );
        crate::bridge::wait_until(cx, |cx| form.read_with(cx, |f, _| f.failure.is_some()));
        form.update_in(cx, |f, w, cx| {
            assert_eq!(f.output.as_ref().unwrap().text.as_str(), "nginx: test:7");
            assert_eq!(f.editor.settings().domains, ["new.test"]);
            f.save(w, cx)
        });
        s.wait(cx, |m| m.sites.form.is_none() && m.sites.pane.saved.is_some());
        s.store
            .read_with(cx, |m, _| assert_eq!(m.sites.pane.saved.as_ref().unwrap().result.closed_ports, [8098]));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn form_conflict_preserves_local_draft(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        s.store.update(cx, |m, cx| {
            let index = m
                .sites
                .view
                .as_ref()
                .unwrap()
                .sites
                .iter()
                .position(|r| r.kind == Some(SiteType::Static))
                .unwrap();
            m.select_site(index, cx)
        });
        s.wait(cx, |m| m.sites.pane.detail.is_some() && m.model.settled());
        cx.update(|w, cx| edit(&s.store, w, cx));
        let form = s.store.read_with(cx, |m, _| m.sites.form.clone().unwrap());
        draw(cx);
        assert!(cx.update(|w, cx| form.read(cx).domains.focus_handle(cx).is_focused(w)));
        form.update_in(cx, |f, w, cx| {
            ui::fill_input(&f.domains, "local.test", w, cx);
            f.domains.update(cx, |_, cx| cx.emit(InputEvent::Change))
        });
        draw(cx);
        reject_save(&s, &form, ManageFailure::Conflict { message: "conflict".into() }, cx);
        crate::bridge::wait_until(cx, |cx| form.read_with(cx, |f, _| f.failure.is_some()));
        form.read_with(cx, |f, _| {
            assert!(f.failure.as_ref().unwrap().conflict);
            assert_eq!(f.editor.settings().domains, ["local.test"]);
        });
        form.update_in(cx, |f, w, cx| {
            f.reread(w, cx);
            ui::fill_input(&f.domains, "new.test", w, cx);
            f.domains.update(cx, |_, cx| cx.emit(InputEvent::Change));
        });
        crate::bridge::wait_until(cx, |cx| s.store.read_with(cx, |m, _| m.sites.pane.detail.is_some()));
        crate::shot::finish_frames(cx);
        assert!(s.store.read_with(cx, |m, _| m.sites.form.as_ref() == Some(&form)));
        assert_eq!(form.read_with(cx, |f, _| f.editor.settings().domains), ["new.test"]);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn saving_site_freezes_inputs_until_failure(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let form = draft(&s, "local.test", cx);
        reject_save(&s, &form, ManageFailure::Conflict { message: "conflict".into() }, cx);
        let disabled = |cx: &mut VisualTestContext| {
            form.read_with(cx, |f, cx| {
                (!f.domains.read(cx).is_editable(), !f.fields["ui-manage-name"].read(cx).is_editable())
            })
        };
        assert_eq!(disabled(cx), (true, true));
        s.wait(cx, |m| m.model.settled());
        assert_eq!(disabled(cx), (false, false));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn site_group_errors_follow_their_fields(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let form = draft(&s, "example.test", cx);
        form.update_in(cx, |f, w, cx| ui::fill_input(&f.domains, "x".repeat(200), w, cx));
        crate::shot::finish_frames(cx);
        form.read_with(cx, |f, cx| {
            let field = f.domains.read(cx);
            assert_eq!(field.line_number_width(), px(0.));
            assert!(field.display_map().wrap_row_count() > 1);
        });
        form.update_in(cx, |f, w, cx| {
            ui::fill_input(&f.domains, "", w, cx);
            f.patch(Group::Domains, cx);
            f.https = true;
            f.patch(Group::Listen, cx);
        });
        crate::shot::finish_frames(cx);
        for (field, error) in [("site-domains", "site-domains-error"), ("site-cert-picker", "site-cert-error")] {
            if field == "site-cert-picker" {
                cx.update(|_, cx| form.read(cx).scroll.scroll_to_bottom());
                crate::shot::finish_frames(cx);
            }
            let bounds = cx.debug_bounds(field).unwrap();
            if field == "site-domains" {
                assert_eq!(bounds.size.height, px(72.));
            }
            let message = cx.debug_bounds(error).unwrap();
            assert!(message.top() >= bounds.bottom() && message.top() <= bounds.bottom() + px(9.));
            cx.update(|w, cx| {
                let warn = s.root.read(cx).theme().color(StatusWarn);
                assert!(
                    w.painted_scene()
                        .quads
                        .iter()
                        .any(|q| q.border_color == warn && q.bounds == bounds.scale(w.scale_factor())),
                    "{field}"
                );
            });
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn site_form_shows_collapsed_options_and_password_warning(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let form = draft(&s, "shop.example.test", cx);
        form.update_in(cx, |f, w, cx| {
            assert_eq!(f.expanded, [false; 4]);
            f.add(Group::Users, w, cx);
        });
        crate::shot::finish_frames(cx);
        assert!(cx.debug_bounds("site-password-warning").is_some());
        let left = cx.debug_bounds("ui-sec-origin-header").unwrap().left();
        for (key, status) in [
            ("ui-site-rules", "ui-site-rules-status"),
            ("ui-sec-origin", "ui-sec-origin-status"),
            ("ui-site-access", "ui-site-access-status"),
            ("ui-site-custom", "ui-site-custom-status"),
        ] {
            let title = cx.debug_bounds(key).unwrap();
            let state = cx.debug_bounds(status).unwrap();
            assert_eq!(title.left() - left, px(18.));
            assert!(title.right() < state.left());
            assert!((title.center().y - state.center().y).abs() <= px(1.));
        }
        cx.update(|w, cx| w.click("ui-sec-origin", cx));
        crate::shot::finish_frames(cx);
        let heading = cx.debug_bounds("ui-sec-origin-header").unwrap();
        assert_eq!(cx.debug_bounds("site-origin-row").unwrap().top(), heading.bottom());
        form.read_with(cx, |f, _| assert!(f.errors.iter().any(|e| e.field == SiteField::Password { row: 0 })));
        shutdown(&s.root, cx)
    }
    fn ui_scale(s: &Scene, scale: u32, cx: &mut VisualTestContext) {
        block_on(s.core.settings().set_ui_scale(scale)).unwrap();
        crate::bridge::wait_until(cx, |cx| s.root.read_with(cx, |r, _| r.theme().metrics.scale == scale as f32 / 100.));
    }
    fn https_draft(s: &Scene, cx: &mut VisualTestContext) -> Entity<Form> {
        let form = draft(s, "example.test", cx);
        form.update(cx, |f, cx| {
            f.https = true;
            f.patch(Group::Listen, cx)
        });
        form
    }
    #[gpui_kit::test]
    fn site_form_fields_take_their_height_within_the_window(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let form = https_draft(&s, cx);
        for height in [924., 1200.] {
            cx.simulate_resize(gpui_kit::size(px(1440.), px(height)));
            crate::shot::finish_frames(cx);
            let dialog = cx.debug_bounds("form-dialog").unwrap();
            let fade = cx.debug_bounds("site-form-fade");
            let hit = cx.update(|w, cx| {
                let m = &s.root.read(cx).theme().metrics;
                assert!(
                    dialog.top() >= px(m.spacing[4]) && dialog.bottom() <= px(height - m.spacing[4]),
                    "{height} {dialog:?}"
                );
                let f = form.read(cx);
                let fields = f.scroll.bounds();
                let picker = w.find(gpui_kit::SharedString::from(t("ui-site-select-cert"))).bounds();
                let port = f.fields["ui-site-https-port"].read(cx).input_bounds();
                for shown in [picker, port] {
                    assert_eq!(fields.intersect(&shown), shown, "{height}");
                }
                let target = f.proxies[0].right.read(cx).input_bounds();
                let overflow = f.scroll.max_offset().y > px(0.);
                if height > 924. {
                    assert!(!overflow && fields.intersect(&target) == target);
                }
                assert_eq!(fade.is_some(), overflow, "{height}");
                let content = f.scroll.bounds_for_item(0).unwrap().size.height;
                let padding = f.scroll.max_offset().y - (content - fields.size.height).max(px(0.));
                let snapped = w.pixel_snap(px(m.h28));
                assert!((padding - if overflow { snapped } else { px(0.) }).abs() < px(0.5), "{height} {padding:?}");
                fade.map(|fade| {
                    assert_eq!((fade.bottom(), fade.size.height), (fields.bottom(), snapped));
                    f.scroll.set_offset(gpui_kit::point(px(0.), fade.center().y - target.center().y));
                    gpui_kit::point(target.center().x, fade.center().y)
                })
            });
            if let Some(hit) = hit {
                crate::shot::finish_frames(cx);
                cx.simulate_click(hit, Default::default());
                cx.update(|w, cx| assert!(form.read(cx).proxies[0].right.focus_handle(cx).is_focused(w)));
            }
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn site_form_fade_leaves_once_the_content_just_fits(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        ui_scale(&s, 110, cx);
        let form = draft(&s, "example.test", cx);
        cx.simulate_resize(gpui_kit::size(px(1440.), px(900.)));
        crate::shot::finish_frames(cx);
        assert!(cx.debug_bounds("site-form-fade").is_some());
        let slack = form.read_with(cx, |f, _| f.scroll.bounds_for_item(0).unwrap().size.height - f.scroll.bounds().size.height);
        cx.simulate_resize(gpui_kit::size(px(1440.), px(900.) + slack));
        crate::shot::finish_frames(cx);
        assert!(cx.debug_bounds("site-form-fade").is_none());
        assert_eq!(form.read_with(cx, |f, _| f.scroll.max_offset().y), px(0.));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn site_form_tab_reveal_stops_above_the_fade(cx: &mut TestAppContext) {
        use gpui_kit::test::TestQueryExt;
        for (target, keys) in [("WebSocket", &["tab"][..]), ("Path", &["shift-tab", "tab"]), ("Domains", &["shift-tab"])] {
            let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
            let form = https_draft(&s, cx);
            crate::shot::finish_frames(cx);
            form.update_in(cx, |f, w, cx| {
                let start = match target {
                    "WebSocket" => &f.proxies[0].right,
                    "Path" => &f.proxies[0].left,
                    _ => {
                        f.scroll.set_offset(gpui_kit::point(px(0.), -f.scroll.max_offset().y));
                        &f.fields["ui-site-http"]
                    }
                };
                start.update(cx, |i, cx| i.focus(w, cx))
            });
            draw(cx);
            for key in keys {
                cx.update(|w, cx| w.press(key, cx));
                crate::shot::finish_frames(cx);
            }
            let fade = cx.debug_bounds("site-form-fade").unwrap();
            cx.update(|w, cx| {
                let found = w.find_by_label(target);
                assert_eq!(found.focused(), Some(true), "{target}");
                let (found, fields) = (found.bounds(), form.read(cx).scroll.bounds());
                assert!(found.bottom() <= fade.top() && found.top() >= fields.top(), "{target} {found:?} {fade:?}");
            });
            shutdown(&s.root, cx)
        }
    }
    #[gpui_kit::test]
    fn expanding_custom_configuration_reveals_its_editor(cx: &mut TestAppContext) {
        use base::ReduceMotionPreference::{Allow, Reduce};
        let cases = [
            (Allow, 0, None),
            (Reduce, 0, None),
            (Allow, 12, None),
            (Reduce, 12, None),
            (Allow, 12, Some("ui-sec-origin")),
        ];
        for (motion, rules, collapse) in cases {
            let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
            cx.update(|w, cx| {
                w.activate_window();
                base::set_reduce_motion_preference(motion, cx)
            });
            let form = https_draft(&s, cx);
            cx.update(|w, cx| {
                form.update(cx, |f, cx| {
                    (0..rules).for_each(|_| f.add(Group::Rules, w, cx));
                    f.expanded = [rules > 0, collapse.is_some(), false, false]
                })
            });
            crate::shot::finish_frames(cx);
            form.read_with(cx, |f, _| f.scroll.set_offset(gpui_kit::point(px(0.), -f.scroll.max_offset().y)));
            crate::shot::finish_frames(cx);
            cx.update(|w, cx| w.click("ui-site-custom", cx));
            if let Some(id) = collapse {
                cx.update(|w, cx| w.click(id, cx))
            }
            crate::shot::finish_frames(cx);
            let [editor, fade] = ["site-custom", "site-form-fade"].map(|id| cx.debug_bounds(id).unwrap());
            let fields = form.read_with(cx, |f, _| f.scroll.bounds());
            let case = (motion, rules, collapse);
            assert!(editor.top() >= fields.top() && editor.bottom() <= fade.top(), "{case:?} {editor:?} {fade:?}");
            shutdown(&s.root, cx)
        }
    }
    #[gpui_kit::test]
    fn site_form_failure_keeps_fields_and_footer_in_the_window(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let form = https_draft(&s, cx);
        form.update(cx, |f, cx| {
            f.fail(DraftFailure {
                title: None,
                message: t("manage-site-rejected"),
                conflict: false,
                output: Some("nginx: [emerg] unknown directive\n".repeat(40)),
                line: None,
            });
            cx.notify()
        });
        for (scale, height) in [(100, 600.), (100, 900.), (150, 900.)] {
            ui_scale(&s, scale, cx);
            cx.simulate_resize(gpui_kit::size(px(1440.), px(height)));
            crate::shot::finish_frames(cx);
            let [dialog, custom, banner, output] =
                ["form-dialog", "ui-site-custom-header", "banner-text", "site-diagnostic"].map(|id| cx.debug_bounds(id).unwrap());
            cx.update(|w, cx| {
                let m = &s.root.read(cx).theme().metrics;
                let fields = form.read(cx).scroll.bounds();
                let save = w.find("site-save").bounds();
                assert!(fields.size.height >= px(m.h32 * 3. - 0.5), "{scale} {height} {fields:?}");
                assert!(dialog.bottom() <= px(height - m.spacing[4]), "{scale} {height} {dialog:?}");
                assert!(
                    banner.top() >= custom.bottom() && output.top() >= banner.bottom() && output.bottom() <= save.top(),
                    "{scale} {height}"
                );
                if (scale, height) == (100, 900.) {
                    assert!((output.size.height - px(m.h48 * 4.)).abs() < px(0.5), "{output:?}");
                }
            });
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn trusted_proxy_and_site_ban_options(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let form = draft(&s, "shop", cx);
        form.update(cx, |f, cx| {
            f.expanded[2] = true;
            f.proxied = true;
            f.limited = true;
            f.banning = true;
            f.patch(Group::Limits, cx);
            let settings = f.editor.settings();
            assert_eq!(settings.origin, Some(SiteOrigin::Cloudflare));
            assert_eq!(settings.ban.unwrap().bantime, 3600);
            f.custom_proxy = true;
            f.patch(Group::Limits, cx);
            assert!(f.errors.iter().any(|e| e.field == SiteField::Origin));
        });
        crate::shot::finish_frames(cx);
        let rate = cx.debug_bounds("site-rate").unwrap();
        let attempts = cx.debug_bounds("site-attempts").unwrap();
        let hint = cx.debug_bounds("site-ban-hint").unwrap();
        cx.update(|w, _| {
            let toggle = |key| w.find(gpui_kit::SharedString::from(t(key))).bounds().center().y;
            let label = |b: gpui_kit::Bounds<gpui_kit::Pixels>| b.center().y - px(20.);
            let ban = toggle("ui-sec-limit");
            let distances = [
                label(rate) - toggle("ui-site-limit"),
                ban - rate.bottom(),
                label(attempts) - ban,
                hint.top() - attempts.bottom(),
            ];
            for (actual, expected) in distances.into_iter().zip([24., 34., 25., 8.]) {
                assert!((actual - px(expected)).abs() <= px(1.), "{distances:?}");
            }
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn site_links_and_certificate_coverage(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let form = draft(&s, "api.example.test", cx);
        form.read_with(cx, |f, _| {
            assert!(f.editor.uncovered(vec!["*.example.test".into()]).is_empty());
            assert_eq!(f.editor.uncovered(vec!["example.test".into()]), ["api.example.test"]);
            assert!(f.example.contains("http://127.0.0.1:3000/users"));
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn accepted_include_opens_the_site_form(cx: &mut TestAppContext) {
        for hidden in [true, false] {
            let (s, cx) = Scene::ready(cx, 6, ManageSection::Sites);
            cx.update(|w, cx| open(&s.store, w, cx));
            s.wait(cx, |m| m.packages.pane.prompt.is_some());
            if hidden {
                assert!(s.core.mock_hold("manage".into()));
            }
            s.store.update(cx, |m, cx| {
                assert!(m.sites.form.is_none());
                m.started(m.model.answer_package(m.packages.pane.prompt.as_ref().unwrap().ticket, true), cx)
            });
            if hidden {
                s.hide(cx);
                assert!(s.core.mock_release("manage".into()));
                s.wait(cx, |m| m.model.settled());
                s.store.update(cx, |m, cx| m.update(cx));
                assert!(s.store.read_with(cx, |m, _| m.packages.pane.draft_ticket.is_some() && m.sites.form.is_none()));
                s.raise(None, cx)
            }
            s.wait(cx, |m| m.sites.form.is_some());
            assert!(s.store.read_with(cx, |m, _| m.packages.pane.include_backup.is_some()));
            shutdown(&s.root, cx)
        }
    }
    #[gpui_kit::test]
    fn site_user_passwords_cleared_on_close_and_lock(cx: &mut TestAppContext) {
        for op in ["save", "close", "lock"] {
            let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
            let form = draft(&s, "access.example.test", cx);
            form.update_in(cx, |f, w, cx| {
                f.add(Group::Users, w, cx);
                ui::fill_input(&f.users[0].left, "access", w, cx);
                f.users[0].left.update(cx, |_, cx| cx.emit(InputEvent::Change));
                ui::fill_input(&f.users[0].right, "test-only-input", w, cx);
                f.users[0].right.update(cx, |_, cx| cx.emit(InputEvent::Change));
            });
            draw(cx);
            form.read_with(cx, |f, _| assert!(f.users[0].password.is_some()));
            match op {
                "lock" => {
                    block_on(s.core.set_password(None, "temporary-password".into())).unwrap();
                    lock_hidden(&s.root, cx);
                }
                "save" => form.update_in(cx, |f, w, cx| f.save(w, cx)),
                _ => form.update_in(cx, |f, w, cx| f.close(w, cx)),
            }
            s.wait(cx, |m| m.sites.form.is_none());
            form.read_with(cx, |f, cx| {
                assert!(f.users[0].password.is_none());
                assert!(ui::input_value(&f.users[0].right, cx).is_empty());
            });
            shutdown(&s.root, cx)
        }
    }
    #[gpui_kit::test]
    fn certificate_picker_keyboard_navigation(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let form = draft(&s, "issue.example.test", cx);
        form.update(cx, |f, cx| f.request_issue(cx));
        crate::shot::finish_frames(cx);
        for (field, traversal, key) in [
            ("ui-site-https-port", "shift-tab", "enter"),
            ("ui-site-http", "tab tab", "space"),
            ("ui-site-https-port", "shift-tab", "confirm"),
        ] {
            form.update_in(cx, |f, w, cx| {
                f.scroll.scroll_to_top_of_item(0);
                f.fields[field].update(cx, |i, cx| i.focus(w, cx));
            });
            draw(cx);
            for key in traversal.split_whitespace() {
                cx.update(|w, cx| w.press(key, cx));
                draw(cx);
            }
            cx.update(|w, cx| {
                let picker = w.find(gpui_kit::SharedString::from(t("ui-site-select-cert")));
                assert_eq!(picker.focused(), Some(true), "{traversal}");
                let bounds = picker.bounds().scale(w.scale_factor());
                assert_eq!(bounds.intersect(&form.read(cx).scroll.bounds().scale(w.scale_factor())), bounds);
                assert!(crate::ui::ringed(w, picker.bounds(), s.root.read(cx).theme()), "{traversal}");
            });
            if key == "confirm" {
                cx.dispatch_action(base::actions::Confirm { secondary: false });
            } else {
                cx.simulate_keystrokes(key);
            }
            crate::shot::finish_frames(cx);
            cx.update(|w, _| assert!(w.try_find("site-cert-issue").is_some(), "{key}"));
            cx.simulate_keystrokes("escape");
            crate::shot::finish_frames(cx);
            cx.update(|w, _| assert!(w.try_find("site-cert-issue").is_none()));
        }
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn site_form_cert_picker_upload_and_issue(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let form = draft(&s, "issue.example.test", cx);
        form.update_in(cx, |f, w, cx| {
            f.pick_upload(w, cx);
            f.pick(f.certs.len(), w, cx);
            assert!(f.issue && f.https);
            assert!(f.editor.settings().https.is_none());
            f.close(w, cx)
        });
        s.wait(cx, |m| m.sites.form.is_none());
        shutdown(&s.root, cx)
    }

    crate::shot::shot_tests!(form_shots:
        ManageSitesForm,
        ManageSitesStatic,
        ManageSitesRedirect,
        ManageSitesRejected,
        ManageSecuritySite,
        ManageSecuritySiteCustom,
        ManageSecuritySiteDirect,
        ManageSecuritySiteMissing,
        ManageCertIssueSiteForm,
        ManageCertIssueSiteMenu,
    );
    fn form_shots(cx: &mut TestAppContext, page: ShotPage) {
        use ShotPage::*;
        let (s, cx) = Scene::open(cx, rokan_app::backend::mock::MockScenario::Management);
        cx.update(|w, cx| crate::shot::prepare(page, s.shell.clone(), w, cx));
        crate::shot::wait_ready(cx);
        assert!(s.store.read_with(cx, |m, _| m.sites.form.is_some()));
        if page == ManageSitesRejected {
            let output = cx.debug_bounds("site-diagnostic").unwrap();
            assert!(output.size.height > px(16.) && output.size.height <= px(192.));
            cx.update(|w, _| {
                let copy = w.find("site-copy-output").bounds();
                let cancel = w.find("site-cancel").bounds();
                assert!(copy.right() < cancel.left());
                assert_eq!(copy.center().y, cancel.center().y);
            });
        }
        if page == ManageCertIssueSiteMenu {
            cx.update(|w, cx| {
                assert!(
                    w.within("site-cert-menu")
                        .try_find(gpui_kit::SharedString::from(t("ui-site-select-cert")))
                        .is_some()
                );
                let entry = w.find("site-cert-issue").bounds().scale(w.scale_factor());
                let selected = s.root.read(cx).theme().color(HoverRow);
                assert!(
                    w.painted_scene()
                        .quads
                        .iter()
                        .any(|q| q.background.as_solid() == Some(selected) && q.bounds == entry && q.content_mask.bounds.contains(&entry.center()))
                );
            });
            cx.simulate_keystrokes("escape");
            crate::shot::finish_frames(cx);
            cx.update(|w, _| assert!(w.try_find("site-cert-issue").is_none()));
            cx.update(|w, cx| w.click(gpui_kit::SharedString::from(t("ui-site-select-cert")), cx));
            crate::shot::finish_frames(cx);
            cx.update(|w, _| assert!(w.try_find("site-cert-issue").is_some()));
            assert!(s.store.read_with(cx, |m, _| m.sites.form.is_some()));
        }
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn tray_keeps_failed_site_save_bound(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        let form = draft(&s, "local.test", cx);
        reject_save(
            &s,
            &form,
            ManageFailure::Diagnostic {
                message: t("manage-site-rejected"),
                detail: "nginx: test:7".into(),
                kind: DiagnosticKind::Rejected,
            },
            cx,
        );
        s.hide(cx);
        crate::bridge::wait_until(cx, |cx| form.read_with(cx, |f, _| f.failure.is_some()));
        s.raise(Some(AppPage::Terminal), cx);
        assert!(cx.debug_bounds("site-diagnostic").is_some());
        form.update_in(cx, |f, w, cx| {
            assert_eq!(f.editor.settings().domains, ["local.test"]);
            f.save(w, cx)
        });
        s.wait(cx, |m| m.model.settled() && !m.sites.saving);
        assert!(s.store.read_with(cx, |m, _| m.sites.form.is_none() && m.sites.pane.saved.is_some()));
        shutdown(&s.root, cx)
    }
}
