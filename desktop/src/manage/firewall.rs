//! Mirrors Firewall.swift, ManageStore.swift and ProbeShots.swift. Guard deadlines
//! are integral Unix seconds, so subtracting floor(now) rounds the interval up.
//! The 15 px absent-state description needs 360 px for three lines on Windows.
//! The mock clock is fixed for shots, while the core samples a real deadline.
use super::*;
use crate::overview::arg;
pub(super) use firewall_sheets::{build, wanted};
use gpui_kit::SharedString;
use rokan_app::tunnels::{HostForwardDetail, HostForwardKey, HostForwardsView};
use ui::{ButtonKind, ControlSize};

#[derive(Default)]
pub struct State {
    pub(super) view: Option<FirewallView>,
    pub(super) guard: GuardState,
    pub(super) editor: Option<RuleDraft>,
    rows: Vec<Row>,
    pub(super) busy: bool,
    pub(super) forwards: HostForwardsView,
    left: Option<HostForwardDetail>,
    pub(super) scroll: gpui_kit::ScrollHandle,
    revealed: Option<HostForwardKey>,
    can_ping: bool,
    counts: [SharedString; 2],
}
#[derive(Default)]
struct Row {
    action: SharedString,
    ports: SharedString,
    listener: SharedString,
    current: bool,
    direction: SharedString,
    protocol: SharedString,
    source: SharedString,
    comment: SharedString,
}
fn protocol(p: RuleProtocol) -> &'static str {
    match p {
        RuleProtocol::Tcp => "TCP",
        RuleProtocol::Udp => "UDP",
    }
}
impl Row {
    fn new(e: &FirewallEntry) -> Self {
        match e {
            FirewallEntry::Raw { text } => Self {
                action: t("ui-fw-raw").into(),
                ports: text.clone().into(),
                ..Default::default()
            },
            FirewallEntry::Rule {
                rule: r, listener, current, ..
            } => {
                let ports = if r.ports.is_empty() { t("ui-manage-all") } else { rule_ports(r) };
                Self {
                    action: rule_action_title(r.action).into(),
                    ports: match &r.label {
                        Some(label) => format!("{label} ({ports})"),
                        None => ports,
                    }
                    .into(),
                    listener: if r.direction == Direction::Out {
                        "—"
                    } else {
                        listener.as_deref().unwrap_or("—")
                    }
                    .to_owned()
                    .into(),
                    current: *current,
                    direction: t(if r.direction == Direction::Out { "ui-sec-out" } else { "ui-sec-in" }).into(),
                    protocol: r.protocol.map_or_else(|| t("ui-manage-all"), |p| protocol(p).into()).into(),
                    source: r.source.clone().unwrap_or_else(|| t("ui-fw-any")).into(),
                    comment: r.comment.clone().unwrap_or_default().into(),
                }
            }
        }
    }
}
impl State {
    pub(super) fn clear(&mut self) {
        *self = Self::default()
    }
    pub(super) fn sync(&mut self, model: &ManageModel, old: &ManageSnapshot, n: &ManageSnapshot, _: &mut Context<ManageStore>) -> bool {
        let reset = old.section != n.section || old.connection_version != n.connection_version || old.status != n.status || old.connection != n.connection;
        if reset || old.guard_version != n.guard_version {
            self.guard = model.guard_state()
        }
        if reset || old.firewall_version != n.firewall_version {
            self.view = model.firewall_state();
            if let Some(fw) = &self.view {
                self.can_ping = fw.ping_blocked.is_some() && !fw.notes.contains(&FirewallNote::IcmpBlockInversion);
                self.counts[0] = fw.entries.len().to_string().into();
            }
            self.rows = self.view.iter().flat_map(|v| &v.entries).map(Row::new).collect();
        }
        true
    }
    pub(super) fn detail(&self) -> Option<&HostForwardDetail> {
        self.forwards.detail.as_ref().or(self.left.as_ref())
    }
    pub(super) fn list(&mut self, view: HostForwardsView) -> bool {
        let row = view.rows.iter().position(|row| row.selected);
        let key = row.map(|row| view.rows[row].key.clone());
        if self.view.is_some() && self.revealed != key {
            if let Some(row) = row {
                self.scroll.scroll_to_item(1 + row)
            }
            self.revealed = key
        }
        if self.forwards == view {
            return false;
        }
        self.counts[1] = view.count.to_string().into();
        self.forwards = view;
        crate::dock::keep(&mut self.left, self.forwards.detail.as_ref());
        true
    }
}
pub(super) fn timers(m: &mut ManageStore, cx: &mut Context<ManageStore>) {
    let g = &m.firewall.guard;
    let clock = g.verifying.is_some();
    if m.sample_time.is_none() && g.retry_id.is_none() && m.firewall.view.as_ref().is_some_and(|f| f.pending.is_some()) {
        m.every("guard", Duration::from_secs(2), |m, cx| m.refresh(true, cx), cx)
    } else {
        m.cancel("guard")
    }
    if clock && m.sample_time.is_none() {
        m.every("guard-clock", Duration::from_secs(1), |_, cx| cx.notify(), cx)
    } else {
        m.cancel("guard-clock")
    }
}
pub(super) fn remaining(m: &ManageStore, now: u64) -> u64 {
    if m.sample_time.is_some()
        && let Some(pending) = m.firewall.view.as_ref().and_then(|fw| fw.pending.as_ref())
    {
        return u64::from(pending.seconds);
    }
    m.firewall.guard.verify_until.saturating_sub(now)
}
pub(super) fn feedback(store: &Entity<ManageStore>, detail: Option<&str>, theme: &Theme, cx: &App) -> Div {
    let s = store.read(cx);
    let g = &s.firewall.guard;
    let owner = store.clone();
    let mut body = div().flex_none().flex().flex_col();
    if let Some(summary) = &g.verifying {
        let time = arg("ui-sec-time", "n", remaining(s, s.now() as u64).to_string());
        return body.child(
            ui::panel_banner(format!("{} {time}", t("ui-fw-verifying")), theme)
                .detail(detail.map_or_else(|| arg("ui-fw-verifying-detail", "change", summary.clone()), str::to_owned))
                .progress()
                .into_element()
                .id("guard-feedback")
                .when_some(detail, |e, text| e.role(gpui_kit::Role::Status).aria_description(text.to_owned())),
        );
    }
    if g.retry_id.is_some()
        && let Some(LastOutcome {
            kind: LastKind::RevertFailed { message },
            change,
            ..
        }) = s.firewall.view.as_ref().and_then(|f| f.last.as_ref())
    {
        let ssh = matches!(change, GuardedChange::Ssh { .. });
        let mut b = ui::panel_banner(
            t(if ssh {
                "manage-ssh-restore"
            } else if message.is_empty() {
                "ui-fw-unrestored"
            } else {
                "manage-firewall-revert-failed"
            }),
            theme,
        )
        .alert();
        if !ssh {
            b = b.detail(t("ui-fw-failed-detail"))
        }
        let retry = ui::button(t("manage-firewall-retry"), ButtonKind::Secondary, ControlSize::Compact)
            .id("fw-retry")
            .disabled(s.refused(ManageAction::Revert))
            .on_click(move |_, _, cx| owner.update(cx, |s, cx| s.started(s.model.retry_revert(), cx)));
        return body.child(b.action(retry)).child(ui::diagnostic("fw-restore", message.clone(), theme));
    }
    if let Some(notice) = &g.notice {
        let b = match notice {
            FirewallNotice::Failed { issue } => ui::panel_banner(issue.message.clone(), theme).alert(),
            FirewallNotice::Reverted { change, others } => ui::panel_banner(
                t(if *others {
                    "manage-firewall-reverted-others"
                } else {
                    "manage-firewall-reverted"
                }),
                theme,
            )
            .alert()
            .detail(arg("ui-fw-reverted", "change", describe_change(change.clone()))),
            FirewallNotice::Automatic { last, others } => {
                let mut title = t(if matches!(last.kind, LastKind::Unconfirmed { .. }) {
                    "ui-fw-unconfirmed"
                } else {
                    "ui-fw-auto"
                });
                if *others {
                    title.push(' ');
                    title.push_str(&t("ui-fw-others"))
                }
                ui::panel_banner(title, theme).detail(format!("{} · {}", revert_time(last.at, s.now()), describe_change(last.change.clone())))
            }
        };
        body = body.child(b.dismiss("fw-dismiss", move |_, _, cx| owner.read(cx).model.dismiss_firewall_notice()));
        if let FirewallNotice::Failed { issue } = notice
            && let Some(detail) = &issue.detail
        {
            body = body.child(ui::diagnostic("fw-failure", detail.clone(), theme))
        }
    }
    body
}
fn edit(store: &Entity<ManageStore>, old: Option<Rule>, cx: &mut App) {
    store.update(cx, |s, cx| {
        if let Some(kind) = s.firewall.view.as_ref().and_then(|v| v.kind) {
            s.firewall.editor = Some(rule_draft(kind, old));
            cx.notify()
        }
    })
}
impl State {
    pub(super) fn toolbar(root: &Entity<Store>, _: &mut Window, cx: &mut App) -> common::ManageToolbar {
        let root = root.read(cx);
        let theme = root.theme();
        let store = &root.features.manage;
        let s = store.read(cx);
        let mut bar = common::ManageToolbar::default();
        let Some(fw) = &s.firewall.view else { return bar };
        let forwarding = s.firewall.forwards.shown;
        let mut tabs = base::Tabs::new("fw-tabs").flex().flex_none().gap(px(theme.metrics.spacing[3]));
        for (forward, id, key) in [(false, "fw-rules", "ui-sec-rules"), (true, "fw-forwards", "ui-sec-forward")] {
            let owner = store.clone();
            let mut choice = ui::Choice::new(t(key)).detail(s.firewall.counts[usize::from(forward)].clone());
            if forward {
                choice.help = Some(t("ui-tip-fw-nat"));
            }
            tabs = tabs.child(ui::panel_tab(id, choice, forwarding == forward, theme).on_click(move |_, _, cx| {
                owner.update(cx, |s, cx| {
                    s.model.show_forwards(forward);
                    s.update(cx)
                })
            }));
        }
        bar.filters = Some(tabs.into_any_element());
        let owner = store.clone();
        let disabled = s.firewall.busy;
        let mut actions = div().flex().items_center().gap(px(theme.metrics.spacing[1]));
        if forwarding {
            let connection = s.snapshot.connection.clone();
            actions = actions.child(
                ui::button(t("ui-sec-add-forward"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("fw-add")
                    .icon(Glyph::Plus)
                    .disabled(disabled)
                    .on_click(move |_, w, cx| {
                        let Some(shell) = sheet::root(w, cx) else { return };
                        let root = shell.read(cx).store.clone();
                        crate::tunnels::open(&root, connection.clone(), w, cx)
                    })
                    .build(theme),
            )
        } else if fw.kind.is_some() {
            actions = actions.child(
                ui::button(t("manage-firewall-add"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("fw-add")
                    .icon(Glyph::Plus)
                    .disabled(!fw.can_edit_rules || disabled)
                    .on_click(move |_, _, cx| edit(&owner, None, cx))
                    .build(theme),
            )
        }
        let Some(kind) = fw.kind else {
            bar.actions = Some(actions.into_any_element());
            return bar;
        };
        if !forwarding || !fw.enabled {
            let model = s.model.clone();
            actions = actions.child(
                ui::button(
                    t(if fw.enabled { "ui-fw-disable" } else { "ui-fw-enable" }),
                    ButtonKind::Secondary,
                    ControlSize::Regular,
                )
                .id("fw-toggle")
                .disabled(!fw.can_switch || disabled)
                .on_click(move |_, _, _| model.toggle_firewall())
                .build(theme),
            )
        }
        let model = s.model.clone();
        let ping = fw.ping_blocked == Some(true);
        let item = ui::MenuItem::choice(t("ui-sec-ping"), ping, move |_, _| {
            model.request_firewall(FirewallChange::Ping { block: !ping })
        })
        .disabled(disabled || !fw.can_edit_rules || !s.firewall.can_ping);
        let name = service(kind);
        let model = s.model.clone();
        let menu = ui::menu(vec![
            item,
            ui::MenuItem::new(arg("ui-sec-service", "name", name.into()), Glyph::Power, move |_, _| {
                model.show_firewall_service(name.into())
            }),
        ]);
        bar.actions = Some(
            actions
                .child(
                    menu.build(
                        "fw-more-menu",
                        ui::icon_button(t("ui-more"), Glyph::DotsThree, ui::IconButtonSize::Toolbar)
                            .id("fw-more")
                            .look(ui::IconLook::Bare)
                            .boxed(false)
                            .trigger(theme),
                        theme,
                    ),
                )
                .into_any_element(),
        );
        bar
    }
    pub(super) fn inspector_header(root: &Entity<Store>, _: &mut Window, cx: &mut App) -> Option<common::InspectorHeader> {
        let root = root.read(cx);
        forwards::inspector_header(&root.features.manage, root.theme(), cx)
    }
}
fn service(kind: FirewallKind) -> &'static str {
    if kind == FirewallKind::Ufw { "ufw" } else { "firewalld" }
}
fn metadata(store: &Entity<ManageStore>, fw: &FirewallView, kind: FirewallKind, theme: &Theme, cx: &App) -> Div {
    let s = store.read(cx);
    let ufw = kind == FirewallKind::Ufw;
    let mut text = format!("{} · {}", s.snapshot.name, service(kind));
    for (sep, value) in [(" ", fw.version.as_str()), (" · ", &t("ui-package-source-system"))] {
        if !value.is_empty() {
            text.push_str(sep);
            text.push_str(value)
        }
    }
    if let Some(zone) = &fw.zone {
        text.push_str(" · ");
        text.push_str(&arg("ui-fw-zone", "zone", zone.clone()))
    }
    let mut header = common::info_header(theme)
        .child(ui::status_dot(
            "fw-status",
            if fw.enabled { ui::Status::Ok } else { ui::Status::Offline },
            theme,
        ))
        .map(|h| {
            let label = div().truncate().child(text);
            if fw.zone.is_some() {
                h.child(ui::tooltip("fw-zone", t("ui-tip-fw-zone"), label, theme))
            } else {
                h.child(label)
            }
        });
    if !s.firewall.forwards.shown {
        let action = |r: Option<RuleAction>| r.map(rule_action_title).unwrap_or_else(|| "—".into());
        let label = if ufw {
            tf(
                "ui-fw-policy",
                &[("incoming", Arg::Str(action(fw.incoming))), ("outgoing", Arg::Str(action(fw.outgoing)))],
            )
        } else {
            format!(
                "{} · {}",
                t("ui-sec-policy"),
                fw.incoming.map(rule_action_title).unwrap_or_else(|| t("manage-firewall-default"))
            )
        };
        let model = s.model.clone();
        header = header.child(
            ui::button(label, ButtonKind::Text, ControlSize::Compact)
                .id("fw-policy")
                .help(t("ui-tip-fw-policy"))
                .disabled(!fw.can_edit_rules || s.firewall.busy)
                .on_click(move |_, _, _| model.set_security_sheet(Some(SecuritySheet::Policy)))
                .build(theme),
        )
    }
    header.child(div().flex_1()).when_some(fw.installer, |h, installer| {
        h.child(
            install::PackageControls {
                package: if ufw { Package::Ufw } else { Package::Firewalld },
                installer,
            }
            .view(store, theme, cx),
        )
    })
}
fn notes(fw: &FirewallView, installed: bool, theme: &Theme) -> Div {
    let mut out = div().flex().flex_col();
    if !fw.enabled {
        if fw.kind == Some(FirewallKind::Firewalld) {
            out = out.child(
                ui::panel_banner(t("ui-fw-stopped"), theme)
                    .detail(t("ui-fw-stopped-detail"))
                    .symbol(Glyph::Warning),
            )
        } else if !installed {
            out = out.child(ui::panel_banner(t("ui-fw-off"), theme).into_element().debug_selector(|| "fw-off".into()))
        }
    }
    if !fw.other_zones.is_empty() {
        out = out.child(
            ui::panel_banner(
                tf(
                    "ui-fw-zones",
                    &[
                        ("count", Arg::Str(fw.other_zones.len().to_string())),
                        ("zones", Arg::Str(fw.other_zones.join(&t("list-separator")))),
                    ],
                ),
                theme,
            )
            .symbol(Glyph::Warning),
        )
    }
    for note in &fw.notes {
        let (key, detail) = match note {
            FirewallNote::IcmpBlockInversion => ("ui-sec-inversion", None),
            FirewallNote::Masquerade => ("ui-fw-masquerade", None),
            FirewallNote::Sources => ("ui-fw-sources", None),
            FirewallNote::Interfaces => ("ui-fw-interfaces", None),
            FirewallNote::RuntimeDiffers => ("ui-fw-differs", Some("ui-fw-differs-detail")),
            FirewallNote::ManageBuiltins => ("ui-fw-builtins", Some("ui-fw-builtins-detail")),
        };
        let mut b = ui::panel_banner(t(key), theme);
        if let Some(key) = detail {
            b = b.detail(t(key))
        }
        out = out.child(b)
    }
    out
}
fn rules(store: &Entity<ManageStore>, s: &ManageStore, fw: &FirewallView, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let ufw = fw.kind == Some(FirewallKind::Ufw);
    let disabled = s.firewall.busy || !fw.can_edit_rules;
    let widths = [
        m.h32 * 3.,
        m.h28 * 2.,
        if ufw { m.h32 * 4. + m.spacing[1] } else { m.h40 * 5. },
        m.h32 * 2.,
        m.h56 * 3.,
        m.h32 * 4.,
    ];
    let cell = |col: usize, text: SharedString| div().min_w_0().w(px(widths[col])).truncate().child(text);
    let mut head = ui::panel_table_row(true, false, theme);
    for (i, key) in [
        "ui-fw-action",
        "ui-sec-direction",
        "ui-editor-port",
        "ui-transfers-protocol",
        "ui-sec-firewall-target",
        "ui-fw-listener",
    ]
    .iter()
    .enumerate()
    {
        let label = cell(i, t(key).into());
        head = if *key == "ui-fw-listener" {
            head.child(ui::tooltip("fw-listener-tip", t("ui-tip-fw-listener"), label, theme))
        } else {
            head.child(label)
        }
    }
    head = head
        .child(div().flex_1().when(ufw, |d| d.child(t("ui-editor-notes"))))
        .child(div().w(px(m.h24 * 2. + m.spacing[0])));
    let mut table = div().flex().flex_col().child(head);
    for (i, r) in s.firewall.rows.iter().enumerate() {
        let row = ui::panel_table_row(false, false, theme).id(("fw-rule", i)).child(ui::RowHover);
        let item = match &fw.entries[i] {
            FirewallEntry::Raw { .. } => row
                .text_color(theme.color(TextTertiary))
                .child(ui::tooltip(("fw-raw-tip", i), t("ui-tip-fw-raw"), cell(0, r.action.clone()), theme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(theme.terminal_family.clone())
                        .text_size(px(m.caption))
                        .text_color(theme.color(Text))
                        .child(r.ports.clone()),
                )
                .child(t("ui-container-readonly")),
            FirewallEntry::Rule { rule, .. } => {
                let color = if !fw.enabled {
                    TextTertiary
                } else {
                    match rule.action {
                        RuleAction::Allow => Text,
                        RuleAction::Limit => StatusWarn,
                        _ => TextAlert,
                    }
                };
                let owner = store.clone();
                let delete = store.clone();
                let version = s.snapshot.firewall_version;
                let mut line = row.child(cell(0, r.action.clone()).text_color(theme.color(color)));
                for (j, (v, mono, muted)) in [
                    (&r.direction, false, false),
                    (&r.ports, !rule.ports.is_empty(), rule.ports.is_empty()),
                    (&r.protocol, false, rule.protocol.is_none()),
                    (&r.source, rule.source.is_some(), rule.source.is_none()),
                    (&r.listener, true, r.listener == "—"),
                ]
                .into_iter()
                .enumerate()
                {
                    line = line.child(
                        cell(j + 1, v.clone())
                            .when(mono, |d| d.font_family(theme.terminal_family.clone()))
                            .when(muted || !fw.enabled, |d| d.text_color(theme.color(TextTertiary))),
                    )
                }
                line.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(m.spacing[1]))
                        .flex_1()
                        .min_w_0()
                        .when(r.current, |d| {
                            d.child(ui::tooltip(
                                ("fw-current", i),
                                t("ui-tip-fw-current"),
                                ui::mark(t("ui-fw-current"), theme).debug_selector(|| "fw-current".into()),
                                theme,
                            ))
                        })
                        .when(ufw, |d| {
                            d.child(div().min_w_0().truncate().text_color(theme.color(TextTertiary)).child(r.comment.clone()))
                        }),
                )
                .child(ui::row_actions(
                    div()
                        .flex()
                        .gap(px(m.spacing[0]))
                        .child(
                            ui::icon_button(t("ui-fw-edit"), Glyph::PencilSimple, ui::IconButtonSize::Inline)
                                .id(("fw-edit", i))
                                .look(ui::IconLook::Bare)
                                .disabled(disabled)
                                .on_click(move |_, _, cx| {
                                    let m = owner.read(cx);
                                    if m.snapshot.firewall_version != version {
                                        return;
                                    }
                                    let Some(FirewallEntry::Rule { rule, .. }) = m.firewall.view.as_ref().and_then(|f| f.entries.get(i)) else {
                                        return;
                                    };
                                    edit(&owner, Some(rule.clone()), cx)
                                })
                                .build(theme),
                        )
                        .child(
                            ui::icon_button(t("ui-fw-delete"), Glyph::Trash, ui::IconButtonSize::Inline)
                                .id(("fw-delete", i))
                                .look(ui::IconLook::Bare)
                                .disabled(disabled)
                                .on_click(move |_, _, cx| {
                                    let m = delete.read(cx);
                                    if m.snapshot.firewall_version == version
                                        && let Some(e) = m.firewall.view.as_ref().and_then(|f| f.entries.get(i))
                                    {
                                        m.model.request_rule_delete(e.clone())
                                    }
                                })
                                .build(theme),
                        ),
                    false,
                    theme,
                ))
            }
        };
        table = table.child(item)
    }
    table
}
pub(super) fn page(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> AnyElement {
    let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
    let theme = root.read(cx).theme();
    let m = &theme.metrics;
    let s = store.read(cx);
    let mut body = div().size_full().flex().flex_col().child(feedback(store, None, theme, cx));
    let Some(fw) = &s.firewall.view else { return body.into_any_element() };
    if let Some(kind) = fw.kind {
        body = body.child(metadata(store, fw, kind, theme, cx))
    }
    let job = s.packages.pane.job.as_ref();
    let installed = job.is_some_and(|j| j.installed_now);
    if !fw.enabled || !installed {
        body = body.child(install::view(store, theme, cx))
    }
    let forwarding = s.firewall.forwards.shown;
    if fw.kind.is_some() || forwarding {
        let area = ui::scroll(
            "fw-list",
            div().debug_selector(|| "fw-list".into()).flex_1().min_h_0(),
            ui::ScrollAxis::Vertical,
        )
        .text_size(px(m.caption))
        .text_color(theme.color(TextTertiary));
        let notes = fw.kind.is_some().then(|| notes(fw, installed, theme));
        let end = div()
            .p(px(m.spacing[3]))
            .flex()
            .flex_col()
            .gap(px(m.spacing[0]))
            .when(fw.docker, |d| d.child(t("ui-fw-docker")))
            .child(t("ui-fw-cloud"));
        let ufw = fw.kind == Some(FirewallKind::Ufw);
        body = if forwarding {
            body.child(forwards::list(area, notes, end, store, theme, cx))
        } else {
            let rules = (ufw || fw.enabled).then(|| rules(store, s, fw, theme));
            body.child(
                area.children(notes)
                    .when(ufw, |d| d.child(div().px(px(m.spacing[2])).child(t("ui-fw-order"))))
                    .children(rules)
                    .child(end),
            )
        }
    } else if fw.pending.is_none()
        && fw.last.is_none()
        && job.is_none()
        && let Some(title) = &fw.installation_text
    {
        let detail = t(if fw.installer.is_some() {
            "ui-fw-missing-detail"
        } else {
            "ui-site-no-package"
        });
        let detail = format!("{detail}\n{}", t("ui-fw-cloud-note"));
        let mut empty = ui::empty_state(Some(Glyph::Shield), title.clone(), Some((detail.into(), 360. * m.scale)), theme).pt(px(m.spacing[3]));
        if let (Some(package), Some(installer), Some(label)) = (fw.install_package, fw.installer, &fw.install_title) {
            empty = empty.child(install::PackageControls { package, installer }.install("fw-install", label.clone(), store, theme, cx))
        }
        body = body.child(empty)
    }
    body.into_any_element()
}
pub(super) fn inspector(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    forwards::inspector(store, &root, cx)
}

pub(super) fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App, sample: fn(ShotPage, &mut ManageStore, &mut Context<ManageStore>)) {
    shot::setup(page, &shell, w, cx);
    let root = shell.read(cx).store.read(cx);
    let motion = root.theme().motion;
    let store = root.features.manage.clone();
    w.spawn(cx, async move |cx| {
        let mut settled = 0;
        let mut prepared = false;
        for _ in 0..1200 {
            let Ok(done) = cx.update(|w, cx| {
                let m = store.read(cx);
                if prepared {
                    let sheet = m.firewall.editor.is_some() || m.firewall.guard.question.is_some() || m.firewall.guard.sheet.is_some();
                    if sheet && shell.read(cx).sheet.is_none() {
                        return false;
                    }
                    page.after_transition(motion, w);
                    return true;
                }
                if m.firewall.view.is_none()
                    || m.section() == ManageSection::Security && m.security.pane.state.is_none()
                    || page != ShotPage::ManageSecurityInstalling && !m.model.settled()
                {
                    settled = 0;
                    return false;
                }
                if page == ShotPage::ManageSecurityInstalling && settled < 30 {
                    settled += 1;
                    return false;
                }
                store.update(cx, |m, cx| {
                    sample(page, m, cx);
                    m.sync(m.model.state(), cx);
                    cx.notify()
                });
                prepared = true;
                false
            }) else {
                return;
            };
            if done {
                return;
            }
            cx.background_executor().timer(Duration::from_millis(10)).await
        }
    })
    .detach()
}
pub(super) fn shot(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    prepare(page, shell, w, cx, firewall_sample)
}
fn firewall_sample(page: ShotPage, m: &mut ManageStore, cx: &mut Context<ManageStore>) {
    use ShotPage::*;
    let mut fw = m.model.firewall_state().unwrap();
    let mut draft = rule_draft(fw.kind.unwrap_or(FirewallKind::Ufw), None);
    match page {
        ManageFirewall | ManageFirewalld | ManageFirewallAbsent => (),
        ManageFirewallAdd => {
            draft.action = RuleAction::Deny;
            draft = check_rule(draft, RuleAction::Allow).draft;
            draft.source = "203.0.113.0/24".into();
            m.firewall.editor = Some(draft)
        }
        ManageFirewallEdit => {
            let db = fw.entries.into_iter().find_map(|e| match e {
                FirewallEntry::Rule { rule, .. } if rule.ports.first().is_some_and(|p| p.from == 5432) => Some(rule),
                _ => None,
            });
            m.firewall.editor = Some(rule_draft(FirewallKind::Ufw, db))
        }
        ManageFirewallReverted => {
            draft.action = RuleAction::Deny;
            draft.source = "198.51.100.0/24".into();
            if let Some(change) = check_rule(draft, RuleAction::Allow).change {
                m.model.sample_notice(FirewallNotice::Reverted {
                    change: GuardedChange::Firewall { change },
                    others: false,
                })
            }
        }
        _ => {
            fw.forwards = [
                (RuleProtocol::Tcp, 8443, None, None, 443),
                (RuleProtocol::Tcp, 2201, Some("10.0.0.0/8"), Some("10.0.3.8"), 22),
                (RuleProtocol::Udp, 51820, None, Some("10.0.3.9"), 51820),
            ]
            .map(|(protocol, port, source, address, to_port)| Forward {
                protocol,
                port,
                source: source.map(String::from),
                to_address: address.map(String::from),
                to_port,
            })
            .into();
            if fw.kind == Some(FirewallKind::Firewalld) {
                fw.version = "0.8".into();
                fw.outbound = false;
                fw.incoming = None
            } else {
                draft.direction = Direction::Out;
                draft.action = RuleAction::Deny;
                draft = check_rule(draft, RuleAction::Allow).draft;
                draft.ports = "25".into();
                draft.comment = t("ui-sec-mail");
                draft.proto = Some(RuleProtocol::Tcp);
                if let Some(FirewallChange::Add { rule, .. }) = check_rule(draft.clone(), draft.action).change {
                    fw.entries.insert(
                        2,
                        FirewallEntry::Rule {
                            rule,
                            listener: None,
                            current: false,
                            sole: false,
                        },
                    )
                }
            }
            m.model.sample_firewall(fw);
            m.sync(m.model.state(), cx);
            match page {
                ManageSecurityPolicy | ManageSecurityZone => m.model.set_security_sheet(Some(SecuritySheet::Policy)),
                ManageSecurityOutbound | ManageSecurityOldFirewall => m.firewall.editor = Some(draft),
                ManageSecurityPing => m.model.request_firewall(FirewallChange::Ping { block: true }),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        manage::tests::Scene,
        shell::tests::{click, shutdown},
    };
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
    fn ready(cx: &mut TestAppContext, i: u32) -> (Scene, &mut VisualTestContext) {
        let (s, cx) = Scene::ready(cx, i, ManageSection::Firewall);
        s.wait(cx, |m| m.firewall.view.is_some() && m.model.settled());
        draw(cx);
        (s, cx)
    }
    #[gpui_kit::test]
    fn firewall_toolbar_follows_the_selected_tab(cx: &mut TestAppContext) {
        for host in [0, 4] {
            let (s, cx) = ready(cx, host);
            crate::shot::finish_frames(cx);
            let bar = cx.debug_bounds("manage-toolbar").unwrap();
            assert!(cx.debug_bounds("manage-inspector-header").is_none());
            cx.update(|w, _| {
                assert_eq!(w.find("fw-rules").bounds().size.height, px(32.));
                let refresh = w.find("manage-refresh").bounds();
                for id in ["fw-rules", "fw-forwards", "fw-add", "fw-toggle", "fw-more"] {
                    let bounds = w.find(id).bounds();
                    assert_eq!(bounds.center().y, refresh.center().y, "{id}");
                    assert!(bounds.right() < refresh.left(), "{id}");
                }
                assert!(w.find("fw-policy").bounds().center().y > bar.bottom());
            });
            click(cx, "fw-forwards");
            s.wait(cx, |m| m.firewall.forwards.shown);
            click(cx, "fw-add");
            assert!(s.core.tunnels().form().is_some());
            shutdown(&s.root, cx)
        }
    }
    #[gpui_kit::test]
    fn a_forward_to_another_address_opens_the_route_test(cx: &mut TestAppContext) {
        use rokan_app::route::RoutePlace;
        let (s, cx) = ready(cx, 0);
        cx.update(|w, _| w.activate_window());
        s.store.update(cx, |m, cx| {
            firewall_sample(ShotPage::ManageSecurityRules, m, cx);
            m.model.show_forwards(true);
            m.update(cx)
        });
        draw(cx);
        cx.update(|w, _| {
            let buttons = |id: &'static str| w.find_all(id).len();
            assert_eq!((buttons("fw-remove"), buttons("fw-route")), (3, 2), "the target of one is the server itself");
        });
        for (i, address, port, tcp) in [(0usize, "10.0.3.8", "22", true), (1, "10.0.3.9", "51820", false)] {
            let at = cx.update(|w, _| w.find_all("fw-route")[i].bounds().center());
            cx.simulate_mouse_move(at, None, Default::default());
            crate::shot::finish_frames(cx);
            cx.simulate_click(at, Default::default());
            crate::shot::finish_frames(cx);
            assert!(s.shell.read_with(cx, |s, _| s.sheet.is_some()));
            let shown = s.core.route().snapshot().unwrap();
            assert_eq!(
                shown.start,
                RoutePlace::Host {
                    connection: crate::bench::shot::HOST.into()
                }
            );
            assert_eq!(shown.end, RoutePlace::Address { text: address.into() });
            assert_eq!((shown.port.as_str(), shown.tcp), (port, tcp));
            cx.simulate_keystrokes("escape");
            crate::shot::finish_frames(cx);
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn the_forwards_show_what_their_view_says(cx: &mut TestAppContext) {
        use rokan_app::{latency::LatencyTone, tunnels::*};
        let (s, cx) = ready(cx, 0);
        cx.update(|w, _| w.activate_window());
        s.store.update(cx, |m, cx| {
            m.model.show_forwards(true);
            m.update(cx)
        });
        draw(cx);
        let shows_empty = |cx: &mut VisualTestContext| cx.debug_bounds("forwards-empty").is_some();
        assert!(shows_empty(cx) && cx.debug_bounds("forward-note").is_none());
        let show = |change: &dyn Fn(&mut HostForwardsView), cx: &mut VisualTestContext| {
            s.store.update(cx, |m, cx| {
                change(&mut m.firewall.forwards);
                cx.notify()
            });
            // `draw` would first take in a refresh, which puts the real view back.
            cx.update(|w, cx| w.draw(cx).clear(cx))
        };
        show(&|view| (view.error, view.note) = (Some("Unreadable".into()), Some("Translated".into())), cx);
        assert!(!shows_empty(cx) && cx.debug_bounds("forward-note").is_some());
        let banner = |title: &str| HostForwardBanner {
            title: title.into(),
            text: String::new(),
            tone: LatencyTone::Plain,
            button: Some(HostForwardButton {
                text: "Delete".into(),
                action: HostForwardAction::Delete {
                    key: HostForwardKey::Tunnel { peer: "db".into(), rule: None },
                },
            }),
        };
        let focused = |cx: &mut VisualTestContext| {
            let buttons = cx.update(|w, _| w.find_all("fw-banner-button"));
            buttons.iter().map(|button| button.focused() == Some(true)).collect::<Vec<_>>()
        };
        show(&|view| view.banners = vec![banner("Unused")], cx);
        for _ in 0..60 {
            if focused(cx) == [true] {
                break;
            }
            cx.update(|w, cx| w.press("tab", cx));
            show(&|_| (), cx)
        }
        assert_eq!(focused(cx), [true]);
        show(&|view| view.banners = vec![banner("Gone on the other server")], cx);
        assert_eq!(focused(cx), [true]);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn firewall_rules_and_banners(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, 0);
        s.store.read_with(cx, |m, _| {
            assert_eq!(m.firewall.view.as_ref().unwrap().kind, Some(FirewallKind::Ufw));
            let row = &m.firewall.rows[1];
            assert_eq!(row.action, rule_action_title(RuleAction::Allow));
            assert_eq!(row.listener, "sshd");
            assert!(row.current);
        });
        assert!(cx.debug_bounds("fw-current").is_some());
        click(cx, "fw-forwards");
        click(cx, "fw-rules");
        s.store.update(cx, |m, cx| {
            m.set_section(ManageSection::Security, cx);
            m.set_section(ManageSection::Firewall, cx)
        });
        s.wait(cx, |m| m.model.settled() && m.firewall.rows.len() == 8);
        click(cx, "fw-toggle");
        click(cx, "dialog-confirm");
        s.wait(cx, |m| m.model.settled() && !m.firewall.view.as_ref().unwrap().enabled);
        draw(cx);
        assert!(cx.debug_bounds("fw-off").is_some());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn rule_editor_checks_and_submits(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, 0);
        click(cx, "fw-add");
        let tip = cx.debug_bounds("fw-direction-group").unwrap();
        cx.update(|w, _| {
            let last = w.find(("fw-direction", 1usize)).bounds();
            assert!(tip.right() - last.right() <= px(4.), "{tip:?} {last:?}");
        });
        let (input, source) = s.shell.read_with(cx, |s, cx| {
            let editor = s.sheet.clone().unwrap().downcast::<firewall_sheets::Editor>().ok().unwrap();
            let editor = editor.read(cx);
            (editor.ports.clone(), editor.source.clone())
        });
        for (direction, key) in [(1usize, "ui-fw-any"), (0, "ui-fw-source-empty")] {
            click(cx, ("fw-direction", direction));
            source.read_with(cx, |i, _| assert_eq!(i.presentation().placeholder().as_ref(), t(key)));
        }
        for (value, bad) in [("65536", true), ("9999", false)] {
            cx.update(|w, cx| ui::fill_input(&input, value, w, cx));
            draw(cx);
            cx.update(|w, _| assert_eq!(w.find("fw-submit").disabled() == Some(true), bad));
        }
        click(cx, "fw-submit");
        s.wait(cx, |m| m.model.settled() && m.firewall.rows.iter().any(|r| r.ports == "9999"));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn firewall_confirmation_displays_the_ssh_warning(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, 0);
        s.store.update(cx, |m, cx| {
            m.model.request_rule_delete(m.firewall.view.as_ref().unwrap().entries[1].clone());
            m.sync(m.model.state(), cx)
        });
        draw(cx);
        assert!(cx.debug_bounds("fw-warning").is_some());
        s.store.read_with(cx, |m, _| {
            let q = m.firewall.guard.question.as_ref().unwrap();
            assert!(q.danger && q.warning.as_ref().unwrap().contains("22"));
            assert_eq!(q.text.action, t("ui-fw-force-delete"));
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn the_policy_tip_leaves_with_its_button_when_the_button_is_disabled(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, 0);
        cx.update(|w, _| w.activate_window());
        draw(cx);
        let tip = format!("tooltip: {}", t("ui-tip-fw-policy")).leak();
        let at = cx.update(|w, _| w.find("fw-policy").bounds().center());
        cx.simulate_mouse_move(at, None, Default::default());
        draw(cx);
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        draw(cx);
        assert!(cx.debug_bounds(tip).is_some());
        s.core.mock_hold("manage".into());
        s.store.update(cx, |m, cx| {
            let draft = RuleDraft {
                ports: "9999".into(),
                ..rule_draft(FirewallKind::Ufw, None)
            };
            m.started(m.model.submit_rule(draft), cx)
        });
        draw(cx);
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        draw(cx);
        assert!(cx.debug_bounds(tip).is_none());
        s.core.mock_release("manage".into());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn resetting_firewalld_target_restores_default(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, 4);
        for (index, expected) in [(2, Some(RuleAction::Drop)), (0, None)] {
            click(cx, "fw-policy");
            click(cx, ("policy-in", index as usize));
            click(cx, "fw-submit");
            click(cx, "dialog-confirm");
            s.wait(cx, |m| m.model.settled() && m.firewall.view.as_ref().unwrap().incoming == expected);
            s.store.read_with(cx, |m, _| assert!(m.issue().is_none() && m.firewall.guard.notice.is_none()));
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn enable_ufw_offers_allow_ssh(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, 0);
        click(cx, "fw-toggle");
        click(cx, "dialog-confirm");
        s.wait(cx, |m| m.model.settled() && !m.firewall.view.as_ref().unwrap().enabled);
        s.store.update(cx, |m, cx| {
            m.model.request_rule_delete(m.firewall.view.as_ref().unwrap().entries[1].clone());
            m.sync(m.model.state(), cx)
        });
        click(cx, "dialog-confirm");
        s.wait(cx, |m| m.model.settled() && m.firewall.rows.len() == 7);
        s.store.update(cx, |m, cx| {
            let mut fw = m.model.firewall_state().unwrap();
            fw.can_allow_ssh = true;
            m.model.sample_firewall(fw);
            m.sync(m.model.state(), cx)
        });
        click(cx, "fw-toggle");
        let label = tf("ui-fw-allow-ssh", &[("port", Arg::Str("22".into()))]);
        cx.update(|w, _| assert_eq!(w.find(label.clone()).checked(), Some(true)));
        click(cx, label.clone());
        cx.update(|w, _| assert_eq!(w.find(label).checked(), Some(false)));
        click(cx, "dialog-confirm");
        s.wait(cx, |m| m.model.settled() && m.firewall.view.as_ref().unwrap().enabled);
        s.store.read_with(cx, |m, _| assert!(!m.firewall.rows.iter().any(|r| r.current)));
        shutdown(&s.root, cx)
    }
    fn pending(s: &Scene, cx: &mut VisualTestContext, failed: bool) {
        s.store.update(cx, |m, cx| {
            let mut fw = m.model.firewall_state().unwrap();
            let change = GuardedChange::Firewall {
                change: FirewallChange::Ping { block: true },
            };
            fw.pending = Some(PendingChange {
                id: "pending".into(),
                seconds: 52,
                change: change.clone(),
            });
            fw.last = failed.then(|| LastOutcome {
                id: "pending".into(),
                at: 1,
                change,
                kind: LastKind::RevertFailed {
                    message: "restore failed".into(),
                },
            });
            m.model.sample_firewall(fw);
            m.sync(m.model.state(), cx)
        });
        draw(cx)
    }
    #[gpui_kit::test]
    fn guard_countdown_auto_revert_and_retry(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, 0);
        s.core.mock_fail_next("reachable".into());
        click(cx, "fw-toggle");
        click(cx, "dialog-confirm");
        wait_until(cx, |_| s.core.mock_calls("reachable".into()) == 1);
        s.core.mock_fail_next("reachable".into());
        s.wait(cx, |m| m.firewall.guard.verifying.is_some());
        s.store.update(cx, |m, _| {
            let end = m.firewall.guard.verify_until;
            assert_eq!(remaining(m, end - 52), 52);
            assert_eq!(remaining(m, end - 51), 51);
        });
        s.wait(cx, |m| {
            matches!(m.firewall.guard.notice, Some(FirewallNotice::Reverted { .. })) && m.model.settled()
        });
        draw(cx);
        click(cx, "fw-dismiss");
        pending(&s, cx, true);
        s.store.read_with(cx, |m, _| assert!(!m.timers.contains_key("guard")));
        let before = s.core.mock_calls("manage".into());
        click(cx, "fw-retry");
        wait_until(cx, |_| s.core.mock_calls("manage".into()) > before);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn guard_poll_only_while_pending_and_visible(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, 0);
        pending(&s, cx, false);
        let calls = || s.core.mock_calls("manage".into());
        let start = calls();
        for n in 1..=2 {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
            if n == 1 {
                assert_eq!(calls(), start)
            } else {
                wait_until(cx, |_| calls() > start)
            }
        }
        s.wait(cx, |m| !m.timers.contains_key("guard") && m.model.settled());
        pending(&s, cx, false);
        s.root.update(cx, |r, cx| r.set_visible(false, cx));
        let start = calls();
        cx.executor().advance_clock(Duration::from_secs(6));
        cx.run_until_parked();
        assert_eq!(calls(), start);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn guard_survives_hidden_window(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, 0);
        s.core.mock_hold("reachable".into());
        click(cx, "fw-toggle");
        click(cx, "dialog-confirm");
        s.root.update(cx, |r, cx| r.set_visible(false, cx));
        wait_until(cx, |_| s.core.mock_calls("reachable".into()) == 1);
        s.core.mock_release("reachable".into());
        s.wait(cx, |m| {
            m.model.settled() && m.model.firewall_state().is_some_and(|f| !f.enabled && f.pending.is_none())
        });
        s.root.update(cx, |r, cx| r.set_visible(true, cx));
        s.wait(cx, |m| {
            m.firewall.guard.verifying.is_none() && m.model.settled() && !m.timers.contains_key("guard-clock")
        });
        shutdown(&s.root, cx)
    }
}
