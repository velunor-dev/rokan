//! The panels over the text: find and replace, and go to a line. gpui-base searches a file that is loaded and marks its
//! matches; the host searches a large one, which gives the next match only.
use super::{
    text::Seek,
    window::{Body, DocumentWindow},
};
use crate::{
    theme::{Theme, ThemeColorName::*},
    ui,
};
use gpui_kit::{
    AnyElement, Context, Entity, Focusable as _, Window,
    base::{
        TestSupportExt as _,
        input::{InputEvent, InputState, RopeExt as _},
    },
    div,
    prelude::*,
    px,
};
use rokan_app::{i18n::t, icons::Icon};

pub(super) struct Panel {
    pub(super) input: Entity<InputState>,
    pub(super) with: Option<Entity<InputState>>,
    pub(super) problem: Option<String>,
    pub(super) lines: bool,
}

// Line `n` counts from 1, `n%` of the lines from 0.
fn row(target: &str, lines: usize) -> Option<usize> {
    let target = target.trim();
    let row = match target.strip_suffix(['%', '％']) {
        Some(percent) => {
            let percent = percent.trim().parse::<f64>().ok().filter(|percent| (0.0..=100.0).contains(percent))?;
            (lines as f64 * percent / 100.) as usize
        }
        None => target.parse::<usize>().ok()?.checked_sub(1)?,
    };
    Some(row.min(lines - 1))
}

