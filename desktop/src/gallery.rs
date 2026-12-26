//! ProbeShots uses the full content area in Simplified Chinese. Only the breadcrumb changes in the sample.
//! shortcut: the shared Icon set has no distribution logos. Keep their slots until the core exposes them.

use crate::{
    bridge::Store,
    icons::icon,
    theme::{
        Theme,
        ThemeColorName::{self, *},
    },
    ui::*,
};
use ButtonState::*;
use ControlSize::*;
use IconButtonSize::{Inline, Toolbar};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Entity, FontWeight, Role, SharedString, Window, base, div, px, relative};
use rokan_app::{i18n::t, icons::Icon as Glyph, theme::Metrics};

const SECTIONS: [&str; 6] = [
    "ui-shot-buttons",
    "ui-shot-controls",
    "ui-shot-tabs",
    "ui-shot-panels",
    "ui-shot-table",
    "ui-shot-inputs",
];
const PATH: [&str; 4] = ["/", "var", "www", "app"];
const INPUTS: [&str; 3] = ["ui-shot-default", "ui-shot-focus", "ui-shot-error"];
fn l(key: &str) -> SharedString {
    t(key).into()
}
fn frozen(content: impl IntoElement) -> Div {
    div().relative().child(content).child(div().absolute().inset_0().block_mouse_except_scroll())
}
pub struct Gallery {
    store: Entity<Store>,
    depth: usize,
}
impl Gallery {
    pub fn new(store: Entity<Store>) -> Self {
        Self { store, depth: PATH.len() }
    }
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.entity();
        let t = self.store.read(cx).theme();
        let m = &t.metrics;
        let s = Samples { t, m, u: m.spacing[1] };
        let gap = m.spacing[2];
        let column = m.center_min_width;
        let mut path = hstack(s.u).h(px(m.h32)).child(icon(Glyph::Folder, px(m.icon_small), t.color(Icon)));
        for (i, &part) in PATH[..self.depth].iter().enumerate() {
            let owner = owner.clone();
            let last = i + 1 == self.depth;
            path = path.when(i != 0, |e| e.child(icon(Glyph::CaretRight, px(m.icon_small), t.color(Icon)))).child(
                control(("path", i), part, t)
                    .text_color(t.color(if last { TextEmphasis } else { TextSecondary }))
                    .child(part)
                    .on_click(move |_, _, cx| {
                        if !last {
                            owner.update(cx, |s, cx| {
                                s.depth = i + 1;
                                cx.notify()
                            });
                        }
                    }),
            );
        }
        let inputs = hstack(s.u).items_start().child(s.inputs().child(path)).child(s.menu());
        let content = vstack(gap)
            .p(px(gap))
            .min_w(px(column + 2. * m.sidebar_width + m.h40 + 2. * gap + m.spacing[3] + s.u))
            .text_size(px(m.body))
            .line_height(px(m.body))
            .text_color(t.color(Text))
            .whitespace_nowrap()
            .child(
                hstack(m.spacing[6])
                    .items_start()
                    .child(s.section(0, s.buttons()).w(px(column)).flex_none())
                    .child(s.section(1, s.controls()).flex_1()),
            )
            .child(s.section(2, s.tabs()))
            .child(s.section(3, s.panels()))
            .child(
                hstack(m.spacing[3])
                    .items_start()
                    .child(s.section(4, s.table()).w(px(column + m.h40)).flex_none())
                    .child(s.section(5, inputs).flex_1()),
            );
        scroll("gallery", div().size_full(), ScrollAxis::Both).bg(t.color(Background)).child(content)
    }
}

