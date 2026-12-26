//! Mirrors ContainerSidebar in ContainersPage.swift.
use super::*;
use rokan_app::text::TextQuery;
pub struct Sidebar {
    root: Entity<Store>,
    filter: Option<Entity<InputState>>,
    expanded: bool,
}
impl Sidebar {
    pub fn new(root: Entity<Store>) -> Self {
        Self {
            root,
            filter: None,
            expanded: true,
        }
    }
}
impl Render for Sidebar {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = self.filter.get_or_insert_with(|| {
            let i = ui::input_state(t("ui-sidebar-filter"), t("ui-sidebar-filter"), false, w, cx);
            cx.subscribe(&i, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify()
                }
            })
            .detach();
            i
        });
        let query = TextQuery::new(&ui::input_value(input, cx));
        let fold = ui::motion::expansion("sidebar-projects", self.expanded, self.root.read(cx).theme().motion, w, cx);
        let s = self.root.read(cx);
        let c = s.features.containers.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let count = |n: usize| {
            div()
                .font_features(ui::numeric())
                .text_size(px(m.caption))
                .text_color(theme.color(TextTertiary))
                .child(n.to_string())
        };
        let mut targets = s.core().hosts().command_targets();
        if !c.sample_hosts.is_empty() {
            targets.retain(|h| c.sample_hosts.contains_key(&h.id));
            targets.sort_by(|a, b| a.id.cmp(&b.id))
        }
        let mut list = ui::scroll("container-sidebar", div().flex_1().min_h_0(), ui::ScrollAxis::Vertical)
            .edge_fade(Background, theme)
            .child(
                div()
                    .flex()
                    .items_center()
                    .mt(px(m.spacing[3]))
                    .h(px(m.h28))
                    .px(px(m.spacing[2]))
                    .map(ui::heading(theme))
                    .child(t("ui-panel-hosts")),
            );
        for h in targets {
            let name = c.sample_hosts.get(&h.id).cloned().unwrap_or(h.name);
            if !query.matches(&name) && !query.matches(&h.address) {
                continue;
            }
            let current = h.id == c.snapshot.connection;
            let online = h.connected || current && c.snapshot.status == ContainerStatus::Ready;
            let model = c.model.clone();
            let retry = c.snapshot.status == ContainerStatus::ConnectionFailed;
            list = list.child(
                ui::selectable(ui::control(h.id.clone(), name.clone(), theme), current, ui::RowKind::Nav, theme)
                    .w_full()
                    .h(px(m.h28))
                    .gap(px(m.spacing[2]))
                    .px(px(m.spacing[2]))
                    .child(ui::status_dot("status", if online { ui::Status::Ok } else { ui::Status::Offline }, theme))
                    .child(div().flex_1().truncate().child(name))
                    .when(current, |e| e.child(count(c.containers.len())))
                    .on_click(move |_, _, _| {
                        if !current || retry {
                            model.watch_target(h.id.clone(), None, true)
                        }
                    }),
            )
        }
        list = list.child(
            ui::control("container-projects", t("ui-container-projects"), theme)
                .justify_start()
                .mt(px(m.spacing[5]))
                .mb(px(m.spacing[1]))
                .w_full()
                .h(px(m.h28))
                .px(px(m.spacing[2]))
                .map(ui::heading(theme))
                .aria_expanded(self.expanded)
                .child(t("ui-container-projects"))
                .when(!self.expanded, |e| e.child(icon(Glyph::CaretRight, px(m.icon_small), theme.color(Icon))))
                .on_click(cx.listener(|s, _, _, cx| {
                    s.expanded = !s.expanded;
                    cx.notify()
                })),
        );
        if fold.shown() {
            let mut projects = div().opacity(fold.progress);
            if c.snapshot.compose.is_none() && c.snapshot.status == ContainerStatus::Ready {
                projects = projects.child(t("containers-no-compose"))
            }
            for p in &c.snapshot.projects {
                let rows = c
                    .containers
                    .iter()
                    .filter(|(_, r)| matches!(r,ResourceRow::Container(v) if v.project.as_ref()==Some(&p.name)));
                let first = rows.clone().next().map(|r| r.0.clone());
                let model = c.model.clone();
                let conn = c.snapshot.connection.clone();
                let trigger = ui::control("project", p.name.clone(), theme)
                    .w_full()
                    .h(px(m.h28))
                    .px(px(m.spacing[2]))
                    .gap(px(m.spacing[1]))
                    .child(icon(Glyph::Stack, px(m.icon_small), theme.color(Icon)))
                    .child(div().flex_1().truncate().child(p.name.clone()))
                    .child(count(rows.count()))
                    .on_click(move |_, _, _| {
                        if let Some(id) = &first {
                            model.show(conn.clone(), id.clone())
                        }
                    });
                projects = projects.child(ui::menu(table::project(c, &p.name)).context(p.name.clone(), trigger, theme))
            }
            list = list.child(fold.body("projects", projects))
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::panel_header(theme).h(px(m.h44)).pr(px(m.h32)).child(ui::text_input(input, theme).filled()))
            .child(list)
    }
}
