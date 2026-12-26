//! Sizes follow the boards of the design (BOARD, and the widths of COLUMNS) times the scale, whatever the density. In a
//! lower window the dialog fills the dialog room, down to what the smallest window gives it; only the rows scroll. A
//! window that is smaller for its scale scrolls the dialog.
//! The body reaches one step into the padding of the form above the footer, as on the boards, so that twelve hops show
//! at full height under a hint of one line.
//! The rows take the focus one at a time, so that arrows scroll the table and a screen reader reads a row. The first
//! column and the last give the inset of the row back, so that the columns keep the widths of the boards.
//! The two directions are tabs. The button of a direction stands beside its tab, as a tab holds no other control.
use super::*;
use crate::{
    icons::icon,
    theme::{Theme, ThemeColorName::*},
};
use gpui_kit::{Div, FontWeight, SharedString, base, div, px};
use rokan_app::icons::Icon as Glyph;
use ui::{ButtonKind, ControlSize};

const BOARD: [f32; 2] = [880., 720.];
const COLUMNS: [(&str, f32); 8] = [
    ("route-column-hop", 72.),
    ("route-column-address", 184.),
    ("route-column-network", 0.),
    ("route-column-loss", 64.),
    ("route-column-average", 80.),
    ("route-column-min", 80.),
    ("route-column-max", 80.),
    ("route-column-jitter", 80.),
];

fn cells(theme: &Theme) -> [Div; 8] {
    let m = &theme.metrics;
    std::array::from_fn(|i| {
        let cell = div().px(px(m.spacing[1]));
        let inset = if i == 0 || i == COLUMNS.len() - 1 { m.spacing[0] } else { 0. };
        let cell = if i == 2 {
            cell.flex_1().min_w_0()
        } else {
            cell.flex_none().w(px(COLUMNS[i].1 * m.scale - inset))
        };
        cell.when(i > 2, |cell| cell.justify_end().text_right())
    })
}

pub(crate) fn title(action: RouteAction) -> String {
    t(match action {
        RouteAction::Retry => "ui-retry",
        RouteAction::InstallAgent => "ui-manage-install",
        RouteAction::UpdateAgent => "ui-route-update-agent",
        RouteAction::UseTcp => "ui-route-use-tcp",
    })
}

pub(crate) fn spoken<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ")
}

impl Dialog {
    fn act_button(&self, id: &'static str, action: RouteAction, side: RouteSide, size: ControlSize, theme: &Theme) -> ui::ButtonFace {
        let route = self.route.clone();
        ui::button(title(action), ButtonKind::Secondary, size)
            .id(id)
            .on_click(move |_, _, cx| match action {
                RouteAction::Retry => route.retry(side),
                RouteAction::UseTcp => route.set_tcp(true),
                RouteAction::InstallAgent | RouteAction::UpdateAgent => {
                    let route = route.clone();
                    cx.spawn(async move |_| route.install_agent(side).await).detach()
                }
            })
            .build(theme)
    }

    pub(super) fn place(&self, start: bool, theme: &Theme, cx: &Context<Self>) -> ui::ActionMenu {
        let shown = &self.shown;
        let (label, id, choices, current, focus) = if start {
            ("ui-route-start", "route-starts", &shown.starts, &shown.start, &self.start)
        } else {
            ("ui-route-end", "route-ends", &shown.ends, &shown.end, &self.end)
        };
        let at = choices.iter().position(|choice| choice.place == *current);
        let choice = match at.map(|i| &choices[i]) {
            Some(RouteChoice { name, connected: Some(on), .. }) => ui::Choice {
                status: Some(if *on { ui::Status::Ok } else { ui::Status::Offline }),
                ..ui::Choice::new(name.clone())
            },
            Some(choice) => ui::Choice::new(choice.name.clone()).icon(Glyph::TerminalWindow),
            None => ui::Choice::new(self.typed()).icon(Glyph::Globe),
        };
        let trigger = ui::dropdown_trigger(t(label).into(), Some(&choice), false, theme)
            .w_full()
            .aria_value(choice.title.clone());
        let (route, shown, this) = (self.route.clone(), shown.clone(), cx.weak_entity());
        let offline = theme.status_names[ui::Status::Offline as usize].clone();
        let selected = at.unwrap_or(choices.len());
        let mut menu = ui::deferred_menu(id, trigger, selected, self.store.clone(), cx, move || {
            let choices = if start { &shown.starts } else { &shown.ends };
            let mut items: Vec<_> = choices
                .iter()
                .enumerate()
                .map(|(i, choice)| {
                    let (route, place) = (route.clone(), choice.place.clone());
                    let item = ui::MenuItem::choice(choice.name.clone(), at == Some(i), move |_, _| {
                        let place = place.clone();
                        if start { route.set_start(place) } else { route.set_end(place) }
                    });
                    if choice.connected == Some(false) { item.state(&offline) } else { item }
                })
                .collect();
            if !start {
                let mut other = ui::MenuItem::new(t("ui-route-type-address"), Glyph::Globe, move |w, cx| {
                    let _ = this.update(cx, |s, cx| s.type_address(w, cx));
                });
                other.id = Some("route-type-address".into());
                other.separator = true;
                items.push(other)
            }
            items
        });
        menu.rove = Some((true, focus.clone(), Rc::new(|_| {})));
        menu
    }

