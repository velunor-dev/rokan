//! The page: the toolbar, the totals and the table, or what stands in its place. Records that were read once stay when they
//! cannot be read again; the failure is then a line below them.
use super::*;

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

pub(super) struct Page {
    pub store: Entity<Store>,
    pub scroll: base::VirtualListScrollHandle,
    pub selected: Option<String>,
    pub revealing: bool,
    pub host: Option<String>,
    pub hosts: gpui_kit::UniformListScrollHandle,
    pub preview: Option<(String, f32)>,
    pub focus: ui::list_nav::ListFocus,
    pub amounts: table::Amounts,
}

pub(super) fn view(store: Entity<Store>, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        cx.observe(&store.read(cx).features.costs.clone(), |_: &mut Page, _, cx| cx.notify()).detach();
        cx.subscribe(&store, |_: &mut Page, _, _: &crate::bridge::SettingsChanged, cx| cx.notify())
            .detach();
        Page {
            store,
            scroll: base::VirtualListScrollHandle::new(),
            selected: None,
            revealing: false,
            host: None,
            hosts: gpui_kit::UniformListScrollHandle::new(),
            preview: None,
            focus: ui::list_nav::ListFocus::new(cx),
            amounts: Default::default(),
        }
    })
    .into()
}

impl Page {
    fn empty(&self, cx: &Context<Self>) -> Option<Div> {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.costs.read(cx);
        let button = |id: &'static str, label, glyph, run: Run| {
            ui::button(t(label), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                .id(id)
                .icon(glyph)
                .on_click(move |_, w, cx| run(w, cx))
                .build(theme)
        };
        let state = |glyph, title: String, text: Option<String>, buttons: Vec<ui::ButtonFace>| {
            let detail = text.map(|text| (text.into(), m.editor_simple_width / 2.));
            div().flex_1().min_h_0().flex().items_center().justify_center().child(
                ui::empty_state(glyph, title, detail, theme)
                    .debug_selector(|| "costs-empty".into())
                    .child(div().flex().flex_wrap().justify_center().gap(px(m.spacing[1])).children(buttons)),
            )
        };
        if let Some(error) = f.snapshot.error.as_ref().filter(|_| !f.snapshot.loaded) {
            let (feature, model) = (s.features.costs.clone(), f.model.clone());
            let retry = move |_: &mut Window, cx: &mut App| {
                let model = model.clone();
                CostsStore::run(&feature, cx, async move {
                    model.reload().await;
                    Ok(())
                })
            };
            let retry = button("costs-retry", "ui-retry", Glyph::ArrowClockwise, Rc::new(retry));
            return Some(state(Some(Glyph::Warning), t("ui-costs-failed"), Some(error.clone()), vec![retry]));
        }
        Some(match f.snapshot.empty.clone()? {
            CostEmpty::First { title, text } => {
                let add = |id, label, kind, start: CostFormStart| {
                    let store = self.store.clone();
                    button(id, label, kind_icon(kind), Rc::new(move |w, cx| actions::open(&store, start.clone(), w, cx)))
                };
                let host = add(
                    "costs-first-host",
                    "ui-costs-first-host",
                    CostKind::Host,
                    CostFormStart::Host { connection: None },
                );
                let domain = add("costs-first-domain", "ui-costs-first-domain", CostKind::Domain, CostFormStart::Domains);
                state(Some(Glyph::CurrencyCircleDollar), title, Some(text), vec![host, domain])
            }
            CostEmpty::NoMatch { title } => {
                let model = f.model.clone();
                let clear = move |_: &mut Window, _: &mut App| model.clear_filter();
                state(None, title, None, vec![button("costs-clear", "ui-clear-filter", Glyph::X, Rc::new(clear))])
            }
            CostEmpty::Recorded { title } => state(None, title, None, vec![]),
        })
    }
}

impl Render for Page {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = crate::sheet::root(w, cx)
            .and_then(|r| r.read(cx).dock().map(|d| d.read(cx).center_width(w, cx)))
            .unwrap_or_else(|| crate::frame::inner_size(w).width.into());
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.costs.read(cx);
        let snap = &f.snapshot;
        let empty = self.empty(cx);
        let summed = snap.loaded && !snap.summary.is_empty() && snap.total > 0;
        let (loaded, unrecorded) = (snap.loaded, !snap.unrecorded.is_empty());
        let unread = snap.error.as_ref().filter(|_| loaded);
        let error = f.error.text().or(unread);
        let error = error.map(|error| {
            let error = ui::error_text("costs-error", error.clone(), theme);
            error.debug_selector(|| "costs-error".into()).p(px(m.spacing[1]))
        });
        if empty.is_some() || unrecorded || !loaded {
            self.selected = None
        }
        let page = div()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .text_size(px(m.body))
            .text_color(theme.color(Text))
            .child(self.toolbar(cx))
            .when(summed, |e| e.child(self.summary(cx)).child(self.note(cx)));
        let page = match empty {
            Some(empty) => page.child(empty),
            None if !loaded => page.child(div().flex_1()),
            None if unrecorded => page.child(self.unrecorded(cx)),
            None => page.child(self.table(width, w, cx)),
        };
        page.children(error)
    }
}
