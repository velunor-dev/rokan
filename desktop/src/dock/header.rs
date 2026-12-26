//! Mirrors RokanViews/Dock/DockHeader.swift and DockDrag.swift.
use super::*;
use rokan_app::icons::Icon as Glyph;
#[derive(Clone)]
pub(super) struct Drag {
    page: &'static str,
    id: &'static str,
    title: &'static str,
}
impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(t(self.title))
    }
}
fn lift(area: gpui_kit::WeakEntity<DockArea>) -> impl Fn(&Drag, gpui_kit::Point<gpui_kit::Pixels>, &mut Window, &mut App) -> Entity<Drag> {
    move |drag, _, _, cx| {
        let drag = cx.new(|_| drag.clone());
        let _ = area.update(cx, |area, _| area.lifted = drag.downgrade());
        drag
    }
}
impl DockArea {
    pub(super) fn drop_panel(&mut self, drag: &Drag, d: Dock, target: Option<&str>, cx: &mut Context<Self>) {
        if drag.page != self.page || !self.panels.iter().any(|p| p.id == drag.id) {
            return;
        }
        let panel = drag.id.to_owned();
        if state(&self.layout, d).panels.contains(&panel) {
            if let Some(target) = target.filter(|id| *id != panel) {
                self.edit(
                    LayoutEdit::Reorder {
                        dock: d,
                        panel,
                        target: target.into(),
                    },
                    cx,
                )
            }
        } else {
            self.shown[d as usize] = true;
            self.edit(LayoutEdit::Move { panel, dock: d }, cx)
        }
    }
    pub(super) fn drop_zones(&self, fit: Fit, theme: &Theme, cx: &Context<Self>) -> Vec<Div> {
        DOCKS
            .into_iter()
            .filter(|d| fit.size(*d) == 0.)
            .map(|d| {
                let zone = div()
                    .debug_selector(|| "dock-zone".into())
                    .absolute()
                    .bg(theme.color(SelectionRow).opacity(0.5))
                    .on_drop(cx.listener(move |s, drag: &Drag, _, cx| s.drop_panel(drag, d, None, cx)));
                match d {
                    Leading => zone.left_0().top_0().h_full().w(px(fit.width / 3.)),
                    Trailing => zone.right_0().top_0().h_full().w(px(fit.width / 3.)),
                    Bottom => zone.bottom_0().left(px(fit.width / 3.)).w(px(fit.width / 3.)).h(px(fit.height / 3.)),
                }
            })
            .collect()
    }
    pub(super) fn header(&self, d: Dock, theme: &Theme, width: f32, w: &Window, cx: &Context<Self>) -> Div {
        let st = state(&self.layout, d);
        let m = &theme.metrics;
        let compact = st.active.as_deref() == Some("monitor") && {
            let titles = self
                .panels
                .iter()
                .filter(|p| st.panels.iter().any(|id| id == p.id))
                .map(|p| crate::overview::measure(t(p.title).into(), m.body, w) + m.spacing[1])
                .sum::<f32>();
            let range = if width >= 10. * m.h44 { 3. * m.h56 } else { m.h56 };
            titles + range + 2. * m.h24 + m.spacing[3] > width
        };
        let panels: Vec<_> = st.panels.iter().filter_map(|id| self.panels.iter().find(|p| p.id == id)).collect();
        let selected = panels.iter().position(|p| Some(p.id) == st.active.as_deref()).unwrap_or_default();
        let choices = panels.iter().map(|panel| {
            let id = panel.id;
            let count = (panel.count)(self.store.read(cx), cx);
            let mut choice = ui::Choice::new(panel.heading.map_or_else(|| t(panel.title), |heading| heading(self.store.read(cx), cx)));
            choice.id = Some(id);
            if compact {
                choice.icon = match id {
                    "monitor" => Some(Glyph::Gauge),
                    "processes" => Some(Glyph::Article),
                    "system" => Some(Glyph::Info),
                    "commands" => Some(Glyph::Lightning),
                    _ => None,
                };
            }
            if count > 0 {
                choice = choice.detail(count.to_string())
            }
            choice
        });
        let tabs = ui::panel_tabs(("dock-tabs", d as usize), m.spacing[1], choices.collect(), selected, theme, |i, tab| {
            let panel = panels[i];
            let id = panel.id;
            tab.on_click(cx.listener(move |s, _, _, cx| s.edit(LayoutEdit::Activate { panel: id.into() }, cx)))
                .on_drag(
                    Drag {
                        page: self.page,
                        id,
                        title: panel.title,
                    },
                    lift(cx.weak_entity()),
                )
                .on_drop(cx.listener(move |s, drag: &Drag, _, cx| {
                    cx.stop_propagation();
                    s.drop_panel(drag, d, Some(id), cx)
                }))
        })
        .sliding(true);
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(m.h32))
            .px(px(m.spacing[1]))
            .border_b(px(m.separator))
            .border_color(theme.color(Separator))
            .child(
                ui::scroll(("dock-scroll", d as usize), div().flex_1().min_w_0(), ui::ScrollAxis::Horizontal)
                    .bare()
                    .child(tabs),
            )
            .children(
                self.panels
                    .iter()
                    .find(|p| Some(p.id) == st.active.as_deref())
                    .and_then(|p| p.accessory.clone()),
            )
            .child(self.controls[d as usize].clone())
    }
}