    fn places(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let shown = &self.shown;
        let field = |label| {
            div()
                .flex()
                .flex_col()
                .gap(px(m.spacing[0]))
                .child(div().text_size(px(m.caption)).text_color(theme.color(TextSecondary)).child(t(label)))
        };
        let end = if self.typing {
            let escape = cx.listener(|s, _, w, cx| {
                cx.stop_propagation();
                s.leave_address(w, cx)
            });
            ui::text_input(&self.address, theme).mono(true).on_escape(escape).build().into_any_element()
        } else {
            self.place(false, theme, cx).into_any_element()
        };
        let (swap, method) = (self.route.clone(), self.route.clone());
        div()
            .flex()
            .flex_none()
            .items_end()
            .gap(px(m.spacing[1]))
            .child(field("ui-route-start").flex_1().min_w_0().child(self.place(true, theme, cx)))
            .child(
                ui::icon_button(t("ui-route-swap"), Glyph::ArrowsLeftRight, ui::IconButtonSize::Toolbar)
                    .id("route-swap")
                    .disabled(!shown.can_swap)
                    .on_click(move |_, _, _| swap.swap())
                    .build(theme),
            )
            .child(field("ui-route-end").flex_1().min_w_0().child(end))
            .child(field("ui-route-method").flex_none().ml(px(m.spacing[1])).child(ui::seg_control(
                "route-method",
                ["ICMP", "TCP"].map(ui::Choice::new).into(),
                shown.tcp as usize,
                ControlSize::Regular,
                theme,
                move |i, _, _| method.set_tcp(*i == 1),
            )))
            .when(shown.tcp, |e| {
                let port = ui::text_input(&self.port, theme).mono(true).invalid(!shown.port_valid);
                e.child(field("ui-editor-port").flex_none().w(px(m.h40 * 2.)).child(port.build()))
            })
    }

