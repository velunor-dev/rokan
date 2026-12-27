//! The table. The core shares the width among the columns; a window too narrow for the sidebar leaves out the summary as well,
//! whatever room is left then.
use super::*;
use gpui_kit::KeyDownEvent;
use rokan_app::plugins::page::{PluginTable, plugin_columns};

fn widths(theme: &Theme, w: &Window, cx: &App) -> Vec<f32> {
    let m = &theme.metrics;
    let window = f32::from(crate::frame::inner_size(w).width);
    let shell = crate::sheet::root(w, cx);
    let center = shell.and_then(|shell| shell.read(cx).dock().map(|dock| dock.read(cx).center_width(w, cx)));
    let mut widths = plugin_columns(PluginTable::List, &[], center.unwrap_or(window), m.scale);
    if widths[1] > 0. && window < m.center_min_width + m.dock_min {
        widths[4] += std::mem::take(&mut widths[1]) + m.spacing[1]
    }
    widths
}

impl page::Page {
    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let f = self.store.read(cx).features.plugins.read(cx);
        let (rows, model) = (&f.view.rows, f.model.clone());
        let ids: Vec<_> = rows.iter().map(|row| row.id.clone()).collect();
        let current = ids.iter().position(|id| Some(id) == f.view.selected.as_ref());
        if let Some(at) = ui::arrows(current, ids.len()).reveal(&self.scroll).focus(self.focus.row()).key(event, w, cx) {
            model.select(Some(ids[at].clone()))
        }
    }

    pub(super) fn table(&self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let s = self.store.read(cx);
        let theme = s.theme();
        let widths = widths(theme, w, cx);
        let view = &s.features.plugins.read(cx).view;
        let titles = [
            "plugin-view-name",
            "plugin-view-summary",
            "ui-plugins-place",
            "plugin-view-source",
            "plugin-view-status",
        ];
        let shown = titles.iter().zip(&widths).filter(|(_, width)| **width > 0.);
        let head = ui::panel_table_row(true, false, theme).flex_none().children(shown.map(|(title, width)| {
            let title = *title;
            div().debug_selector(move || title.into()).flex_none().w(px(*width)).truncate().child(t(title))
        }));
        let rows = view.rows.iter().map(|row| self.row(row, view.selected.as_ref() == Some(&row.id), &widths, cx));
        let area = div().debug_selector(|| "plugins-list".into()).children(rows).children(self.catalog(cx));
        let list = ui::list_nav::roving(
            ui::scroll("plugins-rows", area, ui::ScrollAxis::Vertical).handle(&self.scroll),
            &self.focus,
            view.rows.iter().any(|row| view.selected.as_ref() == Some(&row.id)),
            ui::RowKind::Table,
            t("ui-nav-plugins"),
        )
        .flex_1()
        .min_h_0()
        .on_key_down(cx.listener(Self::key));
        div().flex_1().min_h_0().flex().flex_col().child(head).child(list)
    }

    fn row(&self, row: &PluginEntry, active: bool, widths: &[f32], cx: &Context<Self>) -> impl IntoElement + use<> {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.plugins.read(cx);
        let cell = |i: usize| div().flex().items_center().flex_none().w(px(widths[i])).gap(px(m.spacing[1]));
        let text = |id: &'static str, text: &String, ink| ui::clipped(id, text.clone(), theme).min_w_0().text_color(theme.color(ink));
        let ink = if row.busy || row.dot == ManageDot::Offline { TextTertiary } else { Text };
        let noted = if row.dot == ManageDot::Alert {
            ui::Status::Alert.text()
        } else {
            TextTertiary
        };
        let spoken = [&row.name, &row.place, &row.source, &row.status].into_iter().chain(&row.note);
        let spoken = spoken.map(String::as_str).collect::<Vec<_>>().join(" · ");
        let (model, id) = (f.model.clone(), row.id.clone());
        let trigger = ui::control("plugin", spoken, theme)
            .size_full()
            .justify_start()
            .px(px(m.spacing[2]))
            .gap(px(m.spacing[1]))
            .child(
                cell(0)
                    .child(mark(f.icons.get(&row.id), px(m.icon), theme.color(Icon)))
                    .child(text("name", &row.name, Text)),
            )
            .when(widths[1] > 0., |e| e.child(cell(1).child(text("summary", &row.summary, TextTertiary))))
            .child(cell(2).child(text("place", &row.place, TextTertiary)))
            .child(cell(3).child(text("source", &row.source, TextTertiary)))
            .child(
                cell(4)
                    .child(dot(row.dot, row.busy, theme))
                    .child(text("text", &row.status, ink).flex_none().max_w_full())
                    .children(row.note.as_ref().map(|note| text("note", note, noted))),
            )
            .on_click(move |_, _, _| model.select(Some(id.clone())));
        let trigger = ui::list_nav::rove(ui::row_semantics(trigger, active, ui::RowKind::Table), active, &self.focus);
        let id = SharedString::from(format!("plugin-row-{}", row.id));
        let button = row.button.as_ref().map(|shown| {
            let button = button(&f.model, &row.id, None, shown, ui::ControlSize::Compact)
                .id("plugins-action")
                .build(theme);
            let cell = div().absolute().top_0().right_0().h_full().flex().items_center().pr(px(m.spacing[1]));
            cell.child(button.description(row.name.clone()))
        });
        div()
            .id(id.clone())
            .debug_selector(move || id.to_string())
            .relative()
            .flex_none()
            .w_full()
            .h(px(m.h32))
            .map(|line| ui::row_rule(line, theme))
            .map(|line| ui::fill(line, active, ui::RowKind::Table, theme))
            .child(trigger)
            .children(button)
    }
}
