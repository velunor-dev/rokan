//! Mirrors RokanViews/Overview/HostInspector.swift. The system section starts closed.
use super::*;
use rokan_app::{
    hosts::{HostAction, HostRow, HostStatus, host_action_icon},
    layout::{LayoutEdit, detail_sections},
    monitor::host_details,
    tunnels::TopologyDetail,
};
use std::rc::Rc;

#[derive(Clone, PartialEq)]
enum Subject {
    Batch(Rc<[String]>),
    Link(TopologyDetail),
    Host(HostRow),
}
pub(super) struct Inspector {
    store: Entity<Store>,
    last: Option<Subject>,
}
impl Inspector {
    pub(super) fn new(store: Entity<Store>) -> Self {
        Self { store, last: None }
    }
}
impl Render for Inspector {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let now = if s.overview.read(cx).batch.active() {
            Some(Subject::Batch(batch::targets(s, cx)))
        } else {
            let link = s.core().tunnels().topology_detail().map(Subject::Link);
            link.or_else(|| s.hosts().selected.clone().map(Subject::Host))
        };
        crate::dock::keep(&mut self.last, now.as_ref());
        let row = match &self.last {
            Some(Subject::Batch(targets)) => return batch::selection(self.store.clone(), targets.clone(), cx),
            Some(Subject::Link(link)) => return crate::topology::inspector::link(&self.store, link, cx),
            Some(Subject::Host(row)) => row,
            None => return div(),
        };
        crate::monitor::store::mount(&self.store, Some(row), w, cx);
        let s = self.store.read(cx);
        let desktop = Some(row.id.clone()).filter(|id| s.core().desktops().has(id.clone()));
        if let Some(host) = &desktop {
            desktop_detail::follow(host, &self.store, w, cx)
        }
        let s = self.store.read(cx);
        let defaults = detail_defaults(desktop.is_some());
        let settings = s.core().settings();
        let stored = settings.layout("overview".into()).map(|l| l.sections).unwrap_or_default();
        let mut sections = detail_sections(stored, defaults.clone());
        sections.sort_by_key(|section| section.id != "desktop");
        let motion = s.theme().motion;
        let progress: Vec<_> = sections
            .iter()
            .map(|section| ui::motion::expansion(gpui_kit::SharedString::from(section.id.clone()), !section.collapsed, motion, w, cx))
            .collect();
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let connected = matches!(row.status, HostStatus::Connected { .. });
        let id = row.id.clone();
        let fav = s.overview.clone();
        let action = if row.favorite { HostAction::Unfavorite } else { HostAction::Favorite };
        let star = ui::icon_button(
            t(if row.favorite {
                "ui-host-action-unfavorite"
            } else {
                "ui-host-action-favorite"
            }),
            if row.favorite { Glyph::StarFill } else { Glyph::Star },
            ui::IconButtonSize::Inline,
        )
        .on_click(move |_, w, cx| fav.update(cx, |s, cx| s.perform(action, vec![id.clone()], w, cx)))
        .build(theme);
        let id = row.id.clone();
        let a = s.overview.clone();
        let edit = row.id.clone();
        let bench = row.id.clone();
        let mut benchmark = ui::MenuItem::new(t("ui-bench-open"), Glyph::Lightning, move |w, cx| {
            w.dispatch_action(Box::new(crate::shortcuts::OpenBench { connection: bench.clone() }), cx)
        });
        benchmark.id = Some("host-detail-bench".into());
        let (root, from) = (self.store.clone(), row.id.clone());
        let mut between = ui::MenuItem::new(t("ui-host-action-forward-to"), host_action_icon(HostAction::ForwardToHost), move |w, cx| {
            crate::tunnels::open_between(&root, from.clone(), None, w, cx)
        });
        between.id = Some("host-detail-between".into());
        let entry = rokan_app::route::RouteEntry::Host { connection: row.id.clone() };
        let mut route = ui::MenuItem::new(t("ui-route-open"), host_action_icon(HostAction::RouteTest), move |w, cx| {
            w.dispatch_action(Box::new(crate::shortcuts::OpenRoute { entry: entry.clone() }), cx)
        });
        route.id = Some("host-detail-route".into());
        let mut items = vec![
            ui::MenuItem::new(t("ui-host-action-edit"), host_action_icon(HostAction::Edit), move |w, cx| {
                w.dispatch_action(
                    Box::new(crate::shortcuts::OpenEditor {
                        id: Some(edit.clone()),
                        ..Default::default()
                    }),
                    cx,
                )
            }),
            benchmark,
            route,
            between,
            ui::MenuItem::new(t("ui-host-action-copy-address"), host_action_icon(HostAction::CopyAddress), move |_, cx| {
                a.update(cx, |s, cx| s.copy(id.clone(), cx))
            }),
        ];
        if s.core().hosts().can_disconnect(row.id.clone()) {
            let id = row.id.clone();
            let core = s.core().clone();
            let mut disconnect = ui::MenuItem::new(t("ui-host-action-disconnect"), Glyph::X, move |_, _| core.disconnect_host(id.clone()));
            disconnect.destructive = true;
            items.push(disconnect);
        }
        let more = ui::menu(items).build(
            "detail-menu",
            ui::icon_button(t("ui-more"), Glyph::DotsThree, ui::IconButtonSize::Inline)
                .id("detail-more")
                .look(ui::IconLook::Bare)
                .trigger(theme),
            theme,
        );
        let monitor = s.features.monitor.read(cx);
        let usage = monitor.usage.get(&row.id);
        let windows = desktop.is_some() || usage.is_some_and(|u| u.distro_id == "windows");
        let host = monitor.host.as_ref().filter(|h| h.usage.connection == row.id);
        let header = div()
            .flex()
            .items_center()
            .px(px(m.spacing[3]))
            .gap(px(m.spacing[1]))
            .h(px(m.h44))
            .pr(px(m.h32))
            .child(cells::dot(&row.status, theme, w, m.spacing[1]))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(m.title))
                    .font_weight(crate::ui::SEMIBOLD)
                    .child(row.name.clone()),
            )
            .when_some(usage.filter(|u| !u.latency_text.is_empty()), |e, u| {
                e.child(
                    div()
                        .flex_none()
                        .text_size(px(m.caption))
                        .text_color(theme.color(if u.latency_high { StatusWarn } else { TextTertiary }))
                        .child(u.latency_text.clone()),
                )
            })
            .child(div().flex_1())
            .when(!connected, |e| e.children(cells::primary(row, s)))
            .child(star)
            .child(more);
        let id = row.id.clone();
        let a = s.overview.clone();
        let tile = ui::button(t("ui-nav-terminal"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
            .icon(Glyph::TerminalWindow)
            .help(t("ui-tip-host-terminal"))
            .on_click(move |_, w, cx| a.update(cx, |s, cx| s.connection(id.clone(), w, cx)))
            .build(theme);
        let files = row.id.clone();
        let forward = row.id.clone();
        let header = div().bg(theme.color(Background)).child(header).when(connected, |e| {
            e.child(
                div()
                    .flex()
                    .gap(px(m.spacing[1]))
                    .px(px(m.spacing[3]))
                    .pb(px(m.spacing[2]))
                    .child(tile)
                    .child(
                        ui::button(t("ui-panel-files"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                            .id("host-detail-files")
                            .icon(Glyph::Folder)
                            .help(t("ui-tip-host-files"))
                            .on_click(move |_, w, cx| w.dispatch_action(Box::new(crate::shortcuts::ShowFiles { connection: files.clone() }), cx))
                            .build(theme),
                    )
                    .child(
                        ui::button(t("ui-host-action-forward"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                            .id("host-detail-forward")
                            .icon(Glyph::ArrowsLeftRight)
                            .help(t("ui-tip-host-forward"))
                            .on_click(move |_, w, cx| {
                                w.dispatch_action(
                                    Box::new(crate::shortcuts::NewForward {
                                        connection: Some(forward.clone()),
                                    }),
                                    cx,
                                )
                            })
                            .build(theme),
                    ),
            )
        });
        let details = host_details(row.clone(), usage.cloned());
        let mut detail = ui::scroll("detail", div().size_full(), ui::ScrollAxis::Vertical)
            .edge_fade(Panel, theme)
            .bg(theme.color(Panel))
            .child(header);
        for (section, progress) in sections.into_iter().zip(progress) {
            let open = !section.collapsed;
            let id = section.id;
            let (mut costs, mut action) = (None, None);
            let (label, content) = match id.as_str() {
                "desktop" => (
                    "ai-desktop",
                    desktop
                        .as_ref()
                        .and_then(|host| desktop_detail::section(host, s))
                        .map(IntoElement::into_any_element),
                ),
                "resources" if connected => ("ui-host-resources", crate::monitor::inspector_resources(&row.id, s, w, cx)),
                "system" => ("hosts-column-os", None),
                "costs" => {
                    let section = crate::costs::host(&self.store, &row.id, cx);
                    let body = section.map(|section| {
                        costs = Some(section.meta);
                        action = section.action;
                        section.body
                    });
                    ("ui-nav-costs", body)
                }
                "processes" if connected => ("ui-panel-processes", crate::processes::inspector_section(&row.id, s, w, cx)),
                "containers" if connected && !windows => ("ui-nav-containers", crate::containers::inspector_section(&row.id, s, w, cx)),
                _ => continue,
            };
            let system = id == "system";
            if !system && content.is_none() {
                continue;
            }
            let a = s.overview.clone();
            let defaults = defaults.clone();
            let settings = settings.clone();
            let key = format!("detail-{id}");
            let fold = (gpui_kit::ElementId::from(gpui_kit::SharedString::from(key.clone())), "body");
            let meta = match id.as_str() {
                "desktop" => desktop_detail::picture(&row.id, s).map(|picture| arg("desktop-monitors", "n", picture.monitors.len().to_string())),
                "containers" => host.map(|h| h.containers.len().to_string()),
                "resources" => host
                    .filter(|h| !h.cores.is_empty())
                    .map(|h| rokan_app::i18n::label_count("ui-host-detail-cpu".into(), h.cores.len() as u32)),
                "processes" => {
                    let p = s.features.processes.read(cx);
                    if p.snapshot.sort.column == "cpu" {
                        Some(t("ui-host-by-cpu"))
                    } else {
                        p.sort_title()
                    }
                }
                "system" if !open => Some(details.summary.clone()),
                "costs" => costs,
                _ => None,
            };
            let section = ui::disclosure(gpui_kit::SharedString::from(key.clone()), t(label), open)
                .build(theme)
                .debug_selector(move || key)
                .flex_1()
                .min_w_0()
                .h(px(m.h32))
                .px(px(m.spacing[2]))
                .gap(px(m.spacing[1]))
                .child(div().flex_none().font_weight(crate::ui::SEMIBOLD).child(t(label)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(m.caption))
                        .text_color(theme.color(TextSecondary))
                        .children(meta),
                )
                .on_click(move |_, _, cx| {
                    let write = settings.edit_layout(
                        "overview".into(),
                        vec![],
                        LayoutEdit::CollapseDetail {
                            defaults: defaults.clone(),
                            id: id.clone(),
                            on: open,
                        },
                    );
                    a.update(cx, |s, cx| s.run(async move { write.wait().await }, cx))
                });
            let action = action.map(|action| div().flex_none().pr(px(m.spacing[1])).child(action));
            let section = div().flex().items_center().child(section).children(action);
            let mut group = div().border_b(px(m.separator)).border_color(theme.host_detail_separator).child(section);
            if progress.shown() {
                let body = div().opacity(progress.progress).overflow_hidden();
                if system {
                    let lines = details.lines.iter().enumerate().map(|(i, line)| {
                        div().opacity(progress.row(i, details.lines.len())).child(ui::key_value_line(
                            line.id.clone(),
                            line.title.clone(),
                            line.value.clone(),
                            line.mono,
                            theme,
                        ))
                    });
                    let body = body.p(px(m.spacing[3])).children(lines);
                    group = group.child(progress.clip(fold, body, m.h28 * 7. + 2. * m.spacing[3]));
                } else {
                    group = group.child(progress.body(fold, body.children(content)));
                }
            }
            detail = detail.child(group);
        }
        div().size_full().child(detail)
    }
}