    fn card(&self, i: usize, card: &RouteCard, theme: &Theme) -> impl IntoElement + use<> {
        let m = &theme.metrics;
        let (side, route) = (card.side, self.route.clone());
        let on = side == self.shown.selected;
        let name = t(if side == RouteSide::Out { "route-out" } else { "route-back" });
        let problem = card.failure.as_ref().or(card.error.then_some(&card.text));
        let loss = card.loss.as_deref().unwrap_or_default();
        let label = spoken([&name, &card.method, problem.unwrap_or(&card.text), loss, &card.value].map(|part| part as &str));
        let text = match problem {
            Some(problem) => ui::tooltip(
                "problem",
                problem.clone(),
                ui::error_text_small("text", problem.clone(), theme).truncate(),
                theme,
            )
            .min_w_0()
            .into_any_element(),
            None => ui::clipped("text", card.text.clone(), theme).min_w_0().into_any_element(),
        };
        let tab = ui::tab(("route-side", i), label, theme)
            .set_position(i + 1, self.shown.cards.len())
            .selected(on)
            .flex_1()
            .min_w_0()
            .h_full()
            .justify_start()
            .gap(px(m.spacing[2]))
            .px(px(m.spacing[2]))
            .rounded(px(m.radius_panel))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(m.spacing[1]))
                            .h(px(m.h20))
                            .text_size(px(m.body))
                            .text_color(theme.color(if on { TextEmphasis } else { Text }))
                            .font_weight(if on { ui::SEMIBOLD } else { ui::MEDIUM })
                            .child(name.clone())
                            .when(!card.method.is_empty(), |e| {
                                e.child(ui::mark(card.method.clone(), theme).font_weight(FontWeight::NORMAL))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(m.h20))
                            .text_size(px(m.caption))
                            .text_color(theme.color(TextTertiary))
                            .child(text)
                            .children(card.loss.as_ref().map(|loss| {
                                div()
                                    .flex()
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .child(" · ")
                                    .child(div().text_color(theme.color(StatusWarn)).child(loss.clone()))
                            })),
                    ),
            )
            .when(!card.value.is_empty(), |e| {
                e.child(
                    div()
                        .flex_none()
                        .text_size(px(m.title))
                        .font_weight(ui::SEMIBOLD)
                        .font_features(ui::numeric())
                        .text_color(theme.color(TextEmphasis))
                        .child(card.value.clone()),
                )
            })
            .when(card.busy || card.installing, |e| e.child(ui::spinner(theme)))
            .on_click(move |_, _, _| route.select(side));
        let surface = div()
            .id(("route-card", i))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(px(m.h56))
            .rounded(px(m.radius_panel));
        if on {
            ui::raised(surface.bg(theme.color(SelectionNav)), theme, false, true)
        } else {
            let surface = surface.border(px(m.separator)).border_color(theme.color(Separator));
            ui::hover_fill(surface, theme.color(HoverRow), None, theme)
        }
        .child(tab)
        .children(card.action.filter(|_| !card.installing).map(|action| {
            let button = self.act_button("action", action, side, ControlSize::Compact, theme);
            div()
                .flex_none()
                .pr(px(m.spacing[2]))
                .child(button.spoken(spoken([&title(action) as &str, &name]).into()))
        }))
    }

    fn hint(&self, theme: &Theme) -> Div {
        let m = &theme.metrics;
        let shown = &self.shown;
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(m.spacing[1]))
            .min_h(px(m.h24))
            .text_size(px(m.caption));
        let text = shown.hint.as_ref().map(|hint| hint.text.clone()).unwrap_or_default();
        row.child(ui::Announcement::new("route-hint", text))
            .when_some(shown.hint.as_ref(), |row, hint| {
                let (glyph, mark, ink) = if hint.warning {
                    (Glyph::Warning, StatusWarn, StatusWarn)
                } else {
                    (Glyph::Info, TextTertiary, TextSecondary)
                };
                row.text_color(theme.color(ink))
                    .child(icon(glyph, px(m.icon_small), theme.color(mark)).flex_none())
                    .child(div().debug_selector(|| "route-hint".into()).min_w_0().child(hint.text.clone()))
                    .children(
                        hint.action
                            .map(|action| self.act_button("route-hint-action", action, shown.selected, ControlSize::Compact, theme)),
                    )
            })
    }

    fn row(&self, i: usize, row: &RouteRow, theme: &Theme, cx: &Context<Self>) -> base::Button {
        let m = &theme.metrics;
        let address = if row.others > 0 {
            format!("{} +{}", row.address, row.others)
        } else {
            row.address.clone()
        };
        let label = spoken([&row.hop, &address, &row.network, &row.loss, &row.average].map(|part| part as &str));
        let [plain, quiet] = if row.silent {
            [TextTertiary; 2]
        } else if row.end {
            [TextEmphasis; 2]
        } else {
            [Text, TextSecondary]
        };
        let loss = if row.loss_warning {
            StatusWarn
        } else if row.lossless {
            quiet
        } else {
            plain
        };
        let [hop, place, network, lost, average, min, max, jitter] = cells(theme);
        let inks = [quiet, plain, quiet, loss, plain, quiet, quiet, quiet];
        let place = place
            .flex()
            .items_center()
            .gap(px(m.radius))
            .child(
                div()
                    .min_w_0()
                    .when(!row.silent, |e| e.font_family(theme.terminal_family.clone()))
                    .child(ui::clipped("address", row.address.clone(), theme)),
            )
            .when(row.others > 0, |e| {
                e.child(ui::tooltip("addresses", row.addresses.clone(), ui::mark(format!("+{}", row.others), theme), theme).flex_none())
            });
        let network = network
            .flex()
            .items_center()
            .gap(px(m.radius))
            .child(ui::clipped("network", row.network.clone(), theme).min_w_0())
            .when(row.end, |e| e.child(ui::mark(t("ui-route-end"), theme).flex_none()));
        let button = ui::control(("route-hop", i), label, theme)
            .map(|row| ui::row_rule(row, theme))
            .flex_none()
            .justify_start()
            .w_full()
            .h(px(m.h28))
            .px(px(m.spacing[0]))
            .text_size(px(m.body))
            .when(row.end, |e| e.font_weight(ui::MEDIUM))
            .when(row.others > 0, |e| e.aria_description(row.addresses.clone()))
            .on_click(cx.listener(move |s, _, _, cx| {
                s.row = i;
                cx.notify()
            }));
        let button = ui::selectable(button, false, ui::RowKind::Table, theme);
        ui::list_nav::rove(button, i == self.row.min(self.shown.rows.len() - 1), &self.rows).children(
            [
                hop.child(row.hop.clone()),
                place,
                network,
                lost.child(row.loss.clone()),
                average.child(row.average.clone()),
                min.child(row.min.clone()),
                max.child(row.max.clone()),
                jitter.child(row.jitter.clone()),
            ]
            .into_iter()
            .zip(inks)
            .map(|(cell, ink)| cell.text_color(theme.color(ink))),
        )
    }

    fn table(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let shown = &self.shown;
        let head = ui::panel_table_row(true, false, theme).flex_none().gap_0().px(px(m.spacing[0])).children(
            cells(theme)
                .into_iter()
                .zip(COLUMNS)
                .map(|(cell, (title, _))| cell.flex().whitespace_nowrap().child(t(title))),
        );
        let side = if shown.selected == RouteSide::Out { "route-out" } else { "route-back" };
        let rows = ui::list_nav::roving(
            ui::scroll("route-hops", div().flex().flex_col().flex_1().min_h_0(), ui::ScrollAxis::Vertical).handle(&self.scroll),
            &self.rows,
            !shown.rows.is_empty(),
            ui::RowKind::Table,
            t(side),
        )
        .on_key_down(cx.listener(|s, e, w, cx| {
            let last = s.shown.rows.len().checked_sub(1);
            let row = last.map(|last| s.row.min(last));
            if let Some(row) = ui::arrows(row, s.shown.rows.len()).reveal(&s.scroll).focus(s.rows.row()).key(e, w, cx) {
                s.row = row;
                cx.notify()
            }
        }))
        .children(shown.rows.iter().enumerate().map(|(i, row)| self.row(i, row, theme, cx)));
        div()
            .debug_selector(|| "route-table".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .rounded(px(m.radius_panel))
            .border(px(m.separator))
            .border_color(theme.color(Separator))
            .child(head)
            .child(rows)
    }

    fn networks(&self, theme: &Theme) -> Div {
        let m = &theme.metrics;
        let RouteNetworks { state, text } = &self.shown.networks;
        let line = div()
            .debug_selector(|| "route-networks-line".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(m.spacing[1]))
            .h(px(m.h20))
            .text_size(px(m.caption))
            .text_color(theme.color(TextTertiary));
        let fetch = |label| {
            let route = self.route.clone();
            ui::button(t(label), ButtonKind::Secondary, ControlSize::Compact)
                .id("route-networks")
                .on_click(move |_, _, _| route.download_networks())
                .build(theme)
        };
        match state {
            NetworksState::Missing => line.child(text.clone()).child(fetch("ui-route-download")),
            NetworksState::Downloading { .. } => line.child(ui::spinner(theme)).child(text.clone()),
            NetworksState::Failed => line
                .child(ui::error_text_small("route-networks-error", text.clone(), theme))
                .child(fetch("ui-retry")),
            NetworksState::Ready if text.is_empty() => line,
            NetworksState::Ready => line.child(
                ui::control("route-credit", text.clone(), theme)
                    .h_full()
                    .child(text.clone())
                    .on_click(|_, _, cx| cx.open_url("https://db-ip.com/")),
            ),
        }
    }

    fn missing(&self, missing: &RouteMissing, theme: &Theme) -> Div {
        let m = &theme.metrics;
        let button = |action| self.act_button("route-missing-action", action, RouteSide::Out, ControlSize::Regular, theme);
        let action = if missing.installing {
            let place = div().debug_selector(|| "route-installing".into()).flex().items_center().h(px(m.h32));
            Some(place.child(ui::spinner(theme)).into_any_element())
        } else {
            missing.action.map(|action| button(action).into_any_element())
        };
        div()
            .debug_selector(|| "route-missing".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(px(m.spacing[0]))
            .text_center()
            .text_size(px(m.body))
            .text_color(theme.color(TextTertiary))
            .child(ui::Announcement::new("route-missing", spoken([&missing.title as &str, &missing.text])))
            .child(
                div()
                    .text_size(px(m.title))
                    .font_weight(ui::SEMIBOLD)
                    .text_color(theme.color(TextEmphasis))
                    .child(missing.title.clone()),
            )
            .child(div().max_w(px(m.h44 * 10.)).child(missing.text.clone()))
            .children(
                missing
                    .failure
                    .clone()
                    .map(|text| ui::error_text_small("route-failure", text, theme).debug_selector(|| "route-failure".into())),
            )
            .children(action.map(|action| div().mt(px(m.spacing[3])).child(action)))
    }

    fn actions(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let shown = &self.shown;
        let done = ui::button(t("ui-done"), ButtonKind::Primary, ControlSize::Regular)
            .id("route-done")
            .on_click(cx.listener(|s, _, _, cx| s.close(cx)))
            .build(theme);
        let row = ui::actions_row(theme);
        if shown.missing.is_some() {
            return row.child(done);
        }
        let (copy, running) = (self.route.clone(), shown.running);
        row.child(
            ui::button(t("ui-bench-copy"), ButtonKind::Secondary, ControlSize::Regular)
                .icon(Glyph::Copy)
                .id("route-copy")
                .disabled(!shown.can_copy)
                .on_click(move |_, _, cx| ui::clipboard::copy(copy.copy_text(), cx))
                .build(theme),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(m.caption))
                .text_color(theme.color(TextSecondary))
                .children(shown.copy_note.clone()),
        )
        .child(
            ui::button(
                t(if running { "ui-forward-action-stop" } else { "ui-route-restart" }),
                ButtonKind::Secondary,
                ControlSize::Regular,
            )
            .id("route-run")
            .disabled(!running && !shown.can_restart)
            .on_click(cx.listener(move |s, _, _, _| {
                if running {
                    s.route.stop()
                } else {
                    s.rewind();
                    s.route.restart()
                }
            }))
            .build(theme),
        )
        .child(done)
    }
}

