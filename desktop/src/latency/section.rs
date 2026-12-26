//! The targets of the host of the monitor panel. The panel draws the heading and mounts this body only while it shows.
//! A target that closes keeps its last detail until it has folded, since the core knows only the open one.
//! The rows scroll with the panel, which lends its handle: a row keeps its place in the content of the panel, so the
//! arrows can bring it into view. Without targets the button that would bring them takes the place of the row, and with
//! it the focus.
use super::{chart::*, *};
use gpui_kit::{KeyDownEvent, Pixels, ScrollHandle, point};
use std::cell::RefCell;

const COLUMNS: [f32; 3] = [56., 44., 52.];

struct Open {
    detail: LatencyDetail,
    chart: Entity<Chart>,
}

pub(crate) struct Section {
    store: Entity<Store>,
    latency: Arc<Latency>,
    connection: String,
    pub(crate) shown: LatencyPanel,
    sparks: Vec<ui::chart::Trace>,
    open: Vec<Open>,
    pub(super) tip: bool,
    row: usize,
    focus: ListFocus,
    scroll: ScrollHandle,
    places: Rc<RefCell<Vec<Pixels>>>,
}

impl Section {
    pub fn new(store: Entity<Store>, scroll: ScrollHandle, cx: &mut Context<Self>) -> Self {
        let latency = store.read(cx).core().latency();
        let pulse = store.read(cx).pulse(ModelId::Latency).clone();
        cx.observe(&pulse, |s, _, cx| s.refresh(cx)).detach();
        Self {
            store,
            latency,
            connection: String::new(),
            shown: LatencyPanel::default(),
            sparks: vec![],
            open: vec![],
            tip: false,
            row: 0,
            focus: ListFocus::new(cx),
            scroll,
            places: Rc::default(),
        }
    }

