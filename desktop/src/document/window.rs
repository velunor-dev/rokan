//! One editor window: title bar, notice, text, status bar and the question before changes are lost.
//!
//! One save runs at a time. Another one asked for meanwhile is only noted (`again`) and takes the text as it is when the
//! first one has ended well. `leaving` closes the window once everything is saved; a failed save, a second thought and a
//! lock call that off. Nothing is loaded again while a save runs, as it takes its text before the core hears of it.
//! Locked, the window draws the lock screen alone and its title is the app's. The editor stays with its text and undo
//! steps, outside the view and accessibility trees, and nothing here answers but the button.
use super::{
    Close, ClosePanel, Find, GoTo, Next, Previous, Replace, Save, Windows,
    find::Panel,
    highlight::{Highlighter, Paint},
    text::{Loaded, Seek},
};
use crate::{
    bridge::{Models, Store},
    main_window, shortcuts,
    theme::{Theme, ThemeColorName::*},
    titlebar::TitleBar,
    ui::{self, ButtonKind, ControlSize},
};
use gpui_kit::{
    Action, AnyElement, App, AppContext as _, Context, Entity, EntityInputHandler as _, FocusHandle, Window,
    base::{
        TestSupportExt as _,
        input::{Cut, EditorState, InputBaseState, InputEvent, InputModeKind, MoveToEnd, MoveToStart},
    },
    div,
    prelude::*,
    px,
};
use rokan_app::{
    app::{App as Core, AppError, AppPage, ModelId},
    documents::{Document, DocumentProblem, DocumentState, DocumentStatus, PartAt},
    files::FilesPlace,
    i18n::{label_args, t},
    icons::Icon,
};
use rokan_term::palette::Palette;
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Body {
    Text,
    Binary,
    Failed,
    Locked,
}

#[derive(Clone)]
enum Question {
    Close,
    Reload(Option<String>),
}

pub(crate) struct DocumentWindow {
    pub(super) store: Entity<Store>,
    file: (FilesPlace, String),
    pub(super) document: Arc<Document>,
    pub(super) state: DocumentState,
    pub(super) body: Body,
    pub(super) editor: Entity<EditorState>,
    pub(super) paint: Rc<RefCell<Paint>>,
    pub(super) loaded: Loaded,
    pub(super) panel: Option<Panel>,
    pub(super) problem: Option<String>,
    question: Option<(Question, ui::SheetLife)>,
    palette: Palette,
    change: u64,
    pub(super) saving: bool,
    again: bool,
    leaving: bool,
    wrap: bool,
    focus: FocusHandle,
}

/// The main window answers `A`. While it is in the tray and has no window, `alone` does.
fn forward<A: Action, F>(alone: fn(Arc<Core>) -> F, cx: &Context<DocumentWindow>) -> impl Fn(&A, &mut Window, &mut App) + 'static
where
    F: Future<Output = Result<(), AppError>> + 'static,
{
    cx.listener(move |s, action: &A, _, cx| {
        if main_window::current(cx).is_some() {
            let action = action.boxed_clone();
            return main_window::with(cx, |w, cx| w.dispatch_action(action, cx));
        }
        let work = alone(s.store.read(cx).core().clone());
        cx.spawn(async move |view, cx| {
            if let Err(error) = work.await {
                let _ = view.update(cx, |s, cx| {
                    s.problem = Some(error.to_string());
                    cx.notify()
                });
            }
        })
        .detach()
    })
}
async fn lock(core: Arc<Core>) -> Result<(), AppError> {
    if core.state().lock.password {
        core.lock().await
    }
    Ok(())
}

