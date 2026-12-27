//! The search and the filters of the page, and the narrow strip of icons that stands for them when the sidebar has no room. Its
//! search opens the sidebar and puts the cursor in the field.
use super::*;
use base::input::InputState;

struct Filter {
    store: Entity<Store>,
    compact: bool,
    input: Option<Entity<InputState>>,
}

pub(super) fn view(store: Entity<Store>, compact: bool, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        cx.observe(&store.read(cx).features.plugins.clone(), |_: &mut Filter, _, cx| cx.notify())
            .detach();
        Filter { store, compact, input: None }
    })
    .into()
}

type Entry = (PluginFilter, &'static str, &'static str, Glyph, fn(&PluginCounts) -> u32);
const ENTRIES: [Entry; 5] = [
    (PluginFilter::All, "plugins-filter-all", "ui-manage-all", Glyph::ListBullets, |c| c.all),
    (
        PluginFilter::Installed,
        "plugins-filter-installed",
        "plugin-list-installed",
        Glyph::Puzzle,
        |c| c.installed,
    ),
    (
        PluginFilter::Updates,
        "plugins-filter-updates",
        "plugin-list-update",
        Glyph::ArrowClockwise,
        |c| c.updates,
    ),
    (PluginFilter::Hosts, "plugins-filter-hosts", "plugin-home-host", Glyph::HardDrives, |c| c.hosts),
    (PluginFilter::Local, "plugins-filter-local", "plugin-home-local", Glyph::TerminalWindow, |c| {
        c.local
    }),
];

impl Filter {
    fn field(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(input) = &self.input {
            return input.clone();
        }
        let feature = self.store.read(cx).features.plugins.clone();
        let label = t("ui-plugins-search");
        let input = ui::input_state(label.clone(), label, false, w, cx);
        ui::fill_input(&input, feature.read(cx).view.query.clone(), w, cx);
        let model = feature.read(cx).model.clone();
        let mut last = ui::input_value(&input, cx);
        cx.observe(&input, move |_, input, cx| {
            let typed = ui::input_value(&input, cx);
            if !input.read(cx).is_composing() && typed != last {
                last = typed;
                model.set_query(last.to_string())
            }
        })
        .detach();
        cx.observe_in(&feature, w, |s, feature, w, cx| {
            let query = &feature.read(cx).view.query;
            if let Some(input) = &s.input
                && !input.read(cx).is_composing()
                && ui::input_value(input, cx).as_ref() != query
            {
                let query = query.clone();
                ui::fill_input(input, query, w, cx)
            }
        })
        .detach();
        self.input = Some(input.clone());
        input
    }

    fn strip(&self, cx: &Context<Self>) -> Div {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.plugins.read(cx);
        let entry = |id: &'static str, label: String, glyph, selected| {
            let row = ui::control(id, label.clone(), theme)
                .debug_selector(move || id.into())
                .selected(selected)
                .w(px(36.))
                .h(px(32.))
                .rounded(px(m.radius));
            let ink = theme.color(if selected { TextEmphasis } else { TextSecondary });
            let row = ui::selectable(row, selected, ui::RowKind::Nav, theme).child(crate::icons::icon(glyph, px(m.icon), ink));
            ui::with_help(row, label, theme)
        };
        let feature = s.features.plugins.clone();
        let search = entry("plugins-search", t("ui-plugins-search"), Glyph::MagnifyingGlass, false).on_click(move |_, w, cx| {
            let Some(dock) = crate::sheet::root(w, cx).and_then(|shell| shell.read(cx).dock().cloned()) else {
                return;
            };
            dock.update(cx, |dock, cx| dock.toggle(Dock::Leading, w, cx));
            feature.update(cx, |s, cx| {
                s.searching = true;
                cx.notify()
            })
        });
        let line = div().w(px(m.h28)).h(px(m.separator)).my(px(m.spacing[0])).bg(theme.color(Separator));
        let filters = ENTRIES.iter().map(|(filter, id, title, glyph, count)| {
            let (model, filter) = (f.model.clone(), *filter);
            entry(id, format!("{} · {}", t(title), count(&f.view.counts)), *glyph, f.view.filter == filter).on_click(move |_, _, _| model.set_filter(filter))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(m.spacing[1]))
            .child(search)
            .child(line)
            .child(div().flex().flex_col().gap(px(2.)).children(filters))
    }
}

impl Render for Filter {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.compact {
            return self.strip(cx);
        }
        let input = self.field(w, cx);
        let feature = self.store.read(cx).features.plugins.clone();
        if feature.read(cx).searching {
            feature.update(cx, |s, _| s.searching = false);
            input.update(cx, |input, cx| input.focus(w, cx))
        }
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let f = feature.read(cx);
        let mut list = ui::scroll("plugins-filters", div().flex_1(), ui::ScrollAxis::Vertical).edge_fade(Background, theme);
        for (filter, id, title, glyph, count) in &ENTRIES {
            if *filter == PluginFilter::Hosts {
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .pl(px(m.spacing[2]))
                        .h(px(m.h40))
                        .map(ui::heading(theme))
                        .child(t("ui-plugins-place")),
                )
            }
            let (model, filter, id) = (f.model.clone(), *filter, *id);
            let glyph = crate::icons::icon(*glyph, px(m.icon_small), theme.color(Icon));
            let count = Some(count(&f.view.counts).to_string().into());
            let row = ui::sidebar_row(id, t(title), glyph, count, filter == f.view.filter, theme);
            list = list.child(row.debug_selector(move || id.into()).on_click(move |_, _, _| model.set_filter(filter)))
        }
        ui::sidebar(ui::sidebar_filter(&input, theme).build(), theme).child(list)
    }
}