    pub fn follow(&mut self, connection: &str, cx: &mut Context<Self>) {
        if self.connection != connection {
            self.connection = connection.into();
            self.open.clear();
            self.row = 0;
            self.refresh(cx)
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let shown = self.latency.panel(self.connection.clone());
        if self.shown == shown {
            return;
        }
        self.sparks = shown
            .rows
            .iter()
            .map(|row| {
                let old = self.shown.rows.iter().position(|old| old.id == row.id && old.spark == row.spark);
                old.map_or_else(|| ui::chart::Trace::spark(&row.spark), |i| self.sparks[i].clone())
            })
            .collect();
        if let Some(detail) = &shown.expanded {
            let at = self.open.iter().position(|open| open.detail.id == detail.id).unwrap_or_else(|| {
                let store = self.store.clone();
                let read: Read = |latency, spot, point| Latency::hover(latency, spot.from.clone(), point);
                self.open.push(Open {
                    detail: detail.clone(),
                    chart: cx.new(|cx| Chart::new(store, Panel, read, cx)),
                });
                self.open.len() - 1
            });
            let open = &mut self.open[at];
            open.detail = detail.clone();
            let name = shown.rows.iter().find(|row| row.id == detail.id).map(|row| row.name.clone());
            let spot = Spot {
                from: self.connection.clone(),
                name: name.unwrap_or_default(),
            };
            open.chart.update(cx, |chart, cx| chart.show(spot, &detail.chart, cx))
        }
        self.open.retain(|open| shown.rows.iter().any(|row| row.id == open.detail.id));
        self.row = self.row.min(shown.rows.len().saturating_sub(1));
        self.shown = shown;
        cx.notify()
    }

    pub(super) fn chart(&self) -> Option<Entity<Chart>> {
        self.open.last().map(|open| open.chart.clone())
    }

    fn toggle(&mut self, id: u32, cx: &mut Context<Self>) {
        let open = self.shown.expanded.as_ref().is_some_and(|detail| detail.id == id);
        self.latency.expand(self.connection.clone(), (!open).then_some(id));
        self.refresh(cx)
    }

    fn reveal(&self, row: usize, height: f32) {
        let (view, mut offset) = (self.scroll.bounds(), self.scroll.offset());
        let top = self.places.borrow()[row];
        offset.y = offset.y.min(view.bottom() - top - px(height)).max(view.top() - top);
        self.scroll.set_offset(point(offset.x, offset.y))
    }

    pub fn height(&self, theme: &Theme) -> f32 {
        let m = &theme.metrics;
        let detail = self.shown.expanded.as_ref().map_or(0., |_| Self::detail_height(theme));
        m.h56 + self.shown.rows.len() as f32 * m.h24 + detail
    }

    fn detail_height(theme: &Theme) -> f32 {
        let m = &theme.metrics;
        m.spacing[6] + m.chart_height + m.h56
    }

    pub fn add(&self, theme: &Theme) -> impl IntoElement + use<> {
        let shown = &self.shown;
        let (store, connection) = (self.store.clone(), self.connection.clone());
        let button = ui::icon_button(shown.add.clone(), Glyph::Plus, ui::IconButtonSize::Inline)
            .id("latency-add")
            .disabled(!shown.can_add)
            .on_click(move |_, w, cx| form::open(&store, &connection, LatencyFormTarget::New, w, cx))
            .build(theme);
        match &shown.add_hint {
            Some(hint) if self.tip => div().relative().child(button).child(ui::pinned(hint.clone(), theme)).into_any_element(),
            Some(hint) => ui::tooltip("latency-full", hint.clone(), button, theme).into_any_element(),
            None => button.into_any_element(),
        }
    }

    fn line(&self, i: usize, open: bool, theme: &Theme, cx: &Context<Self>) -> impl IntoElement + use<> {
        let m = &theme.metrics;
        let row = &self.shown.rows[i];
        let id = row.id;
        let cell = |i: usize| div().flex_none().w(px(COLUMNS[i] * m.scale)).truncate().text_right();
        let loss = row.loss.as_ref();
        let lost = loss.map(|loss| format!("{} {}", self.shown.columns.loss, loss.text)).unwrap_or_default();
        let label = spoken([&row.name, &lost, &row.delay.text].map(|part| part as &str));
        let button = ui::control(("latency-row", id), label, theme).aria_expanded(open);
        let button = ui::hover_fill(button, theme.color(HoverRow), None, theme)
            .debug_selector(move || format!("latency-row-{i}"))
            .w_full()
            .h(px(m.h24))
            .px(px(m.spacing[3]))
            .gap(px(m.spacing[1]))
            .text_size(px(m.caption))
            .font_features(ui::numeric())
            .child(ui::caret(open, m.icon_small, theme.color(TextTertiary), theme))
            .child(
                ui::clipped("name", row.name.clone(), theme)
                    .flex_1()
                    .min_w_0()
                    .ml(px(-m.spacing[0]))
                    .text_color(theme.color(if open { TextEmphasis } else { Text }))
                    .when(open, |e| e.font_weight(ui::SEMIBOLD)),
            )
            .child(
                cell(0)
                    .debug_selector(move || format!("latency-spark-{i}"))
                    .h(px(m.spacing[3]))
                    .child(self.sparks[i].draw(None, Panel, theme)),
            )
            .child(cell(1).children(loss.map(|loss| div().text_color(theme.color(ui::chart::tone(loss.tone, TextEmphasis))).child(loss.text.clone()))))
            .child(
                cell(2)
                    .text_color(theme.color(ui::chart::tone(row.delay.tone, TextEmphasis)))
                    .child(row.delay.text.clone()),
            )
            .on_click(cx.listener(move |s, _, _, cx| {
                s.row = i;
                s.toggle(id, cx)
            }));
        ui::list_nav::rove(button, i == self.row, &self.focus)
    }

    fn detail(&self, open: &Open, theme: &Theme) -> Div {
        let m = &theme.metrics;
        let detail = &open.detail;
        let id = detail.id;
        let (latency, connection) = (self.latency.clone(), self.connection.clone());
        let ranges: Vec<_> = detail.ranges.iter().map(|choice| choice.range).collect();
        let entry = detail.route.clone();
        let action = |id: &'static str, label: String, glyph| ui::icon_button(label, glyph, ui::IconButtonSize::Inline).id(id);
        let (edit, delete) = ((self.store.clone(), connection.clone()), (latency.clone(), connection.clone()));
        div()
            .pb(px(m.spacing[0]))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(m.spacing[6]))
                    .pl(px(m.spacing[3]))
                    .pr(px(m.spacing[1]))
                    .child(
                        ui::scroll("latency-ranges", div().flex_1().min_w_0(), ui::ScrollAxis::Horizontal).bare().child(
                            div().flex().child(
                                ui::seg_control(
                                    "latency-range",
                                    detail.ranges.iter().map(|choice| ui::Choice::new(choice.text.clone())).collect(),
                                    ranges.iter().position(|range| *range == detail.range).unwrap_or_default(),
                                    ControlSize::Compact,
                                    theme,
                                    move |i, _, _| latency.set_range(connection.clone(), ranges[*i]),
                                )
                                .debug_selector(|| "latency-range".into())
                                .flex_none(),
                            ),
                        ),
                    )
                    .when(detail.loading, |e| e.child(ui::spinner(theme)))
                    .child(
                        action("latency-route", t("ui-route-open"), Glyph::Path)
                            .on_click(move |_, w, cx| w.dispatch_action(Box::new(OpenRoute { entry: entry.clone() }), cx))
                            .build(theme),
                    )
                    .child(
                        action("latency-edit", t("ui-latency-edit"), Glyph::PencilSimple)
                            .on_click(move |_, w, cx| form::open(&edit.0, &edit.1, LatencyFormTarget::Edit { id }, w, cx))
                            .build(theme),
                    )
                    .child(
                        action("latency-delete", t("ui-fw-delete"), Glyph::Trash)
                            .on_click(move |_, w, cx| form::delete(&delete.0, &delete.1, id, w, cx))
                            .build(theme),
                    ),
            )
            .child(open.chart.clone())
            .child(facts(detail, m.spacing[3], theme))
    }

    fn vacant(&self, text: &str, action: Option<impl IntoElement>, theme: &Theme) -> Div {
        let m = &theme.metrics;
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(m.spacing[1]))
            .px(px(m.spacing[3]))
            .pb(px(m.spacing[2]))
            .text_size(px(m.caption))
            .text_color(theme.color(TextSecondary))
            .child(text.to_owned())
            .children(action)
    }
}