impl DocumentWindow {
    pub(super) fn new(document: Arc<Document>, file: (FilesPlace, String), store: Entity<Store>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = document.state();
        let editor = ui::code_editor::document_state(state.name.clone(), w, cx);
        let paint = Rc::<RefCell<Paint>>::default();
        let shared = paint.clone();
        editor.update(cx, |e, cx| {
            e.set_highlighter_factory(Rc::new(move |_| Some(Box::new(Highlighter(shared.clone())))), cx);
            e.focus(w, cx)
        });
        cx.subscribe(&editor, |s, _, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            if s.loaded.own > 0 {
                s.loaded.own -= 1
            } else {
                s.problem = None;
                s.change += 1;
                s.document.edited(s.change)
            }
            cx.notify()
        })
        .detach();
        cx.observe_in(&store, w, |s, _, w, cx| s.sync(w, cx)).detach();
        cx.subscribe_in(&store, w, |s, _, models: &Models, w, cx| {
            if models.0.contains(&ModelId::Documents) {
                s.sync(w, cx)
            }
        })
        .detach();
        crate::frame::follow(w, cx);
        cx.observe_window_bounds(w, |_, w, cx| cx.global_mut::<Windows>().1 = Some(w.window_bounds().get_bounds().size))
            .detach();
        cx.on_release(|s, cx| {
            cx.global_mut::<Windows>().0.remove(&s.document.id());
            ui::resume(false); // the Tab pressed here draws no ring in the next window
            s.document.close()
        })
        .detach();
        let view = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| view.update(cx, |s, cx| s.close(w, cx)).is_err());
        let palette = store.read(cx).core().settings().palette();
        let mut window = Self {
            store,
            file,
            document,
            state,
            body: Body::Text,
            editor,
            paint,
            loaded: Loaded::default(),
            panel: None,
            problem: None,
            question: None,
            palette,
            change: 0,
            saving: false,
            again: false,
            leaving: false,
            wrap: true,
            focus: cx.focus_handle(),
        };
        window.sync(w, cx);
        window
    }

    fn sync(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.state = self.document.state();
        let store = self.store.read(cx);
        let locked = store.boot().lock.locked || self.state.name.is_empty();
        self.palette = store.core().settings().palette();
        self.paint.borrow_mut().palette = self.palette.ansi.map(ui::code_editor::terminal_color);
        let body = match self.state.status {
            _ if locked => Body::Locked,
            DocumentStatus::Binary => Body::Binary,
            DocumentStatus::Failed { .. } => Body::Failed,
            _ => Body::Text,
        };
        let before = std::mem::replace(&mut self.body, body);
        if body != before {
            if body != Body::Text {
                self.close_panel(w, cx)
            }
            if locked {
                (self.question, self.leaving) = (None, false)
            }
            if before == Body::Locked {
                self.unlocked()
            }
            self.refocus(w, cx);
        }
        w.set_window_title(if locked { "Rokan" } else { &self.state.name });
        if !locked {
            self.load(w, cx)
        }
        cx.notify()
    }

    pub(super) fn refocus(&self, w: &mut Window, cx: &mut Context<Self>) {
        if self.body == Body::Text {
            self.editor.update(cx, |e, cx| e.focus(w, cx))
        } else {
            self.focus.focus(w, cx)
        }
    }

    // What is being composed is in the text already. Its end tells of the change, and `then` runs after that.
    pub(super) fn composed(&self, then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut composing = settle(&self.editor, w, cx);
        for input in self.panel.iter().flat_map(|panel| [Some(&panel.input), panel.with.as_ref()]).flatten() {
            composing |= settle(input, w, cx)
        }
        if composing {
            #[cfg(windows)]
            crate::os::ime::end(w);
            cx.defer_in(w, then)
        }
        composing
    }

    pub(crate) fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.composed(Self::close, w, cx) {
            return;
        }
        if !self.document.state().dirty {
            w.remove_window()
        } else if self.body == Body::Locked {
            self.unlock(cx)
        } else {
            self.ask(Question::Close, cx)
        }
    }

    fn ask(&mut self, question: Question, cx: &mut Context<Self>) {
        if self.question.as_ref().is_none_or(|(_, life)| life.closing()) {
            self.question = Some((question, ui::SheetLife::default()));
            cx.notify()
        }
    }

    // `Some(true)` saves, `Some(false)` gives the changes up.
    pub(super) fn answer(&mut self, save: Option<bool>, w: &mut Window, cx: &mut Context<Self>) {
        let Some((question, life)) = &mut self.question else { return };
        if !life.close(cx) {
            return;
        }
        match (question.clone(), save) {
            (_, None) => self.leaving = false,
            (Question::Close, Some(true)) => {
                self.leaving = true;
                self.save(false, w, cx)
            }
            (Question::Close, Some(false)) => w.remove_window(),
            (Question::Reload(_), _) if self.saving => {}
            (Question::Reload(encoding), _) => self.document.reload(encoding),
        }
    }

    fn unlock(&self, cx: &mut Context<Self>) {
        cx.defer(|cx| main_window::with(cx, |w, cx| crate::shell::raise(None, w, cx)))
    }

    pub(super) fn reload(&mut self, encoding: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let again = encoding.clone();
        if self.saving || self.composed(|s, w, cx| s.reload(again, w, cx), w, cx) {
            return;
        }
        if self.document.state().dirty {
            self.ask(Question::Reload(encoding), cx)
        } else {
            self.document.reload(encoding)
        }
    }

    pub(super) fn save(&mut self, overwrite: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            self.again = true;
            return;
        }
        if self.composed(move |s, w, cx| s.save(overwrite, w, cx), w, cx) {
            return;
        }
        if !self.document.state().dirty {
            if self.leaving {
                w.remove_window()
            }
            return;
        }
        self.saving = true;
        self.end_undo_step(w, cx);
        let (document, change, text) = (self.document.clone(), self.change, self.editor.read(cx).text().clone());
        cx.spawn_in(w, async move |this, cx| {
            let text = cx.background_spawn(async move { text.to_string() }).await;
            let saved = document.save(change, text, overwrite).await;
            let _ = this.update_in(cx, |s, w, cx| {
                s.saving = false;
                let again = std::mem::take(&mut s.again) || s.leaving;
                if !saved {
                    s.leaving = false
                } else if again {
                    s.save(false, w, cx)
                }
                cx.notify()
            });
        })
        .detach()
    }

    fn outside(&mut self, work: impl Future<Output = Result<(), AppError>> + 'static, w: &Window, cx: &mut Context<Self>) {
        self.problem = None;
        let guard = crate::lock::Guard::new(self.store.read(cx));
        cx.spawn_in(w, async move |this, cx| {
            let done = work.await;
            guard.apply(&this, cx, |s, cx| {
                s.problem = done.err().map(|error| error.to_string());
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }

    // The editor's own cut deletes the text whether or not it could be copied.
    fn cut(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let e = self.editor.read(cx);
        let mut ranges: Vec<_> = e.selections().into_iter().map(|(range, _)| range).filter(|range| !range.is_empty()).collect();
        if !e.is_editable() || ranges.is_empty() {
            return;
        }
        ranges.sort_by_key(|range| range.start);
        let texts: Vec<_> = ranges.into_iter().map(|range| e.text().slice(range).to_string()).collect();
        cx.stop_propagation();
        if ui::clipboard::write(texts.join("\n"), cx).is_ok() {
            self.editor.update(cx, |e, cx| e.replace("", w, cx))
        } else {
            self.problem = Some(t("ui-cloud-copy-failed"));
            cx.notify()
        }
    }

    fn bar(&self, theme: &Theme, w: &Window, cx: &Context<Self>) -> impl IntoElement {
        let m = &theme.metrics;
        let title = div().flex().items_center().min_w_0().h_full().gap(px(m.spacing[1])).pl(px(m.spacing[3]));
        let strong = |text: String| div().flex_none().max_w(px(m.detail_width)).truncate().font_weight(ui::SEMIBOLD).child(text);
        let (left, right) = if self.body == Body::Locked {
            (title.child(strong("Rokan".into())), div())
        } else {
            let state = &self.state;
            let left = title
                .relative()
                .child(strong(state.name.clone()))
                .when(state.dirty, |e| {
                    e.child(
                        div()
                            .id("document-unsaved")
                            .test_support()
                            .role(gpui_kit::Role::Image)
                            .aria_label(t("document-unsaved"))
                            .flex_none()
                            .size(px(m.spacing[1]))
                            .rounded_full()
                            .bg(theme.color(TextSecondary)),
                    )
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.color(TextSecondary))
                        .child(format!("{} · {}", state.host, state.dir)),
                )
                .child(TitleBar::drag(|drag| drag.absolute().inset_0()));
            let kind = if state.dirty { ButtonKind::Primary } else { ButtonKind::Secondary };
            let right = bar()
                .flex_none()
                .gap(px(m.spacing[1]))
                .pr(px(m.spacing[2]))
                .when(self.body == Body::Text, |e| {
                    e.child(
                        ui::icon_button(t("document-find"), Icon::MagnifyingGlass, ui::IconButtonSize::Toolbar)
                            .id("document-find")
                            .look(ui::IconLook::Tool)
                            .press()
                            .on_click(cx.listener(|s, _, w, cx| s.open_find(false, w, cx)))
                            .build(theme),
                    )
                })
                .when(state.editable, |e| {
                    e.child(
                        ui::button(t("ui-save"), kind, ControlSize::Compact)
                            .id("document-save")
                            .on_click(cx.listener(|s, _, w, cx| s.save(false, w, cx)))
                            .build(theme),
                    )
                });
            (left, right)
        };
        TitleBar::render(theme, crate::titlebar::captions(w, cx), w, left, right)
    }

    fn notice(&self, theme: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let m = &theme.metrics;
        let bar = bar()
            .flex_none()
            .min_h(px(m.h40))
            .px(px(m.spacing[3]))
            .gap(px(m.spacing[1]))
            .bg(theme.color(PanelRaised));
        let action = |name: &'static str, kind| ui::button(t(name), kind, ControlSize::Compact).id(name);
        // The core tells of a failure before `save` returns here, and an answer given in between would be lost with it.
        let bar = match self.state.problem.as_ref().filter(|_| !self.saving) {
            Some(DocumentProblem::Changed { message }) => bar
                .child(
                    ui::warning_with_color("document-changed", message.clone(), StatusWarn, theme)
                        .flex_1()
                        .min_w_0(),
                )
                .child(
                    action("document-reload", ButtonKind::Secondary)
                        .on_click(cx.listener(|s, _, w, cx| s.reload(None, w, cx)))
                        .build(theme),
                )
                .child(
                    action("ui-transfers-conflict-skip", ButtonKind::Secondary)
                        .on_click(cx.listener(|s, _, _, _| s.document.dismiss()))
                        .build(theme),
                )
                .child(
                    action("ui-transfers-conflict-overwrite", ButtonKind::Secondary)
                        .on_click(cx.listener(|s, _, w, cx| s.save(true, w, cx)))
                        .build(theme),
                ),
            Some(DocumentProblem::Failed { message }) => bar.child(ui::warning_text("document-failed", message.clone(), theme).flex_1().min_w_0()).child(
                action("ui-retry", ButtonKind::Secondary)
                    .on_click(cx.listener(|s, _, w, cx| s.save(false, w, cx)))
                    .build(theme),
            ),
            None => match (&self.problem, &self.state.read_only) {
                (Some(problem), _) => bar.child(ui::warning_text("document-problem", problem.clone(), theme).flex_1().min_w_0()).when(
                    self.body == Body::Text && self.state.partial,
                    |e| {
                        e.child(
                            action("ui-retry", ButtonKind::Secondary)
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.problem = None;
                                    s.sync(w, cx)
                                }))
                                .build(theme),
                        )
                    },
                ),
                (None, Some(reason)) => bar.child(ui::warning_with_color("document-read-only", reason.clone(), StatusWarn, theme)),
                _ => return None,
            },
        };
        Some(bar.into_any_element())
    }

    fn status(&self, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let (m, state) = (&theme.metrics, &self.state);
        let item = |label: &str, value: &str| {
            let text = value.to_owned();
            (!text.is_empty()).then(|| {
                div()
                    .id(label.to_owned())
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(text.clone())
                    .child(text)
            })
        };
        let button = |id: &'static str, label: String| ui::button(label, ButtonKind::Text, ControlSize::Compact).id(id);
        let progress = [&state.saving_text, &state.loading_text].into_iter().find(|text| !text.is_empty());
        let place = match progress {
            Some(progress) => item("document-progress", progress).map(IntoElement::into_any_element),
            None if state.partial => {
                let place = button("document-position", self.document.position_text(self.loaded.position));
                Some(place.on_click(cx.listener(|s, _, w, cx| s.open_goto(w, cx))).build(theme).into_any_element())
            }
            None => {
                let at = self.editor.read(cx).cursor_position();
                let [line, column] = [at.line, at.character].map(|at| (at + 1).to_string());
                let text = label_args("document-cursor".into(), [("line".into(), line), ("column".into(), column)].into());
                item("document-cursor", &text).map(IntoElement::into_any_element)
            }
        };
        let current = state.encodings.iter().position(|name| *name == state.encoding);
        let encodings = state.encodings.iter().enumerate().map(|(index, name)| {
            let (view, chosen) = (cx.weak_entity(), name.clone());
            ui::MenuItem::choice(name.clone(), Some(index) == current, move |w, cx| {
                let _ = view.update(cx, |s, cx| s.reload(Some(chosen.clone()), w, cx));
            })
        });
        let encodings = ui::menu(encodings.collect()).selected(current.unwrap_or(0));
        let trigger = ui::control("document-encoding", state.encoding.clone(), theme)
            .disabled(self.saving || state.saving || state.status != DocumentStatus::Ready)
            .child(state.encoding.clone());
        bar()
            .flex_none()
            .h(px(m.h24))
            .gap(px(m.spacing[2]))
            .px(px(m.spacing[2]))
            .bg(theme.color(Toolbar))
            .border_t(px(m.separator))
            .border_color(theme.color(Separator))
            .font_features(ui::numeric())
            .text_size(px(m.caption))
            .text_color(theme.color(TextSecondary))
            .children(place)
            .when(state.partial, |e| e.children(item("document-viewing", &t("ui-container-readonly"))))
            .child(div().flex_1())
            .child(
                button("document-wrap", t("document-wrap"))
                    .on(self.wrap)
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.wrap = !s.wrap;
                        let wrap = s.wrap;
                        s.editor.update(cx, |e, cx| e.set_soft_wrap(wrap, w, cx));
                        cx.notify()
                    }))
                    .build(theme),
            )
            .when(!state.encoding.is_empty(), |e| e.child(encodings.build("document-encodings", trigger, theme)))
            .children(item("document-ending", &state.line_ending))
            .children(item("document-language", &state.language))
    }

    fn screen(&self, title: String, detail: Option<&String>, buttons: impl IntoElement, theme: &Theme) -> AnyElement {
        let m = &theme.metrics;
        let glyph = (self.body == Body::Locked).then_some(Icon::Lock);
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(m.spacing[3]))
            .child(ui::empty_state(glyph, title, detail.map(|detail| (detail.clone().into(), m.detail_max)), theme))
            .child(buttons)
            .into_any_element()
    }

    fn content(&self, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let button = |id: &'static str, label: &str, kind| ui::button(t(label), kind, ControlSize::Regular).id(id);
        match &self.state.status {
            _ if self.body == Body::Locked => {
                let unlock = button("document-unlock", "ui-lock-unlock", ButtonKind::Secondary)
                    .on_click(cx.listener(|s, _, _, cx| s.unlock(cx)))
                    .build(theme);
                self.screen(t("ui-lock-title"), None, unlock, theme)
            }
            DocumentStatus::Failed { message } => {
                let retry = button("document-retry", "ui-retry", ButtonKind::Primary)
                    .on_click(cx.listener(|s, _, _, _| s.document.reload(None)))
                    .build(theme);
                self.screen(message.clone(), None, retry, theme)
            }
            DocumentStatus::Binary => {
                let external = button("document-external", "ui-files-action-open-external", ButtonKind::Secondary)
                    .on_click(cx.listener(|s, _, w, cx| {
                        let store = s.store.read(cx);
                        let (files, app) = (store.features.files.clone(), store.settings().editor_app.clone());
                        let (place, row) = s.file.clone();
                        let work = files.read(cx).edit(place, row, app);
                        s.outside(work, w, cx)
                    }))
                    .build(theme);
                let download = button("document-download", "ui-files-download", ButtonKind::Secondary)
                    .on_click(cx.listener(|s, _, w, cx| {
                        let files = s.store.read(cx).features.files.clone();
                        let (place, row) = s.file.clone();
                        let work = files.read(cx).download(place, vec![row]);
                        s.outside(work, w, cx)
                    }))
                    .build(theme);
                let buttons = div().flex().gap(px(theme.metrics.spacing[1])).child(external).child(download);
                self.screen(t("document-binary"), Some(&self.state.size_text), buttons, theme)
            }
            _ => {
                let numbers = match self.state.partial {
                    true => (self.loaded.above, self.state.size.checked_ilog10().unwrap_or(0) as usize),
                    false => (Some(0), 0),
                };
                let edge = |end: bool| {
                    move |s: &mut Self, w: &mut Window, cx: &mut Context<Self>| {
                        s.loaded.seek = None;
                        cx.notify();
                        if s.state.partial && !s.at_edge(end) {
                            let at = match end {
                                true => PartAt::Before { offset: s.state.size },
                                false => PartAt::From { offset: 0 },
                            };
                            s.seek(Seek::Part(at), w, cx);
                            cx.stop_propagation()
                        }
                    }
                };
                let (head, tail) = (edge(false), edge(true));
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .capture_action(cx.listener(|s, _: &Cut, w, cx| s.cut(w, cx)))
                    .capture_action(cx.listener(move |s, _: &MoveToStart, w, cx| head(s, w, cx)))
                    .capture_action(cx.listener(move |s, _: &MoveToEnd, w, cx| tail(s, w, cx)))
                    .child(ui::code_editor::document_editor(&self.editor, &self.palette, numbers, theme))
                    .into_any_element()
            }
        }
    }

    fn dialog(&self, theme: &Theme, cx: &Context<Self>) -> Option<ui::Modal> {
        let (question, life) = self.question.as_ref()?;
        let closes = matches!(question, Question::Close);
        let title = label_args("document-close-title".into(), [("name".into(), self.state.name.clone())].into());
        let action = t(if closes { "ui-save" } else { "document-discard" });
        let mut dialog = ui::confirm_dialog(title, t("document-close-note"), action, !closes).life(*life);
        if closes {
            dialog = dialog.alternative(
                ui::button(t("document-discard"), ButtonKind::Danger, ControlSize::Regular)
                    .id("document-discard")
                    .disabled(life.closing())
                    .on_click(cx.listener(|s, _, w, cx| s.answer(Some(false), w, cx)))
                    .build(theme),
            )
        }
        let reply = cx.listener(move |s, yes: &bool, w, cx| s.answer(yes.then_some(closes), w, cx));
        let ended = cx.listener(|s, _: &(), _, _| s.question = s.question.take_if(|(_, life)| !life.closing()));
        Some(dialog.build(theme, reply).after_exit(ended).dimmed())
    }
}

