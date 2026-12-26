//! The hosts of the overview against each other: a row for a start, a column for an end. Only the cells in view exist.
//! The names lie over the cells and follow the scroll offset on one axis each, so they stay in place on the other.
//! They cover the cells for the pointer, and with them the list, so a click on a name moves the focus itself.
//! One cell or name holds the focus, and the arrows move it past the cells of a host with itself. In a row without
//! cells it is the button that would bring them, or the name when there is none. New data keeps the focus on its hosts.
//! The widths are those of the board of the matrix (NAME, CELL) times the scale.
//! The card stands at a cell and shows one of its two directions. It belongs to a place on the screen: scrolling closes
//! it, as does the end of its cell. Closing tells the core, which reads the history of the direction until then.
use super::{chart::*, *};
use gpui_kit::{Anchor, AnyElement, ClickEvent, KeyDownEvent, Pixels, Point, ScrollHandle, SharedString, Size, base, container_query};

const NAME: f32 = 176.;
const CELL: f32 = 120.;
const CARD: f32 = 320.;

struct Card {
    from: String,
    to: String,
    way: (String, String),
    open: bool,
    at: Point<Pixels>,
    shown: Option<LatencyCellDetail>,
}

pub(crate) struct Matrix {
    store: Entity<Store>,
    latency: Arc<Latency>,
    pub(super) shown: Rc<LatencyMatrix>,
    connect: Vec<Option<&'static str>>,
    stale: bool,
    pub(super) at: (usize, usize),
    pub(super) hover: Option<(usize, usize)>,
    card: Option<Card>,
    chart: Entity<Chart>,
    focus: ListFocus,
    pub(super) scroll: ScrollHandle,
}