impl Render for Dialog {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let shown = &self.shown;
        let [width, height] = BOARD.map(|side| side * m.scale);
        let least = m.min_window_height - m.h44 - m.spacing[4];
        let room = f32::from(ui::dialog_room(w, theme).height) - 2. * m.spacing[4];
        let chrome = m.h56 + m.editor_footer_height + 2. * m.spacing[3] - m.spacing[0] + 4. * m.separator;
        let body = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[2]))
            .mb(-px(m.spacing[0]))
            .h(px(room.clamp(least, height) - chrome))
            .child(self.places(theme, cx));
        let body = match &shown.missing {
            Some(missing) => body
                .children(shown.hint.is_some().then(|| self.hint(theme)))
                .child(self.missing(missing, theme)),
            None => body
                .child(
                    base::Tabs::new("route-sides")
                        .flex()
                        .flex_none()
                        .gap(px(m.spacing[1]))
                        .children(shown.cards.iter().enumerate().map(|(i, card)| self.card(i, card, theme))),
                )
                .child(self.hint(theme))
                .child(self.table(theme, cx))
                .child(self.networks(theme)),
        };
        let status = Some(SharedString::from(shown.status_text.clone())).filter(|text| !text.is_empty());
        ui::form_dialog(t("ui-route-title"), status, body, self.actions(theme, cx), theme, cx.listener(Self::reply))
            .dimmed()
            .life(self.life)
            .fit_window(gpui_kit::size(px(width), px(least)))
            .width(width)
    }
}