fn settle<M: InputModeKind>(input: &Entity<InputBaseState<M>>, w: &mut Window, cx: &mut App) -> bool {
    let composing = input.read(cx).is_composing();
    if composing {
        input.update(cx, |input, cx| input.unmark_text(w, cx))
    }
    composing
}

// A press on a button here leaves the keyboard in the text.
pub(super) fn bar() -> gpui_kit::Div {
    div().flex().items_center().capture_any_mouse_down(|_, w, _| w.prevent_default())
}

impl Render for DocumentWindow {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(windows)]
        crate::os::ime::follow_focus(w, cx);
        cx.defer_in(w, |s, w, cx| s.follow(w, cx));
        let store = self.store.read(cx);
        let theme = store.theme();
        let mut root = crate::shell::frame(store)
            .key_context("Document")
            .track_focus(&self.focus)
            .on_action(cx.listener(|s, _: &Close, w, cx| s.close(w, cx)))
            .on_action(|_: &shortcuts::Quit, _, cx| cx.defer(crate::quit::exit))
            .on_action(forward::<shortcuts::Lock, _>(lock, cx))
            .child(self.bar(theme, w, cx));
        if self.body != Body::Locked && self.question.is_none() {
            root = root
                .on_action(cx.listener(|s, _: &Save, w, cx| s.save(false, w, cx)))
                .on_action(cx.listener(|s, _: &Find, w, cx| s.open_find(false, w, cx)))
                .on_action(cx.listener(|s, _: &Replace, w, cx| s.open_find(true, w, cx)))
                .on_action(cx.listener(|s, _: &Next, w, cx| s.step(true, w, cx)))
                .on_action(cx.listener(|s, _: &Previous, w, cx| s.step(false, w, cx)))
                .on_action(cx.listener(|s, _: &GoTo, w, cx| s.open_goto(w, cx)))
                .on_action(cx.listener(|s, _: &ClosePanel, w, cx| s.close_panel(w, cx)))
                .on_action(forward::<shortcuts::ZoomIn, _>(|core| async move { core.settings().zoom_in().await }, cx))
                .on_action(forward::<shortcuts::ZoomOut, _>(|core| async move { core.settings().zoom_out().await }, cx))
                .on_action(forward::<shortcuts::ZoomReset, _>(|core| async move { core.settings().zoom_reset().await }, cx))
                .on_action(|_: &shortcuts::Settings, _, cx| main_window::with(cx, |w, cx| crate::shell::raise(Some(AppPage::Settings), w, cx)))
        }
        if self.body != Body::Locked {
            root = root.children(self.notice(theme, cx))
        }
        let body = div()
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .child(self.content(theme, cx))
            .children(self.panel_view(theme, cx));
        let root = root
            .child(body)
            .when(matches!(self.body, Body::Text), |e| e.child(self.status(theme, cx)))
            .children(self.dialog(theme, cx));
        crate::frame::draw(root, theme, w)
    }
}