impl DocumentWindow {
    pub(super) fn open_find(&mut self, replace: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.body != Body::Text {
            return;
        }
        if self.panel.as_ref().is_none_or(|panel| panel.lines) {
            let input = self.field("document-find", "document-find", w, cx);
            ui::on_enter(&input, w, cx, |s, _, enter, w, cx| s.step(!enter.shift, w, cx));
            cx.subscribe(&input, |s, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && !input.read(cx).is_composing() {
                    s.loaded.found = None;
                    s.search(cx)
                }
            })
            .detach();
            self.panel = Some(Panel {
                input,
                with: None,
                problem: None,
                lines: false,
            })
        }
        if replace && self.state.editable && self.panel.as_ref().is_some_and(|panel| panel.with.is_none()) {
            let with = self.field("document-replace-with", "document-replace-with", w, cx);
            ui::on_enter(&with, w, cx, |s, _, _, w, cx| s.replace(false, w, cx));
            self.panel.as_mut().unwrap().with = Some(with)
        }
        let input = self.panel.as_ref().unwrap().input.clone();
        let selected = self.editor.read(cx).selected_text();
        if selected.len() > 0 && selected.len() < 1000 && !selected.chars().any(|c| c == '\n') {
            let selected = selected.to_string();
            self.loaded.found = self.loaded.found.take().filter(|(query, _)| *query == selected);
            ui::fill_input(&input, selected, w, cx)
        }
        self.search(cx);
        if self.state.partial {
            let field = input.focus_handle(cx);
            self.editor.update(cx, |e, cx| e.set_selection_focus(Some(field), cx))
        }
        input.update(cx, |input, cx| {
            input.focus(w, cx);
            input.select_all(w, cx)
        });
        cx.notify()
    }

    pub(super) fn open_goto(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.body != Body::Text {
            return;
        }
        if self.panel.as_ref().is_none_or(|panel| !panel.lines) {
            self.close_panel(w, cx);
            let input = self.field("document-goto", "document-goto-placeholder", w, cx);
            ui::on_enter(&input, w, cx, |s, _, _, w, cx| s.go(w, cx));
            self.panel = Some(Panel {
                input,
                with: None,
                problem: None,
                lines: true,
            })
        }
        let input = self.panel.as_ref().unwrap().input.clone();
        input.update(cx, |input, cx| input.focus(w, cx));
        cx.notify()
    }

    fn field(&self, label: &str, placeholder: &str, w: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        ui::input_state(t(label), t(placeholder), false, w, cx)
    }

    pub(super) fn close_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.panel.take().is_some() {
            (self.loaded.seek, self.loaded.found) = (None, None);
            self.editor.update(cx, |e, cx| {
                if e.search_session().is_active() {
                    e.set_search_query("", true, cx) // lets go of the matches
                }
                e.close_search(cx)
            });
            self.refocus(w, cx);
            cx.notify()
        }
    }

    pub(super) fn refuse(&mut self, problem: String, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.panel {
            panel.problem = Some(problem);
            cx.notify()
        }
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.panel else { return };
        panel.problem = None;
        if self.state.partial {
            self.loaded.seek = None
        } else {
            let query = ui::input_value(&panel.input, cx);
            self.editor.update(cx, |e, cx| e.set_search_query(query, true, cx));
            self.reveal(cx)
        }
        cx.notify()
    }

    fn reveal(&mut self, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| {
            let matcher = &e.search_session().matcher;
            if let Some(range) = matcher.current().and_then(|at| matcher.matched_ranges().get(at).cloned()) {
                e.set_selected_range(range, cx)
            }
        })
    }

    pub(super) fn step(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.composed(move |s, w, cx| s.step(forward, w, cx), w, cx) {
            return;
        }
        let Some(panel) = self.panel.as_mut().filter(|panel| !panel.lines) else {
            return self.open_find(false, w, cx);
        };
        let query = ui::input_value(&panel.input, cx).to_string();
        if query.is_empty() {
            return;
        }
        if self.state.partial {
            panel.problem = None;
            let from = match &self.loaded.found {
                Some((last, found)) if *last == query => [found.start, found.end][usize::from(forward)],
                _ => self.shown_from(cx),
            };
            return self.seek(Seek::Find { query, from, forward }, w, cx);
        }
        self.editor
            .update(cx, |e, cx| if forward { e.next_search_match(cx) } else { e.previous_search_match(cx) });
        self.reveal(cx);
        cx.notify()
    }

    fn replace(&mut self, all: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.composed(move |s, w, cx| s.replace(all, w, cx), w, cx) {
            return;
        }
        let Some(with) = self.panel.as_ref().and_then(|panel| panel.with.as_ref()) else {
            return;
        };
        let with = ui::input_value(with, cx);
        self.editor.update(cx, |e, cx| {
            if all {
                e.replace_all_search_matches(&with, w, cx);
            } else {
                e.replace_current_search_match(&with, w, cx);
            }
        });
        if !all {
            self.reveal(cx)
        }
        cx.notify()
    }

    fn go(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.panel else { return };
        panel.problem = None;
        let target = ui::input_value(&panel.input, cx).to_string();
        if self.state.partial {
            return self.seek(Seek::Line(target), w, cx);
        }
        let text = self.editor.read(cx).text();
        match row(&target, text.lines_len()) {
            Some(row) => {
                let at = text.line_start_offset(row);
                self.close_panel(w, cx);
                self.jump(at..at, cx)
            }
            None => self.refuse(t("document-goto-invalid"), cx),
        }
    }

    pub(super) fn panel_view(&self, theme: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let panel = self.panel.as_ref()?;
        let m = &theme.metrics;
        let row = || div().flex().items_center().gap(px(m.spacing[0]));
        let icon = |name, icon| ui::icon_button(t(name), icon, ui::IconButtonSize::Toolbar).press();
        let field = |input| {
            let input = ui::text_input(input, theme);
            let input = if panel.lines { input } else { input.icon(Icon::MagnifyingGlass) };
            div().w(px(7. * m.h32)).child(input.search_field(panel.problem.is_some()))
        };
        let note = |text: String| {
            div()
                .id("document-note")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(text.clone())
                .text_size(px(m.caption))
                .text_color(theme.color(TextSecondary))
                .child(text)
        };
        let matcher = &self.editor.read(cx).search_session().matcher;
        let count = match &panel.problem {
            Some(problem) => Some(problem.clone()),
            None if panel.lines || self.state.partial || panel.input.read(cx).text().len() == 0 => None,
            None if matcher.is_empty() => Some(t("ui-search-no-match")),
            None => Some(matcher.label()),
        };
        let close = icon("ui-close", Icon::X)
            .id("document-close-panel")
            .on_click(cx.listener(|s, _, w, cx| s.close_panel(w, cx)))
            .build(theme);
        let surface = ui::floating(theme)
            .absolute()
            .occlude()
            .flex()
            .flex_col()
            .gap(px(m.spacing[1]))
            .p(px(m.spacing[1]));
        let buttons = || super::window::bar().gap(px(m.spacing[0]));
        let first = row().child(field(&panel.input)).children(count.map(note));
        let first = first.when(self.loaded.seek.is_some(), |e| e.child(ui::spinner(theme)));
        if panel.lines {
            let panel = surface
                .bottom(px(m.spacing[1]))
                .left(px(m.spacing[1]))
                .child(first.child(buttons().child(close)));
            return Some(panel.into_any_element());
        }
        let steps = buttons()
            .child(
                icon("ui-search-previous", Icon::CaretUp)
                    .on_click(cx.listener(|s, _, w, cx| s.step(false, w, cx)))
                    .build(theme),
            )
            .child(
                icon("ui-search-next", Icon::CaretDown)
                    .on_click(cx.listener(|s, _, w, cx| s.step(true, w, cx)))
                    .build(theme),
            )
            .child(close);
        let action = |name, all| {
            ui::button(t(name), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                .disabled(matcher.is_empty())
                .on_click(cx.listener(move |s, _, w, cx| s.replace(all, w, cx)))
                .build(theme)
        };
        let second = panel.with.as_ref().map(|with| {
            row()
                .child(div().w(px(7. * m.h32)).child(ui::text_input(with, theme).search_field(false)))
                .child(
                    buttons()
                        .child(action("ui-shortcut-replace", false))
                        .child(action("document-replace-all", true)),
                )
        });
        let panel = surface.top(px(m.spacing[1])).right(px(m.spacing[3])).child(first.child(steps)).children(second);
        Some(panel.into_any_element())
    }
}