impl Render for Section {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (latency, connection) = (self.latency.clone(), self.connection.clone());
        hold(
            format!("latency-claim-{connection}"),
            move |on| {
                if on {
                    latency.claim(connection.clone())
                } else {
                    latency.release(connection.clone())
                }
            },
            w,
            cx,
        );
        let store = self.store.clone();
        let motion = store.read(cx).theme().motion;
        let current = self.shown.expanded.as_ref().map(|detail| detail.id);
        let folds: Vec<_> = self
            .shown
            .rows
            .iter()
            .map(|row| ui::motion::expansion(("latency-open", row.id), current == Some(row.id), motion, w, cx))
            .collect();
        let rows = &self.shown.rows;
        self.open.retain(|open| {
            rows.iter()
                .zip(&folds)
                .any(|(row, fold)| row.id == open.detail.id && (fold.shown() || current == Some(row.id)))
        });
        let theme = store.read(cx).theme();
        let m = &theme.metrics;
        let shown = &self.shown;
        let columns = &shown.columns;
        let body = div().debug_selector(|| "latency-section".into()).w_full();
        let list = |rows: Div, carried| {
            ui::list_nav::roving(
                rows.id("latency-rows").flex().flex_col(),
                &self.focus,
                carried,
                ui::RowKind::Nav,
                columns.target.clone(),
            )
        };
        if let Some(missing) = &shown.missing {
            let button = repair(&self.latency, &self.connection, "", missing, theme).map(|button| button.rove(true, &self.focus));
            return body.child(
                list(div(), button.is_some()).child(
                    self.vacant(&missing.text, button, theme)
                        .when(missing.installing, |e| e.child(ui::spinner(theme)))
                        .children(missing.failure.clone().map(|text| ui::error_text_small("latency-failure", text, theme))),
                ),
            );
        }
        if let Some(text) = &shown.empty {
            let (store, connection) = (self.store.clone(), self.connection.clone());
            let button = ui::button(shown.add.clone(), ButtonKind::Secondary, ControlSize::Compact)
                .id("latency-first")
                .icon(Glyph::Plus)
                .on_click(move |_, w, cx| form::open(&store, &connection, LatencyFormTarget::New, w, cx))
                .build(theme)
                .rove(true, &self.focus);
            return body.child(list(div(), true).child(self.vacant(text, Some(button), theme)));
        }
        let body = body.children(shown.error.clone().map(|text| {
            div()
                .px(px(m.spacing[3]))
                .pb(px(m.spacing[0]))
                .child(ui::error_text_small("latency-error", text, theme))
        }));
        if shown.loading {
            return body.child(list(div(), false).child(div().px(px(m.spacing[3])).pb(px(m.spacing[2])).child(ui::spinner(theme))));
        }
        let head = |i: usize, text: &str| div().flex_none().w(px(COLUMNS[i] * m.scale)).text_right().child(text.to_owned());
        let header = div()
            .flex()
            .items_center()
            .h(px(22. * m.scale))
            .px(px(m.spacing[3]))
            .gap(px(m.spacing[1]))
            .text_size(px(m.count))
            .text_color(theme.color(TextTertiary))
            .child(div().flex_1().min_w_0().truncate().child(columns.target.clone()))
            .child(head(0, &columns.hour).whitespace_nowrap())
            .child(head(1, &columns.loss))
            .child(head(2, &columns.delay));
        let (current, len, height) = (Some(self.row), shown.rows.len(), m.h24);
        let (scroll, places) = (self.scroll.clone(), self.places.clone());
        let rows = div().on_children_prepainted(move |bounds, _, _| {
            let top = scroll.offset().y;
            *places.borrow_mut() = bounds.iter().map(|row| row.top() - top).collect()
        });
        let list = list(rows, len > 0)
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                if s.focus.owns(w)
                    && let Some(next) = ui::list_nav::arrows(current, len)
                        .reveal(&|row| s.reveal(row, height))
                        .focus(s.focus.row())
                        .key(e, w, cx)
                {
                    s.row = next;
                    cx.notify()
                }
            }))
            .children(folds.into_iter().enumerate().map(|(i, fold)| {
                let id = self.shown.rows[i].id;
                let open = self.open.iter().find(|open| open.detail.id == id);
                div()
                    .child(self.line(i, shown.expanded.as_ref().is_some_and(|detail| detail.id == id), theme, cx))
                    .children(open.map(|open| fold.reveal(("latency-body", id), self.detail(open, theme), Self::detail_height(theme))))
            }));
        body.child(header).child(list)
    }
}
