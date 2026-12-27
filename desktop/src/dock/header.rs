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
    fn drag(&self, panel: &PanelDef) -> Drag {
        Drag {
            page: self.page,
            id: panel.id,
            title: panel.title,
        }
    }
    fn moves(&self, owner: &Entity<Self>, panel: &PanelDef, d: Dock) -> Vec<ui::MenuItem> {
        let panel = panel.id;
        let places = [
            (Leading, "ui-dock-move-leading", Glyph::Sidebar),
            (Bottom, "ui-dock-move-bottom", Glyph::SquareHalfBottom),
            (Trailing, "ui-dock-move-trailing", Glyph::SidebarMirror),
        ];
        let others = places.into_iter().filter(|(dest, ..)| *dest != d);
        others
            .map(|(dock, label, glyph)| {
                let area = owner.clone();
                ui::MenuItem::new(t(label), glyph, move |_, cx| {
                    area.update(cx, |s, cx| {
                        s.shown[dock as usize] = true;
                        s.edit(LayoutEdit::Move { panel: panel.into(), dock }, cx)
                    })
                })
            })
            .collect()
    }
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
        let panels: Vec<_> = st.panels.iter().filter_map(|id| self.panels.iter().find(|p| p.id == id)).collect();
        let range = match st.active.as_deref() {
            Some("monitor") if width >= 10. * m.h44 => 3. * m.h56 + m.h24,
            Some("monitor") => m.h56 + m.h24,
            _ => 0.,
        };
        let room = width - range - m.h24 - m.spacing[3];
        let selected = panels.iter().position(|p| Some(p.id) == st.active.as_deref()).unwrap_or_default();
        let choices = panels.iter().map(|panel| {
            let id = panel.id;
            let count = (panel.count)(self.store.read(cx), cx);
            let mut choice = ui::Choice::new(panel.heading.map_or_else(|| t(panel.title), |heading| heading(self.store.read(cx), cx)));
            choice.id = Some(id);
            if count > 0 {
                choice = choice.detail(count.to_string())
            }
            choice
        });
        let mut choices: Vec<_> = choices.collect();
        let fits = |choices: &[ui::Choice]| {
            let widths = choices.iter().enumerate().map(|(i, c)| c.width(i == selected, theme, w) + m.spacing[1]);
            widths.sum::<f32>() <= room
        };
        if !fits(&choices) {
            for (choice, panel) in choices.iter_mut().zip(&panels) {
                choice.icon = match panel.id {
                    "monitor" => Some(Glyph::Gauge),
                    "processes" => Some(Glyph::Article),
                    "system" => Some(Glyph::Info),
                    "commands" => Some(Glyph::Lightning),
                    _ => None,
                };
                choice.titled = choice.icon.is_none() || Some(panel.id) == st.active.as_deref();
            }
            if !fits(&choices) {
                choices.iter_mut().for_each(|choice| choice.titled = choice.icon.is_none())
            }
        }
        let tabs = ui::panel_tabs(("dock-tabs", d as usize), m.spacing[1], choices, selected, theme, |i, tab| {
            let panel = panels[i];
            let id = panel.id;
            tab.on_click(cx.listener(move |s, _, _, cx| s.edit(LayoutEdit::Activate { panel: id.into() }, cx)))
                .on_drag(self.drag(panel), lift(cx.weak_entity()))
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

#[derive(IntoElement)]
pub(crate) struct SidebarTop(pub Div);
impl RenderOnce for SidebarTop {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let row = self.0;
        let owner = crate::sheet::root(w, cx).and_then(|shell| shell.read(cx).dock().cloned());
        let Some(owner) = owner else { return row.into_any_element() };
        let dock = owner.read(cx);
        let theme = dock.store.read(cx).theme();
        let place = dock.panels.iter().find(|p| SIDEBARS.contains(&p.id)).and_then(|p| Some((p, dock.home(p.id)?)));
        let Some((panel, d)) = place else { return row.into_any_element() };
        let alone = state(&dock.layout, d).panels.len() == 1;
        let row = row.when(d != Leading && alone, |e| e.child(dock.controls[d as usize].clone()));
        div()
            .id("sidebar-top")
            .debug_selector(|| "sidebar-top".into())
            .on_drag(dock.drag(panel), lift(owner.downgrade()))
            .child(ui::menu(dock.moves(&owner, panel, d)).over("sidebar-move", row, theme))
            .into_any_element()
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
        let active = dock.active(d).unwrap();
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
        items.extend(dock.moves(&owner, active, d));
        let area = owner.clone();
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
                    .on_drag(dock.drag(active), lift(self.0.clone()))
                    .child(ui::menu(items).context(("move", d as usize), trigger, theme)),
            )
    }
}