pub(super) struct Controls(pub gpui_kit::WeakEntity<DockArea>, pub Dock);
impl Render for Controls {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.0.upgrade().unwrap();
        let dock = owner.read(cx);
        let theme = dock.store.read(cx).theme();
        let d = self.1;
        let st = state(&dock.layout, d);
        let m = &theme.metrics;
        let mut items = Vec::new();
        if st.active.as_deref() == Some("batch-results") && st.panels.iter().any(|id| id == "overview-bottom") {
            let area = owner.clone();
            items.push(ui::MenuItem::new(t("ui-panel-overview-bottom"), Glyph::Clock, move |_, cx| {
                area.update(cx, |s, cx| {
                    s.edit(
                        LayoutEdit::Activate {
                            panel: "overview-bottom".into(),
                        },
                        cx,
                    )
                });
            }));
        }
        for (dest, label, glyph) in [
            (Leading, "ui-dock-move-leading", Glyph::Sidebar),
            (Bottom, "ui-dock-move-bottom", Glyph::SquareHalfBottom),
            (Trailing, "ui-dock-move-trailing", Glyph::SidebarMirror),
        ] {
            if dest == d {
                continue;
            }
            let panel = st.active.clone().unwrap();
            let area = owner.clone();
            items.push(ui::MenuItem::new(t(label), glyph, move |_, cx| {
                area.update(cx, |s, cx| {
                    s.shown[dest as usize] = true;
                    s.edit(
                        LayoutEdit::Move {
                            panel: panel.clone(),
                            dock: dest,
                        },
                        cx,
                    )
                })
            }));
        }
        let area = owner.clone();
        let active = dock.panels.iter().find(|p| Some(p.id) == st.active.as_deref()).unwrap();
        let glyph = match d {
            Leading => Glyph::Sidebar,
            Trailing => Glyph::SidebarMirror,
            Bottom => Glyph::CaretDown,
        };
        let trigger = ui::icon_button(
            t(if st.collapsed { "ui-dock-expand" } else { "ui-dock-collapse" }),
            glyph,
            ui::IconButtonSize::Inline,
        )
        .id(("dock-menu", d as usize))
        .frame(if active.id == "manage-detail" && st.panels.len() == 1 { m.h32 } else { m.h24 }, m.radius_mark)
        .look(ui::IconLook::Bare)
        .on_click(move |_, w, cx| area.update(cx, |s, cx| s.toggle(d, w, cx)))
        .trigger(theme);
        div()
            .flex()
            .items_center()
            .h(px(m.h32))
            .when(active.id == "ai-history", |e| e.gap(px(m.spacing[1])))
            .when(d == Bottom, |e| {
                e.child(
                    ui::icon_button(
                        t(if dock.maximized { "ui-dock-restore" } else { "ui-dock-maximize" }),
                        if dock.maximized { Glyph::ArrowsIn } else { Glyph::ArrowsOut },
                        ui::IconButtonSize::Inline,
                    )
                    .on_click(move |_, w, cx| {
                        owner.update(cx, |s, cx| {
                            s.focus.focus(w, cx);
                            s.maximize(cx)
                        })
                    })
                    .build(theme),
                )
            })
            .child(
                div()
                    .id(("move-drag", d as usize))
                    .on_drag(
                        Drag {
                            page: dock.page,
                            id: active.id,
                            title: active.title,
                        },
                        lift(self.0.clone()),
                    )
                    .child(ui::menu(items).context(("move", d as usize), trigger, theme)),
            )
    }
}