impl Matrix {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let latency = store.read(cx).core().latency();
        let pulse = store.read(cx).pulse(ModelId::Latency).clone();
        let renew = |s: &mut Self, cx: &mut Context<Self>| {
            s.stale = true;
            cx.notify()
        };
        cx.observe(&pulse, move |s, _, cx| renew(s, cx)).detach();
        cx.observe(&store, move |s, _, cx| renew(s, cx)).detach();
        let read: Read = |latency, _, point| latency.hover_cell(point);
        Self {
            chart: cx.new(|cx| Chart::new(store.clone(), PanelRaised, read, cx)),
            store,
            latency,
            shown: Rc::default(),
            connect: vec![],
            stale: true,
            at: (0, 0),
            hover: None,
            card: None,
            focus: ListFocus::new(cx),
            scroll: ScrollHandle::new(),
        }
    }

    pub fn focus(&self) -> &gpui_kit::FocusHandle {
        self.focus.row()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.stale = false;
        let store = self.store.read(cx);
        let hosts = store.core().hosts();
        if let Some(ids) = hosts.visible_ids(store.hosts().revision) {
            let shown = self.latency.matrix(ids);
            let status = |row: &LatencyMatrixRow| {
                let host = hosts.row(row.connection.clone()).filter(|_| !row.connected)?;
                Some(crate::overview::cells::connection(&host.status))
            };
            self.connect = shown.rows.iter().map(status).collect();
            self.follow(shown)
        }
        let Some(card) = self.card.as_mut().filter(|card| card.open) else { return };
        let row = self.shown.rows.iter().find(|row| row.connection == card.from);
        let mut cells = row.into_iter().flat_map(|row| row.cells.iter().zip(&self.shown.columns));
        let stands = cells.any(|(cell, column)| column.connection == card.to && cell.state == LatencyCellState::Target);
        let (from, to) = card.way.clone();
        card.shown = stands.then(|| self.latency.cell(from, to)).flatten();
        let Some(shown) = &card.shown else { return self.close(cx) };
        if let Some(detail) = &shown.detail {
            let way = shown.ways.iter().find(|way| way.chosen);
            let spot = Spot {
                from: card.way.0.clone(),
                name: way.map(|way| way.text.clone()).unwrap_or_default(),
            };
            self.chart.update(cx, |chart, cx| chart.show(spot, &detail.chart, cx))
        }
    }

    fn follow(&mut self, shown: LatencyMatrix) {
        let at = self.column();
        let old = std::mem::replace(&mut self.shown, shown.into());
        let new = &self.shown;
        let host = |j: usize| Some(&old.columns.get(j)?.connection);
        let start = old.rows.get(self.at.0).map(|row| &row.connection);
        let row = new.rows.iter().position(|row| Some(&row.connection) == start);
        let end = at.checked_sub(1).and_then(host);
        let column = new
            .columns
            .iter()
            .position(|column| Some(&column.connection) == end)
            .map_or(0, |column| column + 1);
        let hover = self.hover.filter(|&(i, j)| {
            let start = |shown: &LatencyMatrix| shown.rows.get(i).map(|row| (row.connection.clone(), row.missing.is_none()));
            start(&old) == start(new) && host(j) == new.columns.get(j).map(|column| &column.connection)
        });
        self.at.0 = row.unwrap_or(self.at.0.min(new.rows.len().saturating_sub(1)));
        self.hover = hover;
        if self.column() != column {
            self.at.1 = column
        }
    }

    pub(super) fn show(&mut self, from: String, to: String, cx: &mut Context<Self>) {
        self.card = Some(Card {
            way: (from.clone(), to.clone()),
            from,
            to,
            open: true,
            at: self.scroll.offset(),
            shown: None,
        });
        self.stale = true;
        cx.notify()
    }

    fn choose(&mut self, from: String, to: String, cx: &mut Context<Self>) {
        if let Some(card) = &mut self.card {
            card.way = (from, to)
        }
        self.stale = true;
        cx.notify()
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(card) = self.card.as_mut().filter(|card| card.open) {
            card.open = false;
            self.latency.close_cell();
            cx.notify()
        }
    }

    fn add(&mut self, from: &str, to: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
        form::open(&self.store, from, LatencyFormTarget::Host { connection: to.into() }, w, cx)
    }

    pub(super) fn column(&self) -> usize {
        let cells = self.shown.rows.get(self.at.0).map_or(&[][..], |row| &row.cells);
        match cells.get(self.at.1.wrapping_sub(1)) {
            Some(cell) if cell.state == LatencyCellState::Own => self.at.1 - 1,
            Some(_) => self.at.1,
            None => 0,
        }
    }

    fn acts(&self, i: usize) -> bool {
        let row = &self.shown.rows[i];
        row.missing.as_ref().is_some_and(|missing| match self.connect[i] {
            None => row.connected && missing.action.is_some() && !missing.installing,
            Some(_) => true,
        })
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.owns(w) || self.shown.rows.is_empty() {
            return;
        }
        let (row, column) = (self.at.0, self.column());
        if let Some(next) = ui::arrows(Some(row), self.shown.rows.len()).focus(self.focus.row()).key(e, w, cx) {
            self.at.0 = next
        } else {
            let cells = &self.shown.rows[row].cells;
            let free = |column: &usize| *column == 0 || cells[*column - 1].state != LatencyCellState::Own;
            let next = match e.keystroke.key.as_str() {
                _ if e.keystroke.modifiers.modified() => None,
                "left" => (0..column).rev().find(free),
                "right" => (column + 1..=cells.len()).find(free),
                _ => None,
            };
            let Some(next) = next else { return };
            cx.stop_propagation();
            self.at.1 = next;
            self.focus.row().focus(w, cx)
        }
        self.reveal(cx);
        cx.notify()
    }

    fn reveal(&self, cx: &App) {
        let m = &self.store.read(cx).theme().metrics;
        let (view, mut offset) = (self.scroll.bounds().size, self.scroll.offset());
        let (name, cell) = (px(NAME * m.scale), px(CELL * m.scale));
        let bring =
            |offset: &mut Pixels, start: Pixels, length: Pixels, fixed: Pixels, room: Pixels| *offset = (*offset).min(room - start - length).max(fixed - start);
        let row = px(m.h44) * self.at.0 as f32 + px(m.h28);
        bring(&mut offset.y, row, px(m.h44), px(m.h28), view.height);
        if let Some(column) = self.column().checked_sub(1) {
            bring(&mut offset.x, name + cell * column as f32, cell, name, view.width)
        }
        self.scroll.set_offset(offset)
    }

    fn name(&self, i: usize, theme: &Theme, cx: &Context<Self>) -> impl IntoElement + use<> {
        let m = &theme.metrics;
        let row = &self.shown.rows[i];
        let selected = self.selected(i, cx);
        let id = row.connection.clone();
        let button = ui::control(("latency-start", i), row.name.clone(), theme)
            .debug_selector(move || format!("latency-start-{i}"))
            .size_full()
            .justify_start()
            .pl(px(m.spacing[2]))
            .pr(px(m.spacing[1]));
        let button = ui::selectable(button, selected, ui::RowKind::Table, theme)
            .gap(px(m.spacing[1]))
            .child(ui::status_dot(
                "status",
                if row.connected { ui::Status::Ok } else { ui::Status::Offline },
                theme,
            ))
            .child(
                ui::clipped("name", row.name.clone(), theme)
                    .min_w_0()
                    .text_ellipsis_middle()
                    .text_color(theme.color(TextEmphasis)),
            )
            .on_click(cx.listener(move |s, _, w, cx| {
                s.at = (i, 0);
                s.focus.row().focus(w, cx);
                s.store.read(cx).core().hosts().select_host(Some(id.clone()));
                cx.notify()
            }));
        ui::list_nav::rove(button, self.at.0 == i && self.column() == 0 && !self.acts(i), &self.focus)
    }

    fn selected(&self, i: usize, cx: &App) -> bool {
        let hosts = self.store.read(cx).hosts();
        hosts.selected.as_ref().is_some_and(|host| host.id == self.shown.rows[i].connection)
    }

    fn cell(&self, i: usize, j: usize, theme: &Theme, cx: &Context<Self>) -> Option<base::Button> {
        let m = &theme.metrics;
        let (row, column) = (&self.shown.rows[i], &self.shown.columns[j]);
        let cell = &row.cells[j];
        if cell.state == LatencyCellState::Own {
            return None;
        }
        let empty = cell.state == LatencyCellState::Empty;
        let current = (self.at.0, self.column()) == (i, j + 1);
        let loss = cell.loss.as_ref();
        let label = spoken([
            &row.name as &str,
            &column.name,
            if empty { &self.shown.add } else { &cell.delay.text },
            loss.map_or("", |loss| &loss.text),
        ]);
        let place = i * self.shown.columns.len() + j;
        let button = ui::control(("latency-cell", place), label, theme)
            .debug_selector(move || format!("latency-cell-{i}-{j}"))
            .size_full()
            .flex_col()
            .items_end()
            .justify_center()
            .gap_0()
            .pr(px(m.spacing[3]))
            .pl(px(m.spacing[1]))
            .on_hover(cx.listener(move |s, over: &bool, _, cx| {
                let was = s.hover == Some((i, j));
                if *over != was {
                    s.hover = over.then_some((i, j));
                    cx.notify()
                }
            }));
        let button = if empty {
            let (from, to) = (row.connection.clone(), column.connection.clone());
            button
                .child(if self.hover == Some((i, j)) {
                    let chip = div()
                        .debug_selector(|| "latency-cell-add".into())
                        .flex()
                        .items_center()
                        .h(px(m.h24))
                        .px(px(m.spacing[1]))
                        .rounded(px(m.radius))
                        .bg(theme.color(Control))
                        .text_size(px(m.caption))
                        .text_color(theme.color(TextEmphasis))
                        .child(self.shown.add.clone());
                    ui::raised(chip, theme, false, false)
                } else {
                    div().text_color(theme.color(TextTertiary)).child(cell.delay.text.clone())
                })
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.at = (i, j + 1);
                    s.add(&from, &to, w, cx)
                }))
        } else {
            button
                .child(
                    div()
                        .text_size(px(m.body))
                        .line_height(px(m.spacing[3]))
                        .text_color(theme.color(ui::chart::tone(cell.delay.tone, Text)))
                        .child(cell.delay.text.clone()),
                )
                .children(loss.map(|loss| {
                    div()
                        .text_size(px(m.count))
                        .line_height(px(14. * m.scale))
                        .text_color(theme.color(ui::chart::tone(loss.tone, TextSecondary)))
                        .child(loss.text.clone())
                }))
        };
        Some(ui::list_nav::rove(button, current, &self.focus))
    }

    fn place(&self, i: usize, j: usize, sample: Option<&ui::motion::Popup>, theme: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let cell = self.cell(i, j, theme, cx)?;
        let state = self.shown.rows[i].cells[j].state;
        if state != LatencyCellState::Target {
            return Some(cell.into_any_element());
        }
        let m = &theme.metrics;
        let (from, to) = (self.shown.rows[i].connection.clone(), self.shown.columns[j].connection.clone());
        let id = ElementId::from(SharedString::from(format!("latency-card-{from}-{to}")));
        let card = self.card.as_ref().filter(|card| card.from == from && card.to == to);
        let open = card.is_some_and(|card| card.open);
        let view = cx.entity();
        let gap = px(m.spacing[0]);
        let fill = theme.color(SelectionRow);
        let popup = base::Popover::new(id.clone())
            .anchor(Anchor::TopRight)
            .offset(gap)
            .open(open)
            .trigger_with(move |_, _, _| div().size_full().when(open, |e| e.bg(fill)).child(cell.aria_expanded(open)).into_any_element())
            .on_open_change({
                let view = view.clone();
                move |show, _, cx| {
                    view.update(cx, |s, cx| {
                        if *show {
                            s.at = (i, j + 1);
                            s.show(from.clone(), to.clone(), cx)
                        } else {
                            s.close(cx)
                        }
                    })
                }
            })
            .size_full();
        let Some((_, sample)) = card.zip(sample) else {
            return Some(popup.into_any_element());
        };
        let popup = popup.on_position(sample.place());
        let (opacity, rise) = (sample.opacity, sample.rise());
        if !open {
            let surface = self.card(theme, cx).opacity(opacity).top(px(rise));
            return Some(
                base::Popup::new((id, "exit"), popup)
                    .anchor(Anchor::TopRight)
                    .offset(gap)
                    .content(surface)
                    .into_any_element(),
            );
        }
        let surface = move |cx: &mut App| view.update(cx, |s, cx| s.card(s.store.read(cx).theme(), cx).opacity(opacity).top(px(rise)));
        Some(popup.content(move |_, _, cx| surface(cx)).into_any_element())
    }

    fn card(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let caption = |text: &str| {
            div()
                .px(px(m.spacing[2]))
                .pt(px(10. * m.scale))
                .pb(px(m.spacing[0]))
                .text_size(px(m.count))
                .text_color(theme.color(TextTertiary))
                .child(text.to_owned())
        };
        let surface = ui::floating(theme)
            .debug_selector(|| "latency-card".into())
            .w(px(CARD * m.scale))
            .rounded(px(m.radius_panel))
            .overflow_hidden();
        let Some(shown) = self.card.as_ref().and_then(|card| card.shown.as_ref()) else {
            return surface.child(div().p(px(m.spacing[2])).child(ui::spinner(theme)));
        };
        let ways = shown.ways.iter().enumerate().map(|(i, way)| {
            let (from, to) = (way.from.clone(), way.to.clone());
            let loss = way.cell.loss.as_ref();
            let label = spoken([&way.text as &str, loss.map_or("", |loss| &loss.text), &way.cell.delay.text]);
            let button = ui::control(("latency-way", i), label, theme)
                .h(px(m.h28))
                .mx(px(m.spacing[0]))
                .px(px(m.spacing[1]))
                .rounded(px(m.radius_mark))
                .justify_start();
            ui::selectable(button, way.chosen, ui::RowKind::Table, theme)
                .gap(px(m.spacing[2]))
                .text_size(px(m.caption))
                .font_features(ui::numeric())
                .child(
                    ui::clipped("way", way.text.clone(), theme)
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis_middle()
                        .text_color(theme.color(if way.chosen { TextEmphasis } else { Text })),
                )
                .children(loss.map(|loss| {
                    div()
                        .flex_none()
                        .text_color(theme.color(ui::chart::tone(loss.tone, TextSecondary)))
                        .child(loss.text.clone())
                }))
                .child(
                    div()
                        .flex_none()
                        .w(px(52. * m.scale))
                        .text_right()
                        .text_color(theme.color(ui::chart::tone(way.cell.delay.tone, TextEmphasis)))
                        .child(way.cell.delay.text.clone()),
                )
                .on_click(cx.listener(move |s, _, _, cx| s.choose(from.clone(), to.clone(), cx)))
        });
        let surface = surface.child(caption(&shown.hour)).children(ways);
        let Some(way) = shown.ways.iter().find(|way| way.chosen) else {
            return surface;
        };
        let (from, to) = (way.from.clone(), way.to.clone());
        let footer = div()
            .flex()
            .gap(px(m.spacing[1]))
            .px(px(m.spacing[2]))
            .pt(px(m.spacing[1]))
            .pb(px(m.spacing[2]));
        let action = |id: &'static str, label: String, glyph| ui::button(label, ButtonKind::Secondary, ControlSize::Compact).id(id).icon(glyph);
        let Some(detail) = &shown.detail else {
            return surface.child(
                footer.child(
                    action("latency-card-add", self.shown.add.clone(), Glyph::Plus)
                        .on_click(cx.listener(move |s, _, w, cx| s.add(&from, &to, w, cx)))
                        .build(theme),
                ),
            );
        };
        let (id, entry) = (detail.id, detail.route.clone());
        surface
            .child(caption(&shown.day).when(detail.loading, |e| e.flex().justify_between().child(ui::spinner(theme))))
            .child(self.chart.clone())
            .child(facts(detail, m.spacing[2], theme))
            .child(
                footer
                    .child(
                        action("latency-card-route", t("ui-route-open"), Glyph::Path)
                            .on_click(cx.listener(move |s, _: &ClickEvent, w, cx| {
                                s.close(cx);
                                w.dispatch_action(Box::new(OpenRoute { entry: entry.clone() }), cx)
                            }))
                            .build(theme),
                    )
                    .child(
                        action("latency-card-edit", t("ui-latency-edit"), Glyph::PencilSimple)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.close(cx);
                                form::open(&s.store, &from, LatencyFormTarget::Edit { id }, w, cx)
                            }))
                            .build(theme),
                    ),
            )
    }

    fn vacant(&self, i: usize, missing: &LatencyMissing, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let row = &self.shown.rows[i];
        let (actions, id) = (self.store.clone(), row.connection.clone());
        let button = if row.connected {
            repair(&self.latency, &row.connection, &row.name, missing, theme)
        } else {
            self.connect[i].map(t).map(|connect| {
                ui::button(connect.clone(), ButtonKind::Secondary, ControlSize::Compact)
                    .id(("latency-connect", i))
                    .on_click(move |_, w, cx| {
                        let actions = actions.read(cx).overview.clone();
                        actions.update(cx, |actions, cx| actions.connection(id.clone(), w, cx))
                    })
                    .build(theme)
                    .spoken(spoken([connect.as_str(), &row.name]).into())
            })
        };
        div()
            .capture_any_mouse_down(cx.listener(move |s, _, _, cx| {
                s.at = (i, 0);
                cx.notify()
            }))
            .flex()
            .items_center()
            .size_full()
            .gap(px(m.spacing[2]))
            .pl(px(m.spacing[1]))
            .pr(px(m.spacing[3]))
            .text_size(px(m.caption))
            .text_color(theme.color(TextTertiary))
            .child(match &missing.failure {
                Some(text) => div().flex_1().min_w_0().child(ui::error_text_small("failure", text.clone(), theme)),
                None => div().flex_1().min_w_0().child(ui::clipped("missing", missing.text.clone(), theme)),
            })
            .when(missing.installing, |e| e.child(ui::spinner(theme)))
            .children(button.map(|button| button.rove(self.at.0 == i, &self.focus)))
    }

    fn grid(&self, view: Size<Pixels>, offset: Point<Pixels>, sample: Option<ui::motion::Popup>, cx: &Context<Self>) -> Div {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let shown = &self.shown;
        let (name, cell, head, line) = (px(NAME * m.scale), px(CELL * m.scale), px(m.h28), px(m.h44));
        let seen = |offset: Pixels, step: Pixels, room: Pixels, count: usize| {
            let first = (-offset / step).floor().max(0.) as usize;
            first.min(count)..(((room - offset) / step).ceil().max(0.) as usize).min(count)
        };
        let columns = seen(offset.x, cell, view.width - name, shown.columns.len());
        let rows = seen(offset.y, line, view.height - head, shown.rows.len());
        let place = |x: Pixels, y: Pixels, width: Pixels, height: Pixels| div().absolute().left(x).top(y).w(width).h(height);
        let across = view.width - name;
        let depth = head + line * shown.rows.len() as f32;
        let note = shown.empty.as_ref().map(|text| {
            place(-offset.x, depth, view.width, px(m.h56))
                .debug_selector(|| "latency-note".into())
                .p(px(m.spacing[2]))
                .text_size(px(m.caption))
                .text_color(theme.color(TextTertiary))
                .line_height(px(m.spacing[3]))
                .child(text.clone())
                .children(shown.empty_hint.clone())
        });
        let below = if note.is_some() { px(m.h56) } else { px(0.) };
        let mut body = div()
            .flex_none()
            .relative()
            .w(name + cell * shown.columns.len() as f32)
            .h(depth + below)
            .children(note);
        let line_at = |i: usize, area: Div| ui::row_rule(area.when(self.selected(i, cx), |e| e.bg(theme.color(SelectionRow))), theme);
        for i in rows.clone() {
            let row = &shown.rows[i];
            let top = head + line * i as f32;
            body = body.child(line_at(i, place(-offset.x, top, view.width, line)));
            body = match &row.missing {
                Some(missing) => body.child(place(name - offset.x, top, across, line).child(self.vacant(i, missing, theme, cx))),
                None => body.children(columns.clone().filter_map(|j| {
                    let cell_at = self.place(i, j, sample.as_ref(), theme, cx)?;
                    Some(place(name + cell * j as f32, top, cell, line - px(m.separator)).child(cell_at))
                })),
            }
        }
        let over = |area: Div| area.overflow_hidden().block_mouse_except_scroll().bg(theme.color(Background));
        let title = |text: &str| {
            div()
                .flex()
                .items_center()
                .size_full()
                .px(px(m.spacing[2]))
                .text_size(px(m.caption))
                .font_weight(ui::SEMIBOLD)
                .text_color(theme.color(TextTertiary))
                .child(text.to_owned())
        };
        let moved = offset.x < px(0.);
        div()
            .size_full()
            .relative()
            .child(
                ui::scroll("latency-matrix", div().size_full(), ui::ScrollAxis::Both)
                    .handle(&self.scroll)
                    .child(body),
            )
            .child(
                over(place(name, px(0.), across, head))
                    .border_b(px(m.separator))
                    .border_color(theme.color(Separator))
                    .children(columns.map(|j| {
                        place(cell * j as f32 + offset.x, px(0.), cell, head)
                            .debug_selector(move || format!("latency-end-{j}"))
                            .flex()
                            .items_center()
                            .justify_end()
                            .pl(px(m.spacing[1]))
                            .pr(px(m.spacing[3]))
                            .text_size(px(m.caption))
                            .font_weight(ui::SEMIBOLD)
                            .text_color(theme.color(TextTertiary))
                            .child(ui::clipped(("end", j), shown.columns[j].name.clone(), theme).min_w_0().text_ellipsis_middle())
                    })),
            )
            .child(
                over(place(px(0.), head, name, (depth + offset.y - head).min(view.height - head)))
                    .debug_selector(|| "latency-names".into())
                    .children(rows.map(|i| line_at(i, place(px(0.), line * i as f32 + offset.y, name, line)).child(self.name(i, theme, cx)))),
            )
            .child(
                over(place(px(0.), px(0.), name, head))
                    .border_b(px(m.separator))
                    .border_color(theme.color(Separator))
                    .child(title(&shown.start)),
            )
            .when(moved, |e| {
                e.child(place(name, px(0.), px(m.separator), depth.min(view.height)).bg(theme.color(Separator)))
            })
    }
}