struct Samples<'a> {
    t: &'a Theme,
    m: &'a Metrics,
    u: f32,
}
impl Samples<'_> {
    fn section(&self, i: usize, content: impl IntoElement) -> Div {
        let (t, m) = (self.t, self.m);
        let key = SECTIONS[i];
        let heading = hstack(m.spacing[2])
            .h(px(m.h20))
            .flex_none()
            .child(
                div()
                    .id(key)
                    .debug_selector(move || key.into())
                    .role(Role::Heading)
                    .text_size(px(m.title))
                    .line_height(px(m.h20))
                    .text_color(t.color(TextEmphasis))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{} · {}", i + 2, l(key))),
            )
            .child(div().h(px(m.separator)).flex_1().bg(t.color(Separator)));
        let body = if i == 5 { div().child(content) } else { frozen(content) };
        vstack(m.spacing[2]).flex_none().child(heading).child(div().id(("section", i)).child(body))
    }
    fn caption(&self, key: &str) -> Div {
        div()
            .text_size(px(self.m.caption))
            .line_height(px(self.m.caption))
            .text_color(self.t.color(TextTertiary))
            .child(l(key))
    }
    fn buttons(&self) -> Div {
        let (t, m) = (self.t, self.m);
        let w = px(m.center_min_width / 6.);
        let mut grid = vstack(self.u).child(
            hstack(0.)
                .child(div().w(w))
                .children(["ui-shot-default", "ui-shot-hover", "ui-shot-pressed", "ui-shot-focus", "ui-shot-disabled"].map(|id| self.caption(id).w(w))),
        );
        for (i, (kind, name, title)) in [
            (ButtonKind::Primary, "ui-shot-primary", "ui-save"),
            (ButtonKind::Secondary, "ui-shot-secondary", "ui-host-new"),
            (ButtonKind::Text, "ui-shot-text", "ui-cancel"),
            (ButtonKind::Danger, "ui-shot-danger", "ui-shot-delete"),
        ]
        .into_iter()
        .enumerate()
        {
            let title = l(title);
            grid = grid.child(
                hstack(0.)
                    .child(div().w(w).child(l(name)))
                    .children([Normal, Hover, Pressed, Focused, Disabled].into_iter().enumerate().map(|(j, state)| {
                        let mut b = button(title.clone(), kind, Regular).state(state).id(("sample", i * 5 + j));
                        if kind == ButtonKind::Secondary {
                            b = b.icon(Glyph::Plus);
                        }
                        hstack(0.).w(w).child(b.build(t).sample().gap(px(self.u)))
                    })),
            );
        }
        let compact = |key: &str| button(l(key), ButtonKind::Secondary, Compact);
        grid.child(
            hstack(0.).child(div().w(w).child(l("ui-density-compact"))).child(
                hstack(m.spacing[3])
                    .child(compact("ui-host-import").icon(Glyph::ArrowLineDown).build(t).sample())
                    .child(compact("ui-host-action-connect").icon(Glyph::Power).build(t).sample())
                    .child(compact("ui-files-follow").on(true).build(t).sample()),
            ),
        )
    }
    fn inline(&self, key: &str, g: Glyph) -> IconFace {
        icon_button(l(key), g, Inline).build(self.t).sample()
    }
    fn more(&self) -> IconFace {
        self.inline("ui-more", Glyph::DotsThree)
    }
    fn controls(&self) -> Div {
        let (t, m) = (self.t, self.m);
        let example = |id: &'static str| vstack(m.spacing[0]).items_start().flex_1().min_w_0().id(id);
        let bells = hstack(self.u).children(
            [
                ("ui-shot-default", Normal),
                ("ui-shot-hover", Hover),
                ("ui-shot-focus", Focused),
                ("ui-shot-disabled", Disabled),
                ("ui-shot-badge", Normal),
            ]
            .map(|(id, state)| {
                example(id)
                    .child(
                        icon_button(l("ui-notifications"), Glyph::Bell, Toolbar)
                            .state(state)
                            .badge(id == "ui-shot-badge")
                            .build(t)
                            .sample(),
                    )
                    .child(self.caption(id))
            }),
        );
        let panels = hstack(self.u)
            .children(
                [
                    (PanelEdge::Left, Some(true), "ui-shot-open"),
                    (PanelEdge::Left, Some(false), "ui-shot-closed"),
                    (PanelEdge::Bottom, Some(true), "ui-panel-bottom"),
                    (PanelEdge::Right, None, "ui-shot-absent"),
                ]
                .map(|(edge, open, id)| example(id).child(panel_toggle(edge, open).build(t).sample()).child(self.caption(id))),
            )
            .child(
                hstack(self.u).flex_1().child(self.more()).child(
                    div()
                        .id("hovered")
                        .child(icon_button(l("ui-more"), Glyph::DotsThree, Inline).state(Hover).build(t).sample()),
                ),
            );
        let switches = hstack(self.u).children(
            [
                ("ui-reduce-motion-off", false, Normal),
                ("ui-reduce-motion-on", true, Normal),
                ("ui-shot-focus", true, Focused),
                ("ui-shot-disabled", false, Disabled),
            ]
            .map(|(id, on, state)| example(id).child(toggle(l(id), on, state, t).sample()).child(self.caption(id))),
        );
        let boxes = hstack(self.u).children(
            [
                ("ui-shot-unchecked", false, Normal),
                ("ui-shot-checked", true, Normal),
                ("ui-shot-mixed", false, Normal),
                ("ui-shot-focus", true, Focused),
                ("ui-shot-disabled", false, Disabled),
            ]
            .map(|(id, on, state)| {
                example(id)
                    .child(checkbox(l(id), on, id == "ui-shot-mixed", state, t).sample())
                    .child(self.caption(id))
            }),
        );
        vstack(m.spacing[2]).children([bells, panels, switches, boxes].into_iter().enumerate().map(|(i, r)| r.id(("controls", i))))
    }

    fn tabs(&self) -> Div {
        let (t, m) = (self.t, self.m);
        let choice = |id: &str| Choice::new(l(id));
        let mut transfers = choice("ui-nav-transfers").detail("2");
        transfers.hovered = true;
        let nav = nav_tabs(
            "nav",
            vec![
                choice("ui-nav-overview"),
                choice("ui-nav-terminal").detail("3"),
                transfers,
                choice("ui-nav-containers"),
                choice("ui-nav-forwards").detail("2"),
                Choice::new("AI"),
            ],
            0,
            t,
            |_, _, _| {},
        )
        .tab_stop(false);
        let tabs = base::Tabs::new("dock").tab_stop(false).flex().gap(px(m.spacing[3])).children(
            [
                choice("ui-panel-files"),
                choice("ui-nav-transfers").detail("2"),
                choice("ui-nav-forwards").detail("2"),
                choice("ui-command-history").mark(TabMark::Alert),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, c)| panel_tab(("panel", i), c, i == 0, t)),
        );
        let header = panel_header(t)
            .debug_selector(|| "dock-header".into())
            .bg(t.color(Panel))
            .child(tabs)
            .child(div().flex_1())
            .child(self.more())
            .child(self.inline("ui-dock-collapse", Glyph::CaretDown));
        let filter = seg_control(
            "filter",
            vec![
                choice("ui-activity-all").detail("8"),
                choice("ui-host-status-connected").detail("5"),
                choice("ui-host-status-idle").detail("3"),
                choice("ui-monitor-alert").detail("1"),
            ],
            0,
            Regular,
            t,
            |_, _, _| {},
        )
        .tab_stop(false);
        let range = seg_control(
            "range",
            vec![choice("ui-monitor-range-live"), choice("ui-monitor-range-hour"), choice("ui-monitor-range-day")],
            0,
            Compact,
            t,
            |_, _, _| {},
        )
        .tab_stop(false);
        hstack(m.spacing[5])
            .items_start()
            .child(vstack(self.u).flex_1().min_w_0().child(nav).child(header))
            .child(vstack(self.u).items_start().flex_none().child(filter).child(range))
            .child(div().flex_1().min_w_0().child(self.sessions()))
    }

    fn sessions(&self) -> Div {
        let (t, m) = (self.t, self.m);
        let mut strip = hstack(m.spacing[0])
            .debug_selector(|| "session-strip".into())
            .items_end()
            .h(px(m.h32))
            .px(px(self.u))
            .bg(t.color(Panel))
            .w_full()
            .overflow_hidden()
            .border_b(px(m.separator))
            .border_color(t.color(Separator));
        for (i, (name, state)) in [
            ("prod-web-01".into(), Some(Status::Alert)),
            ("prod-db-01".into(), Some(Status::Ok)),
            ("test-api-01".into(), Some(Status::Offline)),
            (l("ui-forward-node-local"), None),
        ]
        .into_iter()
        .enumerate()
        {
            let active = i == 0;
            let ink = t.color(if active { TextEmphasis } else { TextSecondary });
            let tab = hstack(self.u)
                .min_w_0()
                .h(px(m.h28))
                .pl(px(m.spacing[2]))
                .pr(px(if active { m.spacing[0] } else { self.u }))
                .text_color(ink)
                .when(active, |e| {
                    e.rounded_t(px(m.radius))
                        .border(px(m.separator))
                        .border_color(t.color(Separator))
                        .bg(t.color(Terminal))
                })
                .map(|e| match state {
                    Some(s) => e.child(status_dot(("tab-status", i), s, t)),
                    None => e.child(icon(Glyph::TerminalWindow, px(m.icon_small), ink)),
                })
                .child(div().min_w_0().truncate().child(name))
                .when(active, |e| e.child(count_badge("2", t)).child(self.inline("ui-action-close-tab", Glyph::X)));
            strip = strip.child(tab);
        }
        strip.child(self.inline("ui-action-new-local-terminal", Glyph::Plus).flex_none())
    }

    fn panels(&self) -> Div {
        let (t, m) = (self.t, self.m);
        let filter = seg_control(
            "activity-filter",
            vec![Choice::new(l("ui-activity-all")), Choice::new(l("ui-activity-alerts-only"))],
            0,
            Compact,
            t,
            |_, _, _| {},
        )
        .tab_stop(false);
        let activity = panel_shell(l("ui-panel-activity"), None, hstack(self.u).child(filter).child(self.more()), t)
            .flex_1()
            .children(
                [
                    ("14:02", Status::Alert, "ui-shot-bell", "ui-activity-view-session"),
                    ("13:52", Status::Alert, "ui-shot-usage", "ui-monitor-alert"),
                    ("13:41", Status::Ok, "ui-shot-connected", "ui-shot-key"),
                    ("13:40", Status::Ok, "ui-shot-forward", "ui-forward-node-local"),
                    ("12:47", Status::Offline, "ui-shot-disconnected", "ui-shot-server-closed"),
                ]
                .map(|(time, state, text, meta)| list_row(time, time, state, l(text), l(meta), t).when(time == "13:52", |e| e.bg(t.color(HoverRow)))),
            );
        let fill = |(name, value, fraction): (&'static str, &'static str, f32)| {
            hstack(self.u)
                .relative()
                .px(px(m.spacing[2]))
                .h(px(m.h28))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(m.accent_line))
                        .bottom(px(m.accent_line))
                        .w(relative(fraction))
                        .bg(t.color(ChartBlue).opacity(0.10))
                        .rounded_r(px(m.radius_mark)),
                )
                .child(name)
                .child(div().flex_1())
                .child(value)
        };
        let transfers = panel_shell(
            l("ui-nav-transfers"),
            Some(format!("{} 2", l("ui-in-progress")).into()),
            hstack(self.u).child(self.more()).child(self.inline("ui-dock-collapse", Glyph::CaretDown)),
            t,
        )
        .flex_1()
        .children(
            [
                ("backup-1128.tar.gz", "68% · 2.4 MB/s", 0.68),
                ("dump-1129.sql.gz", "31% · 1.1 MB/s", 0.31),
                ("release-2.4.1.tar.gz", "84 MB · 13:12", 0.),
            ]
            .map(fill),
        );
        let disks = panel_shell(l("ui-monitor-disks"), Some("3".into()), div(), t).w(px(m.detail_width)).children(
            [
                ("/", "61 / 100 GB", 0.61),
                ("/data", "318 / 500 GB", 0.636),
                ("/var/lib/docker", "35 / 48 GB", 35. / 48.),
            ]
            .map(fill),
        );
        hstack(m.spacing[3])
            .items_start()
            .child(activity.id("activity"))
            .child(transfers.id("transfers"))
            .child(disks)
    }

    fn usage(&self, percent: u8, color: ThemeColorName) -> Div {
        let (t, m) = (self.t, self.m);
        let w = px(m.progress_width);
        hstack(m.radius)
            .w(px(11. * self.u))
            .child(
                div()
                    .w(w)
                    .h(px(m.progress_height))
                    .rounded_full()
                    .bg(t.color(Track))
                    .child(div().w(relative(percent as f32 / 100.)).h_full().rounded_full().bg(t.color(color))),
            )
            .child(
                div()
                    .w(w)
                    .text_right()
                    .text_size(px(m.caption))
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("{percent}%")),
            )
    }
    fn table(&self) -> Div {
        let (t, m, u) = (self.t, self.m, self.u);
        let check = |name: SharedString, on, mixed| {
            hstack(0.)
                .w(px(m.h40))
                .flex_none()
                .justify_center()
                .child(checkbox(name, on, mixed, Normal, t).sample())
        };
        let heading = hstack(0.)
            .h(px(m.h28))
            .text_size(px(m.caption))
            .text_color(t.color(TextTertiary))
            .font_weight(FontWeight::MEDIUM)
            .child(check(l("ui-shot-checked"), false, true))
            .child(div().pl(px(m.spacing[2])).w(px(22. * u)).child(format!("{} ↑", l("ui-files-name"))))
            .child(div().w(px(22. * u)).child(l("ui-editor-host")))
            .child(div().w(px(14. * u)).child(l("ui-shot-system")))
            .child(div().w(px(11. * u)).child("CPU"))
            .child(div().w(px(11. * u)).child(l("ui-monitor-memory")))
            .child(div().w(px(11. * u)).child(l("ui-monitor-disks")))
            .child(div().w(px(9. * u)).text_right().child(l("ui-shot-latency")));
        let group = hstack(0.)
            .h(px(m.h28))
            .pl(px(m.spacing[2]))
            .bg(t.color(Panel))
            .text_color(t.color(TextTertiary))
            .text_size(px(m.caption))
            .child(format!("{} 5", l("ui-shot-production")));
        let hosts = [
            ("prod-web-01", "deploy@203.0.113.24", "24.04", Some("ubuntu"), Some(HoverRow), false, false),
            ("prod-db-01", "root@203.0.113.31", "12", Some("debian"), Some(SelectionRow), false, false),
            ("test-worker-01", "deploy@192.0.2.18", "22.04", Some("ubuntu"), None, true, false),
            ("vps-tokyo", "root@198.51.100.40", "—", None, None, false, true),
            ("nas-home", "root@192.0.2.19", "12", Some("debian"), None, true, true),
        ];
        vstack(0.).child(heading).child(group).children(
            hosts
                .into_iter()
                .enumerate()
                .map(|(i, (name, address, system, distro, fill, checked, focused))| {
                    let connected = fill.is_some();
                    let usage = hstack(0.).w(px(42. * u)).flex_none();
                    let usage = match i {
                        0 | 1 => {
                            let (cpu, mem, disk, latency) = if i == 0 { (23, 64, 72, "32 ms") } else { (41, 78, 91, "34 ms") };
                            usage
                                .child(self.usage(cpu, Data))
                                .child(self.usage(mem, if i == 0 { Data } else { StatusWarn }))
                                .child(self.usage(disk, if i == 0 { Data } else { StatusAlert }))
                                .child(div().w(px(9. * u)).text_right().font_family(t.terminal_family.clone()).child(latency))
                        }
                        _ => usage.child(self.caption(if i == 3 { "ui-host-never" } else { "ui-shot-recent" })),
                    };
                    let actions = hstack(m.spacing[0])
                        .flex_1()
                        .justify_end()
                        .pr(px(u))
                        .when(connected, |e| {
                            e.child(self.inline("ui-nav-terminal", Glyph::TerminalWindow))
                                .child(self.inline("ui-panel-files", Glyph::Folder))
                        })
                        .when(!connected, |e| {
                            e.child(button(l("ui-host-action-connect"), ButtonKind::Secondary, Compact).build(t).sample())
                        })
                        .child(self.more());
                    hstack(0.)
                        .id(("host", i))
                        .relative()
                        .h(px(m.h32))
                        .bg(t.color(if checked { SelectionRow } else { fill.unwrap_or(Background) }))
                        .child(check(name.into(), checked, false))
                        .child(
                            hstack(u)
                                .flex_none()
                                .w(px(22. * u))
                                .pl(px(m.spacing[2]))
                                .child(status_dot("status", if connected { Status::Ok } else { Status::Offline }, t))
                                .child(name),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(22. * u))
                                .font_family(t.terminal_family.clone())
                                .text_color(t.color(if fill == Some(SelectionRow) { TextSelected } else { TextTertiary }))
                                .child(address),
                        )
                        .child(
                            hstack(u)
                                .flex_none()
                                .w(px(14. * u))
                                .when_some(distro, |e, d| {
                                    e.child(div().id("distro").role(Role::Image).aria_label(d).size(px(m.icon_small)))
                                })
                                .child(system),
                        )
                        .child(usage)
                        .child(actions)
                        .child(div().absolute().bottom_0().w_full().h(px(m.separator)).bg(t.color(Hairline)))
                        .when(focused, |e| {
                            e.child(div().absolute().inset_0().border(px(m.accent_line)).border_color(t.color(StatusInfo)))
                        })
                }),
        )
    }
    fn menu(&self) -> Div {
        let entries = [
            ("ui-search-terminal", Glyph::TerminalWindow, Some("⌘T")),
            ("ui-panel-files", Glyph::Folder, Some("⇧⌘F")),
            ("ui-host-action-copy-address", Glyph::Copy, None),
            ("ui-host-action-edit", Glyph::PencilSimple, Some("⌘E")),
            ("ui-shot-delete", Glyph::Trash, None),
        ]
        .into_iter()
        .map(|(key, g, shortcut)| {
            let danger = key == "ui-shot-delete";
            let title = if danger { format!("{}…", l(key)).into() } else { l(key) };
            let mut item = MenuItem::new(title, g, |_, _| {});
            item.destructive = danger;
            item.shortcut = shortcut.map(str::to_owned);
            item
        })
        .collect();
        menu(entries).separators(vec![3, 4]).selected(1).list(self.t)
    }
    fn inputs(&self) -> Div {
        let (t, m, u) = (self.t, self.m, self.u);
        let labels = vstack(u).flex_none().items_start().children(
            INPUTS
                .into_iter()
                .enumerate()
                .map(|(i, id)| hstack(0.).h(px(m.h32)).when(i == 2, |e| e.items_start()).child(self.caption(id))),
        );
        let inputs = vstack(u)
            .flex_1()
            .min_w_0()
            .whitespace_normal()
            .children(INPUTS.into_iter().enumerate().map(|(i, key)| {
                let value = match i {
                    0 => l("ui-sidebar-filter"),
                    1 => "prod".into(),
                    _ => "203.0.113.".into(),
                };
                let field = input_surface(t, i == 2, i == 1)
                    .when(i == 0, |e| e.text_color(t.color(TextTertiary)))
                    .child(div().truncate().child(value));
                vstack(u)
                    .debug_selector(move || key.into())
                    .child(field)
                    .when(i == 2, |e| e.child(error_text_small("gallery-error", l("ui-shot-invalid"), t)))
            }));
        let grid = hstack(u).items_start().child(labels).child(inputs);
        vstack(u)
            .w(px(m.sidebar_width))
            .flex_none()
            .child(frozen(grid))
            .child(
                hstack(u)
                    .children([Status::Ok, Status::Warn, Status::Alert, Status::Offline].map(|s| status_dot(("status", s as usize), s, t)))
                    .child(count_badge("3", t))
                    .child(tag("web 3", t).flex_1().min_w_0())
                    .child(tag("docker 4", t).flex_1().min_w_0())
                    .child(mark("SSH", t).flex_none().debug_selector(|| "ssh-mark".into())),
            )
            .child(
                hstack(u).text_size(px(m.caption)).children(
                    [
                        ("ui-host-status-connected", StatusOk),
                        ("ui-shot-near", StatusWarn),
                        ("ui-shot-denied", TextAlert),
                        ("ui-host-status-idle", TextTertiary),
                    ]
                    .map(|(key, color)| div().text_color(t.color(color)).child(l(key))),
                ),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[gpui_kit::test]
    fn gallery_layout_and_tab_order(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, shell, cx) = crate::shell::tests::open(cx, rokan_app::backend::mock::MockScenario::Showcase);
        shell.update_in(cx, |s, w, cx| s.show_gallery(w, cx));
        crate::bridge::draw(cx);
        cx.simulate_resize(gpui_kit::size(px(1281.), px(900.)));
        crate::bridge::draw(cx);
        let header = cx.debug_bounds("dock-header").unwrap();
        let cx_width = cx.debug_bounds("session-strip").unwrap().size.width;
        let mark = cx.debug_bounds("ssh-mark").unwrap();
        let inputs = cx.debug_bounds(SECTIONS[5]).unwrap();
        let m = store.read_with(cx, |s, _| s.theme().metrics.clone());
        let title = cx.debug_bounds("title-menu").unwrap();
        let first = cx.debug_bounds(SECTIONS[0]).unwrap();
        for _ in 0..2 {
            cx.update(|w, cx| w.focus_next(cx));
            crate::bridge::draw(cx);
        }
        cx.update(|w, _| {
            assert_eq!(
                (
                    first.top() >= title.bottom(),
                    mark.right() <= inputs.left() + px(m.sidebar_width),
                    (header.size.width - cx_width).abs() <= px(1.),
                    w.find(("path", 0usize)).focused()
                ),
                (true, true, true, Some(true)),
                "{header:?} {mark:?}"
            );
        });
        cx.update(|w, cx| w.focus_prev(cx));
        crate::bridge::draw(cx);
        cx.update(|w, _| {
            assert_eq!(w.find("title-menu").focused(), Some(true));
        });
        crate::shell::tests::shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn gallery_matches_mac_sections(cx: &mut gpui_kit::TestAppContext) {
        assert_eq!(
            SECTIONS,
            [
                "ui-shot-buttons",
                "ui-shot-controls",
                "ui-shot-tabs",
                "ui-shot-panels",
                "ui-shot-table",
                "ui-shot-inputs"
            ]
        );
        assert!(
            crate::parse_args(["--mock", "showcase", "--gallery"].into_iter().map(String::from))
                .unwrap()
                .gallery
        );

        let (store, shell, cx) = crate::shell::tests::open(cx, rokan_app::backend::mock::MockScenario::Showcase);
        shell.update_in(cx, |s, w, cx| s.show_gallery(w, cx));
        crate::bridge::draw(cx);
        let bounds = SECTIONS.map(|id| cx.debug_bounds(id).unwrap());
        let expected = cx.update(|w, cx| {
            let m = &store.read(cx).theme().metrics;
            let widest = INPUTS
                .map(|key| {
                    let text = l(key);
                    let run = w.text_style().to_run(text.len());
                    w.text_system().shape_line(text, px(m.caption), &[run], None).width
                })
                .into_iter()
                .max()
                .unwrap();
            bounds[5].left() + widest + px(m.spacing[1])
        });
        for id in INPUTS {
            let field = cx.debug_bounds(id).unwrap();
            assert!(
                (field.left() - expected).abs() <= px(1.),
                "field {id} starts at {:?}, expected {expected:?}",
                field.left()
            );
        }
        use gpui_kit::test::TestWindowExt as _;
        crate::bridge::scroll(cx, bounds[2].center(), 0., -100.);
        cx.update(|w, cx| {
            let last = w.find(("path", 3usize));
            assert!(last.bounds().bottom() <= px(900.) && last.visible(), "{last:?}");
            w.click(("path", 1usize), cx);
            assert!(w.try_find(("path", 2usize)).is_none());
        });
        assert_eq!(bounds[0].top(), bounds[1].top());
        assert_eq!(bounds[4].top(), bounds[5].top());
        assert!(bounds[0].left() < bounds[1].left() && bounds[4].left() < bounds[5].left());
        for pair in bounds[1..5].windows(2) {
            assert!(pair[0].bottom() < pair[1].top());
        }
        assert!(bounds[5].right() <= px(1440.) && bounds[5].bottom() <= px(900.));
        crate::shell::tests::shutdown(&store, cx);
    }
}
