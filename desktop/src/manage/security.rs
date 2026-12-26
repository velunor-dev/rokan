//! Mirrors Security.swift, ManageStore.swift and ProbeShots.swift. Fixed column
//! widths are from ruleRow and banRow. Cache search and labels on data changes.
use super::*;
use crate::overview::arg;
use gpui_kit::SharedString;
pub(super) use security_sheets::{build, wanted};
use ui::{ButtonKind, ControlSize};

#[derive(Default)]
pub struct State {
    pub(super) pane: SecurityPane,
    pub(super) logins: Option<security_sheets::LoginRows>,
    pub(super) failure: Option<ManageIssue>,
    search: Option<common::ManageSearch>,
    query: String,
    visible: Vec<usize>,
    bans: Vec<BanRow>,
    rules: Vec<[SharedString; 6]>,
    clients: std::collections::HashSet<String>,
}
struct BanRow {
    address: SharedString,
    names: SharedString,
    time: SharedString,
    left: SharedString,
    until: Option<u64>,
    nginx: bool,
}
fn name(p: &SecurityPane, n: &str) -> String {
    if p.manual_rules.iter().any(|v| v == n) {
        t("ui-sec-manual")
    } else {
        n.to_owned()
    }
}
fn left(until: Option<u64>, now: u64) -> SharedString {
    until
        .map_or_else(
            || t("ui-sec-permanent"),
            |v| security_duration(v.saturating_sub(now).min(u32::MAX as u64) as u32),
        )
        .into()
}
impl State {
    pub(super) fn clear(&mut self) {
        *self = Self::default()
    }
    pub(super) fn sync(&mut self, model: &ManageModel, old: &ManageSnapshot, n: &ManageSnapshot, _: &mut Context<ManageStore>) -> bool {
        if old.security_version != n.security_version || old.section != n.section || old.connection_version != n.connection_version || self.pane.state.is_none()
        {
            self.pane = model.security_state();
            self.rebuild(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs());
        }
        if old.login_version != n.login_version || self.logins.is_some() {
            self.logins = model.current_logins().map(|l| security_sheets::LoginRows::new(l, model.bannable_attackers()));
            self.failure = model.login_failure(n.login_version)
        }
        true
    }
    fn rebuild(&mut self, now: u64) {
        let p = &self.pane;
        self.clients = p.clients.iter().cloned().collect();
        self.rules = p
            .rules
            .iter()
            .map(|r| {
                let source = match &r.kind {
                    JailKind::Sshd => "SSH".into(),
                    JailKind::Manual => t("ui-sec-manual"),
                    JailKind::Recidive => t("ui-sec-repeat"),
                    JailKind::Other => t("ui-sec-other"),
                    JailKind::Site { name } => arg("ui-sec-site", "name", name.clone()),
                };
                let settings = r.settings.as_ref();
                let blank = || "—".to_owned();
                let duration = if r.kind == JailKind::Manual {
                    format!("{} / {}", security_duration(3600), security_duration(86400))
                } else {
                    settings.map_or_else(blank, |s| security_duration(s.bantime))
                };
                [
                    name(p, &r.name),
                    source,
                    settings.map_or_else(blank, |s| s.maxretry.to_string()),
                    settings.map_or_else(blank, |s| security_duration(s.findtime)),
                    duration,
                    r.banned.to_string(),
                ]
                .map(Into::into)
            })
            .collect();
        self.bans = p
            .bans
            .iter()
            .flat_map(|b| &b.bans)
            .map(|b| {
                let mut names = Vec::new();
                for n in &b.rules {
                    let value = name(p, n);
                    if !names.contains(&value) {
                        names.push(value)
                    }
                }
                BanRow {
                    address: b.address.clone().into(),
                    names: names.join(", ").into(),
                    time: manage_time(b.at, false).into(),
                    left: left(b.until, now),
                    until: b.until,
                    nginx: b.in_nginx,
                }
            })
            .collect();
        self.filter()
    }
    fn filter(&mut self) {
        let query = rokan_app::text::TextQuery::new(&self.query);
        self.visible.clear();
        self.visible
            .extend(self.bans.iter().enumerate().filter(|(_, b)| query.matches(&b.address)).map(|(i, _)| i))
    }
}
pub(super) fn timer(m: &mut ManageStore, cx: &mut Context<ManageStore>) {
    let now = m.now() as u64;
    if m.sample_time.is_none() && m.security.bans.iter().any(|row| row.until.is_some_and(|end| end > now)) {
        m.every(
            "ban-duration",
            Duration::from_secs(60),
            |m, cx| {
                let now = m.now() as u64;
                let mut changed = false;
                let mut active = false;
                for row in &mut m.security.bans {
                    if let Some(end) = row.until {
                        active |= end > now;
                        let text = left(row.until, now);
                        if text != row.left {
                            row.left = text;
                            changed = true
                        }
                    }
                }
                if !active {
                    m.cancel("ban-duration")
                }
                if changed {
                    cx.notify()
                }
            },
            cx,
        )
    } else {
        m.cancel("ban-duration")
    }
}
fn heading(title: &str, meta: String, theme: &Theme) -> Div {
    ui::panel_header(theme)
        .h(px(theme.metrics.h44))
        .child(div().text_size(px(theme.metrics.title)).font_weight(ui::SEMIBOLD).child(title.to_owned()))
        .child(div().text_size(px(theme.metrics.caption)).text_color(theme.color(TextTertiary)).child(meta))
        .child(div().flex_1())
}
fn open(model: &Arc<ManageModel>, id: &'static str, key: &str, glyph: Glyph, sheet: SecuritySheet, disabled: bool, theme: &Theme) -> ui::ButtonFace {
    let model = model.clone();
    ui::button(t(key), ButtonKind::Secondary, ControlSize::Compact)
        .id(id)
        .icon(glyph)
        .disabled(disabled)
        .on_click(move |_, _, _| model.set_security_sheet(Some(sheet.clone())))
        .build(theme)
}
fn ssh(store: &Entity<ManageStore>, s: &ManageStore, ssh: &SshState, theme: &Theme) -> Div {
    let mut out = div().flex().flex_col();
    let pane = &s.security.pane;
    let model = s.model.clone();
    let disabled = s.refused(ManageAction::Ssh);
    if ssh.socket != SocketMode::None {
        out = out.child(ui::panel_banner(t("ui-sec-socket"), theme).detail(t("ui-sec-socket-detail")))
    }
    if ssh.matches {
        out = out.child(ui::tooltip(
            "ssh-match",
            t("ui-tip-sshd-match"),
            ui::panel_banner(t("ui-sec-matches"), theme),
            theme,
        ))
    }
    if let Some(notice) = &s.firewall.guard.ssh_notice {
        out = out.child(ui::panel_banner(notice.clone(), theme).dismiss("ssh-dismiss", move |_, _, _| model.dismiss_ssh_notice()))
    }
    if let Some(pair) = &pane.migration {
        let ready = pane.link.as_ref().is_some_and(|l| l.port == pair.new);
        let b = ui::panel_banner(arg(if ready { "ui-sec-ready" } else { "ui-sec-switch" }, "port", pair.new.to_string()), theme).detail(arg(
            "ui-sec-old",
            "port",
            pair.old.to_string(),
        ));
        out = if ready {
            let model = s.model.clone();
            let close = ui::button(
                arg("ui-sec-close-old", "port", pair.old.to_string()),
                ButtonKind::Secondary,
                ControlSize::Compact,
            )
            .id("sec-close-old")
            .disabled(disabled)
            .on_click(move |_, _, _| model.set_security_sheet(Some(SecuritySheet::ClosePort)));
            out.child(b.action(close))
        } else {
            out.child(b)
        }
    }
    let current = &ssh.effective;
    let owner = store.clone();
    let header = heading("SSH", t("ui-sec-ssh"), theme)
        .child(
            ui::button(t("ui-sec-logs"), ButtonKind::Secondary, ControlSize::Compact)
                .id("sec-logins")
                .icon(Glyph::Article)
                .on_click(move |_, _, cx| owner.update(cx, |s, cx| s.started(s.model.show_logins(), cx)))
                .build(theme),
        )
        .child(open(
            &s.model,
            "sec-edit",
            "ui-sec-edit",
            Glyph::PencilSimple,
            SecuritySheet::Ssh { initial: current.clone() },
            disabled || pane.link.is_none(),
            theme,
        ));
    let value = |key: &str, v: String| ui::vstack(theme.metrics.spacing[0]).child(firewall_sheets::caption(key, theme)).child(v);
    let on = |v| t(if v { "ui-site-on" } else { "ui-site-off" });
    out.child(header).child(
        div()
            .flex()
            .flex_wrap()
            .p(px(theme.metrics.spacing[2]))
            .gap(px(theme.metrics.spacing[4]))
            .child(value("ui-editor-port", current.ports.iter().map(u16::to_string).collect::<Vec<_>>().join(", ")))
            .child(value("ui-sec-password", on(current.password)))
            .when(current.password != ssh.kbd_interactive, |d| {
                d.child(ui::tooltip(
                    "ssh-kbd",
                    t("ui-tip-kbd"),
                    value("ui-sec-kbd-method", on(ssh.kbd_interactive)),
                    theme,
                ))
            })
            .child(value("ui-sec-key", on(current.pubkey)))
            .map(|d| {
                let root = value("ui-sec-root", root_login_title(current.root));
                if current.root == RootLogin::ProhibitPassword {
                    d.child(ui::tooltip("ssh-root-tip", t("ui-tip-root-keys"), root, theme))
                } else {
                    d.child(root)
                }
            }),
    )
}
fn jail_rows(store: &Entity<ManageStore>, s: &ManageStore, disabled: bool, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let mut table = div().flex().flex_col();
    let header = [
        "ui-sec-name",
        "ui-manage-source",
        "ui-sec-attempts",
        "ui-sec-window",
        "ui-sec-duration",
        "ui-sec-active",
    ]
    .map(|key| SharedString::from(t(key)));
    for (i, cells) in std::iter::once(&header).chain(&s.security.rules).enumerate() {
        let mut line = ui::panel_table_row(i == 0, false, theme);
        for (col, (v, width)) in cells.iter().zip([134., 0., 60., 72., 100., 64.]).enumerate() {
            let help = match (i, col) {
                (0, 1) => Some("ui-tip-jail-source"),
                (0, 2) => Some("ui-tip-jail-attempts"),
                (0, 3) => Some("ui-tip-jail-window"),
                (0, 4) => Some("ui-tip-jail-duration"),
                (_, 1) => match s.security.pane.rules[i - 1].kind {
                    JailKind::Manual => Some("ui-tip-jail-manual"),
                    JailKind::Recidive => Some("ui-tip-jail-recidive"),
                    _ => None,
                },
                _ => None,
            };
            let cell = div()
                .min_w_0()
                .truncate()
                .when(width > 0., |d| d.w(px(width * m.scale)))
                .when(width == 0., |d| d.flex_1());
            line = line.child(match help {
                Some(key) => cell.child(ui::tooltip((key, i), t(key), v.clone(), theme)),
                None => cell.child(v.clone()),
            })
        }
        let mut actions = div().w(px(m.h44 * 2.)).flex().items_center().justify_between();
        if i == 0 {
            actions = actions.child(t("ui-sec-enabled"))
        } else {
            let r = &s.security.pane.rules[i - 1];
            if r.managed
                && matches!(r.kind, JailKind::Sshd | JailKind::Recidive)
                && let Some(settings) = r.settings
            {
                let owner = store.clone();
                let rule = r.clone();
                let model = s.model.clone();
                let edit = r.clone();
                actions = actions
                    .child(
                        ui::toggle(
                            format!("{} {}", t("ui-sec-enabled"), r.name),
                            r.enabled,
                            if disabled { ui::ButtonState::Disabled } else { ui::ButtonState::Normal },
                            theme,
                        )
                        .on_change(move |on, _, _, cx| owner.update(cx, |s, cx| s.started(s.model.edit_jail(rule.clone(), settings, on), cx))),
                    )
                    .child(
                        ui::icon_button(format!("{} {}", t("ui-sec-rule-edit"), r.name), Glyph::PencilSimple, ui::IconButtonSize::Inline)
                            .id(("sec-jail", i))
                            .look(ui::IconLook::Bare)
                            .disabled(disabled)
                            .on_click(move |_, _, _| model.set_security_sheet(Some(SecuritySheet::Jail { rule: edit.clone() })))
                            .build(theme),
                    )
            } else {
                actions = actions.child(ui::tooltip(
                    ("sec-readonly", i),
                    t("ui-tip-jail-readonly"),
                    t(if r.enabled { "ui-manage-enabled" } else { "ui-manage-disabled" }),
                    theme,
                ))
            }
        }
        table = table.child(line.child(actions))
    }
    table
}
fn remove(store: &Entity<ManageStore>, a: String, cx: &mut App) {
    store.update(cx, |m, cx| m.started(m.model.remove_allow(a), cx))
}
fn bans(store: &Entity<ManageStore>, s: &ManageStore, disabled: bool, theme: &Theme) -> Div {
    let state = &s.security;
    let p = &state.pane;
    let m = &theme.metrics;
    let count = p.bans.as_ref().map_or_else(String::new, |l| arg("ui-sec-count", "n", l.total.to_string()));
    let mut out = div().flex().flex_col().child(
        heading(&t("ui-sec-bans"), count, theme)
            .debug_selector(|| "ui-sec-bans".into())
            .when_some(state.search.as_ref(), |d, search| d.child(search.view(theme)))
            .child(open(
                &s.model,
                "sec-ban",
                "ui-sec-add-ban",
                Glyph::Plus,
                SecuritySheet::Ban { address: String::new() },
                disabled || p.link.is_none(),
                theme,
            )),
    );
    if let Some(list) = &p.bans {
        if list.truncated {
            out = out.child(ui::panel_banner(arg("ui-sec-partial", "n", list.total.to_string()), theme))
        }
        if state.visible.is_empty() {
            let text = if state.query.is_empty() {
                arg("ui-sec-count", "n", "0".into())
            } else {
                t("ui-search-empty")
            };
            out = out.child(ui::empty_state(Some(Glyph::ListBullets), text, None, theme).h(px(m.h32 * 3.)).justify_center())
        } else {
            let head = ui::panel_table_row(true, false, theme)
                .child(div().w(px(170. * m.scale)).child(t("ui-sec-address")))
                .child(div().flex_1().child(t("ui-sec-rules")))
                .child(div().w(px(126. * m.scale)).child(t("ui-sec-at")))
                .child(div().w(px(96. * m.scale + m.h40 + m.h28)).child(t("ui-sec-left")));
            out = out.child(head);
            for &i in &state.visible {
                let row = &state.bans[i];
                let address = row.address.clone();
                let owner = store.clone();
                out = out.child(
                    ui::panel_table_row(false, false, theme)
                        .child(div().w(px(170. * m.scale)).truncate().child(address.clone()))
                        .when(state.clients.contains(address.as_ref()), |d| d.child(ui::mark(t("ui-fw-current"), theme)))
                        .when(row.nginx, |d| {
                            d.child(ui::tooltip(("sec-proxy", i), t("ui-sec-web-proxy"), ui::mark(t("ui-sec-nginx"), theme), theme))
                        })
                        .child(div().flex_1().truncate().child(row.names.clone()))
                        .child(div().w(px(126. * m.scale)).child(row.time.clone()))
                        .child(div().w(px(96. * m.scale)).child(row.left.clone()))
                        .child(
                            div().w(px(m.h40 + m.h28)).child(
                                ui::button(t("ui-sec-unban"), ButtonKind::Text, ControlSize::Compact)
                                    .id(("sec-unban", i))
                                    .disabled(disabled)
                                    .on_click(move |_, _, cx| owner.update(cx, |s, cx| s.started(s.model.unban_address(address.to_string()), cx)))
                                    .build(theme),
                            ),
                        ),
                )
            }
        }
    }
    out = out.child(ui::tooltip(
        "sec-allow-tip",
        t("ui-tip-jail-allow"),
        heading(&t("ui-sec-allow"), t("ui-sec-all"), theme).child(open(
            &s.model,
            "sec-allow",
            "ui-sec-add",
            Glyph::Plus,
            SecuritySheet::Allow,
            disabled,
            theme,
        )),
        theme,
    ));
    for (i, a) in p.allow.iter().enumerate() {
        let owner = store.clone();
        let address = a.clone();
        out = out.child(
            ui::panel_table_row(false, false, theme)
                .child(div().font_family(theme.terminal_family.clone()).child(a.clone()))
                .when(state.clients.contains(a), |d| d.child(ui::mark(t("ui-fw-current"), theme)))
                .child(div().flex_1())
                .child(
                    ui::icon_button(format!("{} {a}", t("ui-delete")), Glyph::Trash, ui::IconButtonSize::Inline)
                        .id(("sec-remove", i))
                        .look(ui::IconLook::Bare)
                        .disabled(disabled || p.link.is_none())
                        .on_click(move |_, _, cx| remove(&owner, address.clone(), cx))
                        .build(theme),
                ),
        )
    }
    out.child(firewall_sheets::caption("ui-sec-note", theme).p(px(m.spacing[2])))
}
fn fail2ban(store: &Entity<ManageStore>, s: &ManageStore, state: &SecurityState, theme: &Theme, cx: &App) -> Div {
    let mut body = div().flex().flex_col();
    let disabled = s.refused(ManageAction::Security);
    let package = Package::Fail2ban { epel: false };
    let version = match &state.fail2ban {
        Fail2banState::Missing { epel } => {
            if s.packages.pane.job.is_some() {
                return body;
            }
            let (hint, key) = match epel {
                EpelNeed::Unsupported => ("ui-sec-rhel", "ui-hosts-refresh"),
                EpelNeed::Available => ("ui-sec-epel-note", "ui-sec-epel"),
                EpelNeed::None => ("ui-sec-install-note", "manage-security-install"),
            };
            let owner = store.clone();
            let need = *epel;
            let mut button = ui::button(
                t(key),
                if need == EpelNeed::Unsupported {
                    ButtonKind::Secondary
                } else {
                    ButtonKind::Primary
                },
                ControlSize::Regular,
            )
            .id("sec-install")
            .disabled(need != EpelNeed::Unsupported && s.refused(ManageAction::Package { package }));
            if need == EpelNeed::Unsupported {
                button = button.icon(Glyph::ArrowClockwise)
            }
            return body.child(heading("fail2ban", t("ui-sec-missing"), theme)).child(
                ui::vstack(theme.metrics.spacing[0])
                    .items_start()
                    .p(px(theme.metrics.spacing[3]))
                    .child(
                        div()
                            .max_w(px(theme.metrics.h40 * 10.))
                            .debug_selector(move || hint.into())
                            .text_color(theme.color(TextTertiary))
                            .child(t(hint)),
                    )
                    .child(
                        button
                            .on_click(move |_, _, cx| {
                                owner.update(cx, |s, cx| match need {
                                    EpelNeed::Available => s.model.set_security_sheet(Some(SecuritySheet::Epel)),
                                    EpelNeed::Unsupported => s.refresh(false, cx),
                                    EpelNeed::None => s.started(s.model.request_package(package, PackageAction::Install), cx),
                                })
                            })
                            .build(theme),
                    ),
            );
        }
        Fail2banState::TooOld { version } | Fail2banState::Ready { version, .. } => version,
    };
    let mut header = heading(
        "fail2ban",
        [version.clone(), t("ui-package-source-system")]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
        theme,
    );
    if let Some(installer) = state.installer {
        header = header.child(install::PackageControls { package, installer }.view(store, theme, cx))
    }
    body = body.child(header);
    if s.model.package_check(package).is_some_and(|c| c.version.available.is_some()) {
        body = body.child(firewall_sheets::caption("ui-package-fail2ban-restart", theme).px(px(theme.metrics.spacing[3])))
    }
    let Fail2banState::Ready { running, .. } = &state.fail2ban else {
        return body.child(
            ui::panel_banner(t("ui-sec-old-version"), theme)
                .into_element()
                .debug_selector(|| "ui-sec-old-version".into()),
        );
    };
    body = body.children(added(store, theme, cx));
    if !running {
        body = body.child(
            ui::panel_banner(t("ui-sec-not-running"), theme)
                .into_element()
                .debug_selector(|| "ui-sec-not-running".into()),
        )
    }
    body.child(jail_rows(store, s, disabled || !running, theme))
        .child(bans(store, s, disabled || !running, theme))
}
pub(super) fn added<'a>(store: &Entity<ManageStore>, theme: &'a Theme, cx: &App) -> Option<ui::PanelBanner<'a>> {
    let s = store.read(cx);
    let address = s.firewall.guard.added_self.clone()?;
    let banner = ui::panel_banner(arg("ui-sec-added", "address", address.clone()), theme).detail(t("ui-sec-nat"));
    let owner = store.clone();
    let undo = ui::button(t("ui-sec-undo"), ButtonKind::Secondary, ControlSize::Compact)
        .id("sec-undo")
        .disabled(s.refused(ManageAction::Security))
        .on_click(move |_, _, cx| remove(&owner, address.clone(), cx));
    Some(banner.action(undo))
}
pub(super) fn page(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> AnyElement {
    if store.read(cx).security.search.is_none() {
        let search = common::ManageSearch::new("ui-sec-search", store, w, cx, |s, text, cx| {
            if s.security.query != text {
                s.security.query = text;
                s.security.filter();
                cx.notify()
            }
        });
        store.update(cx, |s, _| s.security.search = Some(search))
    }
    let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
    let theme = root.read(cx).theme();
    let s = store.read(cx);
    let mut body = div().size_full().flex().flex_col();
    let mut scroll = ui::scroll("security-list", div().flex_1().min_h_0(), ui::ScrollAxis::Vertical);
    let state = s.security.pane.state.as_ref();
    if let Some(state) = state {
        let mut meta = s.snapshot.name.clone();
        if let Fail2banState::Ready { running, banned, .. } = state.fail2ban {
            meta.push_str(" · ");
            meta.push_str(&t(if running { "ui-sec-running" } else { "ui-sec-stopped" }));
            if running {
                meta.push_str(" · ");
                meta.push_str(&arg("ui-sec-count", "n", s.security.pane.bans.as_ref().map_or(banned, |b| b.total).to_string()))
            }
        }
        body = body.child(common::info_header(theme).child(meta));
        scroll = if let Some(v) = &state.ssh {
            scroll.child(ssh(store, s, v, theme))
        } else {
            scroll.child(ui::panel_banner(t("ui-sec-no-ssh"), theme))
        }
    }
    scroll = scroll.child(install::view(store, theme, cx));
    if let Some(state) = state
        && s.packages.pane.job.as_ref().is_none_or(|j| j.checking || j.done.is_some())
    {
        scroll = scroll.child(fail2ban(store, s, state, theme, cx))
    }
    body.child(firewall::feedback(store, None, theme, cx)).child(scroll).into_any_element()
}
pub(super) fn inspector(_: &Entity<ManageStore>, _: &mut Window, _: &mut App) -> Option<AnyElement> {
    None
}
pub(super) fn shot(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    firewall::prepare(page, shell, w, cx, security_sample)
}
fn security_sample(page: ShotPage, m: &mut ManageStore, cx: &mut Context<ManageStore>) {
    use ShotPage::*;
    let now = 1_795_932_120;
    m.sample_time = Some(now);
    let address = "198.51.100.23";
    let mut link = SshLink {
        port: 22,
        client: address.into(),
        user: "root".into(),
        method: LoginMethod::Publickey,
    };
    let mut ssh = SshSettings {
        ports: vec![22],
        password: true,
        pubkey: true,
        root: RootLogin::ProhibitPassword,
    };
    let standard = SiteBan {
        maxretry: 5,
        findtime: 600,
        bantime: 3600,
    };
    let rule = |name: &str, kind: JailKind, banned, settings| JailInfo {
        name: name.into(),
        managed: kind != JailKind::Other,
        kind,
        banned,
        settings,
        enabled: true,
    };
    let rules = vec![
        rule("sshd", JailKind::Sshd, 31, Some(standard)),
        rule(
            "recidive",
            JailKind::Recidive,
            4,
            Some(SiteBan {
                maxretry: 5,
                findtime: 86400,
                bantime: 604800,
            }),
        ),
        rule("rokan-manual", JailKind::Manual, 0, None),
        rule("rokan-manual-alt", JailKind::Manual, 1, None),
        rule(
            "rokan-site-shop",
            JailKind::Site {
                name: "shop.example.com".into(),
            },
            1,
            Some(SiteBan {
                maxretry: 30,
                findtime: 60,
                bantime: 3600,
            }),
        ),
        rule("postfix", JailKind::Other, 0, Some(standard)),
    ];
    let addresses = ["203.0.113.45", "203.0.113.77", "192.0.2.14", "2001:db8:4::1f", "192.0.2.200"];
    let names = [
        vec!["sshd"],
        vec!["sshd", "recidive"],
        vec!["rokan-site-shop"],
        vec!["sshd"],
        vec!["rokan-manual-alt"],
    ];
    let rows = names
        .into_iter()
        .enumerate()
        .map(|(i, names)| Ban {
            address: addresses[i].into(),
            rules: names.into_iter().map(String::from).collect(),
            at: now - 240 - i as u64 * 900,
            until: Some(now + [3360, 518400, 2280, 1140, 68400][i]),
            in_nginx: i == 2,
        })
        .collect();
    let mut bans = Some(BanList {
        bans: rows,
        total: 37,
        truncated: false,
    });
    let model = m.model.clone();
    let mut state = model.security_state().state.unwrap();
    let mut sheet = None;
    if page == ManageSecurityJail {
        sheet = Some(SecuritySheet::Jail { rule: rules[0].clone() })
    }
    state.fail2ban = match page {
        ManageSecurityMissing | ManageSecurityInstalling => Fail2banState::Missing { epel: EpelNeed::None },
        ManageSecurityEpel | ManageSecurityConfirmEpel => Fail2banState::Missing { epel: EpelNeed::Available },
        ManageSecurityRhel => Fail2banState::Missing { epel: EpelNeed::Unsupported },
        ManageSecurityOld => Fail2banState::TooOld { version: "0.10.2".into() },
        ManageSecurityStopped => {
            bans = None;
            Fail2banState::Ready {
                version: String::new(),
                running: false,
                rules: vec![],
                allow: vec![],
                banned: 0,
            }
        }
        _ => Fail2banState::Ready {
            version: "1.0.2".into(),
            running: true,
            rules,
            allow: [address, "10.0.0.0/8", "127.0.0.1/8", "::1"].map(String::from).into(),
            banned: 37,
        },
    };
    match page {
        ManageSecurityConfirmEpel => sheet = Some(SecuritySheet::Epel),
        ManageSecurityBan | ManageSecurityRefused => {
            sheet = Some(SecuritySheet::Ban {
                address: if page == ManageSecurityBan { "203.0.113.0/24" } else { address }.into(),
            })
        }
        ManageSecuritySocket => {
            let v = state.ssh.as_mut().unwrap();
            v.socket = SocketMode::Generator;
            v.matches = true
        }
        ManageSecuritySsh | ManageSecurityPassword | ManageSecurityRoot | ManageSecurityKey => {
            if page == ManageSecurityPassword {
                link.method = LoginMethod::Password;
                ssh.password = false
            }
            if page == ManageSecurityRoot {
                ssh.root = RootLogin::No
            }
            if page == ManageSecurityKey {
                ssh.pubkey = false
            }
            sheet = Some(SecuritySheet::Ssh { initial: ssh })
        }
        ManageSecurityVerifying | ManageSecuritySwitch | ManageSecurityClose | ManageSecurityReverted => {
            ssh.ports = vec![22, 2222];
            let change = SshChange {
                settings: ssh.clone(),
                open: vec![2222],
                close: vec![],
            };
            if page == ManageSecurityVerifying {
                let mut fw = model.firewall_state().unwrap();
                fw.pending = Some(PendingChange {
                    id: "preview".into(),
                    seconds: 52,
                    change: GuardedChange::Ssh { change },
                });
                model.sample_firewall(fw)
            } else if page == ManageSecurityReverted {
                model.sample_ssh(SshOutcome::Reverted { other_changes: false }, change)
            } else {
                model.sample_ssh(
                    SshOutcome::Applied {
                        old_port: 22,
                        new_port: Some(2222),
                    },
                    change,
                );
                state.ssh.as_mut().unwrap().effective = ssh;
                if page == ManageSecurityClose {
                    link.port = 2222;
                    sheet = Some(SecuritySheet::ClosePort)
                }
            }
        }
        ManageSecurityOverride => {
            sheet = Some(SecuritySheet::Diagnostic {
                title: t("manage-override-password"),
                detail: "/etc/ssh/sshd_config.d/00-hardening.conf:3  PasswordAuthentication yes".into(),
                overridden: true,
            })
        }
        ManageSecurityLogins | ManageSecurityTruncated | ManageSecurityLoading | ManageSecurityEmpty => sheet = Some(SecuritySheet::Logins),
        _ => {}
    }
    model.sample_security(Some(state), Some(link), bans);
    if page != ManageSecurityReverted {
        model.set_security_sheet(sheet);
    }
    match page {
        ManageSecurityInstalling => {
            model.sample_install(InstallChunk::Started {
                package: Package::Fail2ban { epel: false },
                installer: Installer::Apt,
                action: PackageAction::Install,
            });
            model.sample_install(InstallChunk::Output {
                text: "Setting up fail2ban (1.0.2-3ubuntu0.1) …\nCreated symlink /etc/systemd/system/multi-user.target.wants/fail2ban.service".into(),
            })
        }
        ManageSecurityAdded => model.sample_added_self(address.into()),
        ManageSecurityRemove => {
            model.remove_allow(address.into());
        }
        _ => {}
    }
    m.sync(model.state(), cx);
    m.security.rebuild(now);
    if matches!(page, ManageSecurityLogins | ManageSecurityTruncated | ManageSecurityEmpty) {
        let mut log = Logins {
            days: vec![],
            attackers: vec![],
            recent: vec![],
            scanned: 200000,
            truncated: page == ManageSecurityTruncated,
        };
        if page != ManageSecurityEmpty {
            log.days = [3, 2, 5, 4, 2, 6, 3]
                .into_iter()
                .enumerate()
                .map(|(i, ok)| DayCount {
                    day: format!("11-{}", 23 + i),
                    ok,
                    failed: [410, 380, 1220, 960, 530, 1480, 640][i],
                })
                .collect();
            log.attackers = [1204, 866, 412, 97]
                .into_iter()
                .enumerate()
                .map(|(i, failed)| Attacker {
                    address: addresses[i].into(),
                    failed,
                    last: now - 240 - i as u64 * 1600,
                    banned: i != 2,
                })
                .collect();
            log.recent = [(60, "deploy", address), (72000, "root", "10.0.3.8")]
                .map(|(age, user, a)| Login {
                    at: now - age,
                    user: user.into(),
                    address: a.into(),
                    method: LoginMethod::Publickey,
                })
                .into()
        }
        m.security.logins = Some(security_sheets::LoginRows::new(log, vec![addresses[2].into()]));
        cx.notify()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, lock_hidden},
        manage::tests::Scene,
        shell::tests::{click, shutdown},
    };
    use ShotPage::*;
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
    fn ready(cx: &mut TestAppContext) -> (Scene, &mut VisualTestContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Security);
        s.wait(cx, |m| m.security.pane.state.is_some() && m.firewall.view.is_some() && m.model.settled());
        draw(cx);
        (s, cx)
    }
    fn sample(s: &Scene, cx: &mut VisualTestContext, page: ShotPage) {
        s.store.update(cx, |m, cx| {
            security_sample(page, m, cx);
        });
        draw(cx)
    }
    #[gpui_kit::test]
    fn security_states_render(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx);
        crate::shot::finish_frames(cx);
        let bar = cx.debug_bounds("manage-toolbar").unwrap();
        assert_eq!(cx.debug_bounds("manage-inspector-header").unwrap().bottom(), bar.bottom());
        cx.update(|w, _| {
            for id in ["sec-logins", "sec-edit"] {
                assert!(w.find(id).bounds().top() > bar.bottom());
            }
        });
        for (page, selector) in [
            (ManageSecurityMissing, "ui-sec-install-note"),
            (ManageSecurityEpel, "ui-sec-epel-note"),
            (ManageSecurityRhel, "ui-sec-rhel"),
            (ManageSecurityOld, "ui-sec-old-version"),
            (ManageSecurityStopped, "ui-sec-not-running"),
            (ManageSecurity, "ui-sec-bans"),
        ] {
            sample(&s, cx, page);
            assert!(cx.debug_bounds(selector).is_some(), "{page:?}");
        }
        sample(&s, cx, ManageSecurityInstalling);
        s.store
            .read_with(cx, |m, _| assert!(m.refused(ManageAction::Security) && !m.refused(ManageAction::Firewall)));
        cx.update(|w, _| {
            assert_ne!(w.find("sec-logins").disabled(), Some(true));
            assert_eq!(w.find("sec-edit").disabled(), Some(true));
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn ban_dialog_and_added_address_undo(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx);
        sample(&s, cx, ManageSecurityRefused);
        cx.update(|w, _| assert_eq!(w.find("sec-submit").disabled(), Some(true)));
        click(cx, "sec-cancel");
        sample(&s, cx, ManageSecurityBan);
        click(cx, "sec-submit");
        s.wait(cx, |m| {
            m.model.settled()
                && m.security
                    .pane
                    .bans
                    .as_ref()
                    .is_some_and(|b| b.bans.iter().any(|v| v.address == "203.0.113.0/24"))
        });
        s.store.update(cx, |m, cx| m.started(m.model.add_allow("198.51.100.23".into()), cx));
        s.wait(cx, |m| m.model.settled());
        sample(&s, cx, ManageSecurityAdded);
        for section in [ManageSection::Sites, ManageSection::Security] {
            s.store.update(cx, |m, cx| m.set_section(section, cx));
            s.wait(cx, |m| m.model.settled());
            draw(cx);
            cx.update(|w, _| assert!(w.try_find("sec-undo").is_some(), "{section:?}"));
        }
        s.core.mock_hold("manage".into());
        s.store.update(cx, |m, cx| m.started(m.model.unban_address("203.0.113.0/24".into()), cx));
        for busy in [true, false] {
            draw(cx);
            cx.update(|w, _| assert_eq!(w.find("sec-undo").disabled() == Some(true), busy));
            s.core.mock_release("manage".into());
            s.wait(cx, |m| m.model.settled());
        }
        click(cx, "sec-undo");
        s.store
            .read_with(cx, |m, _| assert!(matches!(m.firewall.guard.sheet, Some(SecuritySheet::Remove { .. }))));
        click(cx, "dialog-confirm");
        s.wait(cx, |m| {
            m.model.settled() && m.firewall.guard.added_self.is_none() && !m.security.pane.allow.iter().any(|a| a == "198.51.100.23")
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn ssh_editor_prevents_lockout_and_closes_old_port(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx);
        s.store.update(cx, |m, cx| {
            let mut settings = m.security.pane.state.as_ref().unwrap().ssh.as_ref().unwrap().effective.clone();
            settings.ports = vec![22, 2222];
            let work = m.model.apply_ssh(SshChange {
                settings,
                open: vec![2222],
                close: vec![],
            });
            m.started(work, cx)
        });
        s.wait(cx, |m| m.model.settled());
        for page in [ManageSecurityPassword, ManageSecurityKey, ManageSecurityRoot] {
            sample(&s, cx, page);
            cx.update(|w, _| assert_eq!(w.find("sec-submit").disabled(), Some(true)));
            click(cx, "sec-cancel")
        }
        sample(&s, cx, ManageSecuritySwitch);
        s.store.read_with(cx, |m, _| assert!(m.model.close_old(true).is_none()));
        sample(&s, cx, ManageSecurityClose);
        click(cx, "sec-submit");
        s.wait(cx, |m| {
            m.model.settled() && m.security.pane.state.as_ref().unwrap().ssh.as_ref().unwrap().effective.ports == [2222]
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn logins_dropped_when_sheet_closes(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx);
        for key in ["sec-close", "escape"] {
            click(cx, "sec-logins");
            s.wait(cx, |m| m.security.logins.is_some());
            ui::assert_exit_plays(
                cx,
                |cx| s.shell.read_with(cx, |sh, _| sh.sheet.is_some()),
                |cx| {
                    cx.update(|w, cx| if key == "escape" { w.press(key, cx) } else { w.click(key, cx) });
                },
            );
            s.store
                .read_with(cx, |m, _| assert!(m.security.logins.is_none() && m.model.current_logins().is_none()));
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn login_dialog_expands_for_results(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx);
        let [loading, empty, full] = [ManageSecurityLoading, ManageSecurityEmpty, ManageSecurityLogins].map(|page| {
            sample(&s, cx, page);
            cx.debug_bounds("form-dialog").unwrap().size
        });
        assert_eq!(full.width, px(ui::FORM_SMALL));
        assert_eq!(loading.width, empty.width);
        assert!(full.height > empty.height);
        click(cx, ("ban-attacker", 2usize));
        s.store.read_with(cx, |m, _| {
            assert!(m.security.logins.is_none() && matches!(&m.firewall.guard.sheet,Some(SecuritySheet::Ban{address}) if address=="192.0.2.14"))
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn login_limit_warning(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx);
        for (page, warn) in [(ManageSecurityLogins, false), (ManageSecurityTruncated, true)] {
            sample(&s, cx, page);
            let warning = cx.debug_bounds("login-warning");
            assert_eq!(warning.is_some(), warn);
            let viewport = cx.debug_bounds("sec-results").unwrap();
            let second = cx.debug_bounds("login-recent-1").unwrap();
            let wrapped = warning.map_or(px(0.), |b| b.size.height - px(32.));
            assert!(second.center().y - wrapped <= viewport.bottom());
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn firewall_and_security_sheets_close_on_lock(cx: &mut TestAppContext) {
        for (section, id) in [(ManageSection::Firewall, "fw-add"), (ManageSection::Security, "sec-edit")] {
            let (s, cx) = Scene::ready(cx, 0, section);
            futures::executor::block_on(s.core.set_password(None, "temporary-password".into())).unwrap();
            s.wait(cx, |m| m.firewall.view.is_some() && m.model.settled());
            click(cx, id);
            assert!(s.shell.read_with(cx, |s, _| s.sheet.is_some()));
            lock_hidden(&s.root, cx);
            s.store.read_with(cx, |m, _| {
                assert!(m.firewall.editor.is_none() && m.firewall.guard.sheet.is_none() && m.timers.is_empty())
            });
            assert!(s.shell.read_with(cx, |s, _| s.sheet.is_none()));
            shutdown(&s.root, cx)
        }
    }
    crate::shot::shot_tests!(protection_shots:
        ManageFirewall,
        ManageFirewallAdd,
        ManageFirewallEdit,
        ManageFirewallReverted,
        ManageFirewallAbsent,
        ManageFirewalld,
        ManageSecurityRules,
        ManageSecurityPolicy,
        ManageSecurityOutbound,
        ManageSecurityPing,
        ManageSecurity,
        ManageSecurityMissing,
        ManageSecurityInstalling,
        ManageSecurityEpel,
        ManageSecurityConfirmEpel,
        ManageSecurityOld,
        ManageSecurityStopped,
        ManageSecurityAdded,
        ManageSecurityBan,
        ManageSecurityRefused,
        ManageSecurityJail,
        ManageSecuritySsh,
        ManageSecurityVerifying,
        ManageSecurityClose,
        ManageSecurityReverted,
        ManageSecurityLogins,
        ManageSecurityRhel,
        ManageSecurityRemove,
        ManageSecuritySocket,
        ManageSecurityPassword,
        ManageSecurityKey,
        ManageSecurityRoot,
        ManageSecuritySwitch,
        ManageSecurityOverride,
        ManageSecurityTruncated,
        ManageSecurityLoading,
        ManageSecurityEmpty,
        ManageSecurityZone,
        ManageSecurityOldFirewall,
    );
    fn protection_shots(cx: &mut TestAppContext, page: ShotPage) {
        let (s, cx) = Scene::open(cx, rokan_app::backend::mock::MockScenario::Management);
        cx.update(|w, cx| crate::shot::prepare(page, s.shell.clone(), w, cx));
        crate::shot::wait_ready(cx);
        let dialog = matches!(
            page,
            ManageFirewallAdd
                | ManageFirewallEdit
                | ManageSecurityPolicy
                | ManageSecurityZone
                | ManageSecurityOutbound
                | ManageSecurityOldFirewall
                | ManageSecurityPing
                | ManageSecurityConfirmEpel
                | ManageSecurityRemove
                | ManageSecurityBan
                | ManageSecurityRefused
                | ManageSecurityJail
                | ManageSecuritySsh
                | ManageSecurityPassword
                | ManageSecurityKey
                | ManageSecurityRoot
                | ManageSecurityClose
                | ManageSecurityOverride
                | ManageSecurityReverted
                | ManageSecurityLogins
                | ManageSecurityTruncated
                | ManageSecurityLoading
                | ManageSecurityEmpty
        );
        assert_eq!(s.shell.read_with(cx, |s, _| s.sheet.is_some()), dialog, "{page:?}");
        s.store.read_with(cx, |m, _| {
            assert!(m.firewall.view.is_some(), "{page:?}");
            if page == ManageFirewallAbsent {
                assert_eq!(m.firewall.view.as_ref().unwrap().install_package, Some(Package::Ufw))
            }
            if page == ManageSecurityReverted {
                assert!(matches!(m.firewall.guard.sheet, Some(SecuritySheet::Report { .. })))
            }
            if page == ManageSecurityInstalling {
                assert!(m.refused(ManageAction::Security) && !m.packages.output.bytes.is_empty())
            }
            if page == ManageSecurityVerifying {
                assert_eq!(firewall::remaining(m, m.now() as u64), 52);
            }
        });
        shutdown(&s.root, cx)
    }
}