impl Render for Matrix {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let latency = self.latency.clone();
        hold("latency-matrix-claim", move |on| latency.claim_matrix(on), w, cx);
        let offset = self.scroll.offset();
        if self.card.as_ref().is_some_and(|card| card.open && card.at != offset) {
            self.close(cx)
        }
        if self.stale {
            self.refresh(cx)
        }
        let motion = self.store.read(cx).theme().motion;
        let sample = self.card.as_ref().map(|card| {
            let id = SharedString::from(format!("latency-card-{}-{}", card.from, card.to));
            (card.open, ui::motion::menu(&id.into(), card.open, motion, w, cx))
        });
        let sample = match sample {
            Some((false, sample)) if sample.opacity == 0. => {
                self.card = None;
                None
            }
            sample => sample.map(|(_, sample)| sample),
        };
        let theme = self.store.read(cx).theme();
        let shown = &self.shown;
        let view = cx.entity();
        let note = crate::overview::note_bar(theme)
            .child(ui::clipped("note", shown.note.clone(), theme).min_w_0())
            .children(shown.hidden.clone().map(|text| div().flex_none().whitespace_nowrap().child(text)));
        ui::list_nav::roving(
            div().id("latency-grid").size_full().flex().flex_col(),
            &self.focus,
            !shown.rows.is_empty(),
            ui::RowKind::Table,
            shown.note.clone(),
        )
        .on_key_down(cx.listener(Self::key))
        .child(note)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .child(container_query(move |size, _, cx| view.update(cx, |s, cx| s.grid(size, offset, sample, cx)))),
        )
    }
}
