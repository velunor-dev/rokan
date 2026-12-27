//! FormDialog widths from RokanViews/Components/Dialogs.swift at 100% scale. Configuration follows h32 / 32 instead of scale.
//! A focused field that leaves the layout hands focus to the dialog's first input, or its root when it has none, or Esc
//! and Tab would dispatch from the window root. On close, a focus that is no longer rendered counts as none, so the
//! trigger gets it back.
//! Initial focus belongs to the dialog: while its popup is painted, the shared text fields and code editors claim the
//! dialog's first-input slot in drawing order, and only where they show inside the content mask, so rows a list only
//! measures or draws past its viewport never claim. A field mounts its claim only when editable and rendered inside a
//! popup, whose slot stack stays open through its layout, prepaint and paint, so fields elsewhere render as before. A
//! button marked `initial()` takes the slot over any field. On
//! the first frame that has a claim while the root holds focus, the dialog moves focus to that input, selecting a
//! single-line field's text. It does so at most once per presentation, and not after the user has scrolled or pressed
//! the mouse in it, so scrolling an input into view, section switches and new content never move focus. A frame
//! without a claim keeps the last one, as a composited scroll layer repaints none of its fields. The focus state is
//! keyed by the dialog's motion id, else its layer within its view, so a view that presents the next prompt in place
//! starts afresh. The trigger to restore is kept apart, keyed by the layer alone, so a retitled dialog or one replaced
//! in place still hands focus back to what opened the first. A dialog that opens with focus inside the last dialog at
//! the same stack depth replaced it, even from another view, and takes over that dialog's trigger, as does one that opens
//! above a dialog playing its exit (Triggers, by depth; a RefCell so recording it each frame invalidates nothing).
//! A dialog that a page draws itself (the vault of the settings) has layer 0 and the sheets count from 1, as the editor's
//! shortcut opens it above such a dialog.
//! What the shell draws over the sheet stack (the transfer conflict, the authentication prompts, the quit question, in that
//! order) says so with above(rank): its layer counts from past the last sheet and the dialog nested in it, so it is never
//! taken for a replacement of a sheet and gives focus back to the dialog below. When the trigger is gone or no longer drawn,
//! focus goes to the uppermost dialog left, and once the window's last Modal is gone to the page (Shell::uncovered, two
//! deferred turns later, so that a trigger released with it goes first).
//! Dialogs live in the room below the title bar, whose drag area and caption buttons sit above every dialog: the host
//! centres them there, and dialogs that size themselves to the window measure room() instead of the viewport. The room
//! starts one window margin (spacing[4]) above the title bar's bottom edge, so a dialog that keeps that margin from the
//! room's edges, as the tall ones do, meets the title bar instead of leaving a second gap under it.
//! A dialog that fits the window scrolls only on the axes the window is short of: GPUI turns a plain wheel into
//! horizontal scrolling only in an area that scrolls one axis.
//! Every Modal owns its enter and exit: it samples motion::popover under its motion id, so each appearance animates in,
//! and while its SheetLife is closing it animates out; when the exit reaches zero opacity it runs the on_exit hook, for a
//! dialog inside a view that stays, or else removes its own view from the sheet stack (sheet::remove, only that view)
//! and then runs the after_exit hook, if any.
//! Either runs once per exit, on a deferred turn, and is skipped if the view sat in the sheet stack and has left it since,
//! so a hook whose owner closes the sheet asynchronously is not called again on every frame until it goes. Every dialog,
//! at any layer, keeps its dialog layer and focus until the exit ends and then draws nothing, which releases its trigger
//! state and hands focus back, so a key pressed during the exit never reaches the trigger (a terminal under a closing
//! link confirmation would otherwise take a second Enter).
//! A sheet that sheet::close marks leaving animates out the same way and then removes its view; its hooks run only when
//! its own SheetLife closed it, as the owner already dropped a sheet it left. Live counts each view's Modals, with the window they show in, so close can
//! drop a view that shows none at once, and a leaving view whose last Modal stops rendering (its data went with the store)
//! is removed instead of lingering unseen.
//! Every Modal's backdrop occludes, so nothing behind its layer takes hover or clicks, not even a trigger's tooltip.
//! A closing Modal is inert, as a native sheet is while it dismisses: an occluding layer over its popup takes clicks,
//! hover and scrolling, Enter and Esc no longer reply, and focus inside its content moves to the dialog root, since key
//! bindings act on the focused element before any listener could stop them.
//! A confirmation that is `disabled` takes no Enter either, one that is `busy` takes no answer at all, and one that
//! knows its `room` scrolls its text and detail, so its buttons stay in view.
//! Page Up and Page Down scroll the content of a dialog that names its scroll handle (`pages`, and `room`). The focus may be
//! on the dialog itself, whose keys never reach what is inside it, so an element around it listens. It comes last: a control
//! that uses these keys keeps them.
//! A form dialog draws a line above its buttons unless its frame is `Open`. One whose frame is `Locked` has no close button, as only
//! its own buttons end it; its reply has to ignore Escape.
//! desktop/clippy.toml forbids base::Dialog::new outside Modal, and motion::popup and sheet::remove outside the layer.
use super::*;
use gpui_kit::{AnyElement, Div, FocusHandle, KeyDownEvent, ScrollHandle, WeakFocusHandle};
use rokan_app::theme::MotionTokens;
use std::rc::Rc;

pub const FORM_COMPACT: f32 = 448.;
const PAGE: f32 = 0.9;
pub const FORM_SMALL: f32 = 560.;
pub const FORM_CONFIGURATION: f32 = 684.;
pub const FORM_MEDIUM: f32 = 768.;
pub const FORM_READER: f32 = 896.;
pub const FORM_LARGE: f32 = 960.;

#[derive(Clone, Copy, Default)]
pub struct SheetLife {
    closing: bool,
}
impl SheetLife {
    pub fn exiting(closing: bool) -> Self {
        Self { closing }
    }
    pub fn closing(self) -> bool {
        self.closing
    }
    pub fn close<V: 'static>(&mut self, cx: &mut Context<V>) -> bool {
        if self.closing {
            return false;
        }
        self.closing = true;
        cx.notify();
        true
    }
}

pub struct ConfirmDialog {
    title: SharedString,
    description: SharedString,
    action: SharedString,
    danger: bool,
    life: SheetLife,
    exit: Option<Listener<()>>,
    detail: Option<Div>,
    alternative: Option<ButtonFace>,
    compact_text: bool,
    single: bool,
    cancel_first: bool,
    disabled: bool,
    busy: bool,
    room: Option<(gpui_kit::Pixels, ScrollHandle)>,
    layer: usize,
}
pub fn confirm_dialog(title: impl Into<SharedString>, description: impl Into<SharedString>, action: impl Into<SharedString>, danger: bool) -> ConfirmDialog {
    ConfirmDialog {
        title: title.into(),
        description: description.into(),
        action: action.into(),
        danger,
        life: SheetLife::default(),
        exit: None,
        detail: None,
        alternative: None,
        compact_text: false,
        single: false,
        cancel_first: false,
        disabled: false,
        busy: false,
        room: None,
        layer: 0,
    }
}
impl ConfirmDialog {
    pub(crate) fn life(mut self, life: SheetLife) -> Self {
        self.life = life;
        self
    }
    pub(crate) fn on_exit(mut self, exit: impl Fn(&(), &mut Window, &mut App) + 'static) -> Self {
        self.exit = Some(Rc::new(exit));
        self
    }
    pub(crate) fn compact_text(mut self) -> Self {
        self.compact_text = true;
        self
    }
    pub(crate) fn detail(mut self, detail: Div) -> Self {
        self.detail = Some(detail);
        self
    }
    pub(crate) fn alternative(mut self, button: ButtonFace) -> Self {
        self.alternative = Some(button);
        self
    }
    pub(crate) fn cancel_first(mut self) -> Self {
        self.cancel_first = true;
        self
    }
    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub(crate) fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }
    pub(crate) fn room(mut self, height: gpui_kit::Pixels, content: &ScrollHandle) -> Self {
        self.room = Some((height, content.clone()));
        self
    }
    pub fn single(mut self) -> Self {
        self.single = true;
        self
    }
    pub(crate) fn layered(mut self) -> Self {
        self.layer = 1;
        self
    }

    fn confirm_kind(&self) -> ButtonKind {
        if self.danger { ButtonKind::Danger } else { ButtonKind::Primary }
    }
    pub fn build(self, t: &Theme, reply: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Modal {
        let m = &t.metrics;
        let (busy, disabled) = (self.busy, self.disabled);
        let reply = Rc::new(move |confirmed: &bool, w: &mut Window, cx: &mut App| {
            if !(busy || disabled && *confirmed) {
                reply(confirmed, w, cx)
            }
        });
        let exiting = self.life.closing() || busy;
        let button_for = |id: &'static str, title: SharedString, kind, confirmed| {
            let reply = reply.clone();
            let b = button(title, kind, ControlSize::Regular)
                .id(id)
                .disabled(exiting || confirmed && self.disabled)
                .on_click(move |_, w, cx| reply(&confirmed, w, cx));
            let b = if confirmed { b } else { b.own_enter() };
            match (self.cancel_first, confirmed) {
                (true, true) => b.no_return().build(t),
                (true, false) => b.build(t).initial(),
                _ => b.build(t),
            }
        };
        let confirm = button_for("dialog-confirm", self.action.clone(), self.confirm_kind(), true);
        let cancel = button_for(
            "dialog-cancel",
            rokan_app::i18n::label("ui-cancel".into()).into(),
            if self.danger { ButtonKind::Primary } else { ButtonKind::Secondary },
            false,
        );
        let description = div()
            .debug_selector(|| "dialog-text".into())
            .mt(px(m.spacing[1]))
            .min_h(px(m.h20))
            .text_size(px(m.body))
            .text_color(t.color(TextSecondary))
            .when(self.compact_text, |e| e.line_height(px(m.spacing[3])))
            .child(self.description);
        let detail = self.detail.map(|detail| detail.mt(px(m.spacing[2])));
        let popup = floating(t)
            .debug_selector(|| "confirm-dialog".into())
            .flex()
            .flex_col()
            .p(px(m.spacing[4]))
            .child(alert_heading(self.title.clone(), t));
        let popup = match &self.room {
            Some((room, content)) => popup.max_h(*room).child(
                scroll(
                    "dialog-content",
                    div().min_h_0().mx(px(-m.spacing[1])).px(px(m.spacing[1])),
                    ScrollAxis::Vertical,
                )
                .handle(content)
                .child(description)
                .children(detail),
            ),
            None => popup.child(description).children(detail),
        };
        let popup = popup.child(
            div()
                .flex()
                .justify_end()
                .gap(px(m.spacing[if self.danger { 5 } else { 1 }]))
                .mt(px(m.spacing[4]))
                .items_center()
                .when_some(self.alternative, |row, button| row.child(own_enter(div()).child(button)).child(div().flex_1()))
                .when(!self.single, |row| row.child(cancel))
                .child(confirm),
        );
        Modal {
            default: !self.danger,
            layer: self.layer,
            life: self.life,
            removes: self.exit.is_none(),
            exit: self.exit,
            width: Some(FORM_COMPACT * m.scale),
            content: self.room.map(|(_, content)| content),
            ..form_popup(self.title, popup, reply, t)
        }
    }
}
#[derive(IntoElement)]
pub struct Modal {
    key: Option<ElementId>,
    dimmed: bool,
    scrim: f32,
    above: bool,
    covered: bool,
    fit: Option<gpui_kit::Size<gpui_kit::Pixels>>,
    top: f32,
    title: SharedString,
    popup: Div,
    reply: Listener<bool>,
    default: bool,
    layer: usize,
    motion: MotionTokens,
    width: Option<f32>,
    life: SheetLife,
    exit: Option<Listener<()>>,
    removes: bool,
    content: Option<ScrollHandle>,
}
pub(crate) fn sheet_backdrop(opacity: f32) -> Div {
    div().size_full().debug_selector(|| "sheet-scrim".into()).bg(gpui_kit::black().opacity(opacity))
}
impl Modal {
    pub(crate) fn dimmed(mut self) -> Self {
        self.dimmed = true;
        self
    }
    pub(crate) fn cancel_on_enter(mut self) -> Self {
        self.default = false;
        self
    }
    pub(crate) fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }
    pub(crate) fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.key = Some(id.into());
        self
    }
    pub(crate) fn life(mut self, life: SheetLife) -> Self {
        self.life = life;
        self
    }
    pub(crate) fn on_exit(mut self, exit: impl Fn(&(), &mut Window, &mut App) + 'static) -> Self {
        self.exit = Some(Rc::new(exit));
        self.removes = false;
        self
    }
    pub(crate) fn after_exit(mut self, exit: impl Fn(&(), &mut Window, &mut App) + 'static) -> Self {
        self.exit = Some(Rc::new(exit));
        self
    }
    pub(crate) fn layer(mut self, layer: usize) -> Self {
        self.layer = layer;
        self
    }
    pub(crate) fn above(mut self, rank: usize) -> Self {
        self.above = true;
        self.layer(rank)
    }
    pub(crate) fn covered(mut self, covered: bool) -> Self {
        self.covered = covered;
        self
    }
    pub(crate) fn pages(mut self, content: &ScrollHandle) -> Self {
        self.content = Some(content.clone());
        self
    }
    pub(crate) fn fit_window(mut self, min: gpui_kit::Size<gpui_kit::Pixels>) -> Self {
        self.fit = Some(min);
        self
    }
}
#[allow(clippy::disallowed_methods)]
fn exit(view: gpui_kit::EntityId, hook: Option<Listener<()>>, removes: bool, w: &mut Window, cx: &mut App) {
    let staged = crate::sheet::presented(view, w, cx);
    w.defer(cx, move |w, cx| {
        if staged && !crate::sheet::presented(view, w, cx) {
            return;
        }
        if removes {
            crate::sheet::remove(view, w, cx)
        }
        if let Some(hook) = &hook {
            hook(&(), w, cx);
            cx.notify(view)
        }
    })
}
impl RenderOnce for Modal {
    #[allow(clippy::disallowed_methods)]
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = self.key.unwrap_or_else(|| ("modal", self.layer).into());
        let view = w.current_view();
        let leaving = crate::sheet::leaving(view, w, cx);
        let owned = self.life.closing();
        let closing = owned || leaving;
        let sample = motion::popover(&key, !closing, self.motion, w, cx);
        let ended = w.use_keyed_state(ElementId::NamedChild(key.clone().into(), "exit".into()), cx, |w, cx| {
            if !cx.has_global::<Live>() {
                cx.set_global(Live::default())
            }
            let handle = w.window_handle();
            let window = handle.window_id();
            cx.global::<Live>().0.borrow_mut().entry(view).or_insert((window, 0)).1 += 1;
            // The window may be gone by then.
            cx.on_release(move |_: &mut bool, cx| {
                let mut live = cx.global::<Live>().0.borrow_mut();
                let last = live.get_mut(&view).is_some_and(|(_, count)| {
                    *count -= 1;
                    *count == 0
                });
                if !last {
                    return;
                }
                live.remove(&view);
                drop(live);
                let _ = handle.update(cx, |_, w, cx| {
                    if crate::sheet::leaving(view, w, cx) {
                        exit(view, None, true, w, cx)
                    }
                    if !any_dialog(window, cx)
                        && let Some(shell) = crate::sheet::root(w, cx)
                    {
                        w.defer(cx, |w, cx| {
                            w.defer(cx, move |w, cx| shell.update(cx, |s, cx| s.uncovered(w, cx)));
                        })
                    }
                });
            })
            .detach();
            false
        });
        let gone = closing && sample.opacity == 0.;
        if gone != *ended.read(cx) {
            ended.update(cx, |ended, _| *ended = gone);
            if gone {
                exit(view, self.exit.filter(|_| owned), self.removes || leaving, w, cx)
            }
        } else if gone && leaving {
            exit(view, None, true, w, cx)
        }
        let popup = self
            .popup
            .opacity(sample.opacity)
            .top(px(sample.offset))
            .when_some(self.width, |e, width| e.w(px(width * sample.scale)))
            .when(closing, |e| e.child(div().absolute().inset_0().occlude()));
        let (index, top) = crate::sheet::root(w, cx)
            .and_then(|shell| {
                let shell = shell.read(cx);
                let sheets = shell.underlays.len() + usize::from(shell.sheet.is_some());
                if self.above {
                    return Some((sheets + usize::from(shell.importer.is_some()) + 2, true));
                }
                shell
                    .underlays
                    .iter()
                    .chain(&shell.sheet)
                    .position(|v| v.entity_id() == w.current_view())
                    .map(|i| (i + 1, i + 1 == sheets))
                    .or(Some((0, sheets == 0)))
            })
            .unwrap_or((0, true));
        let depth = index + self.layer;
        if gone {
            if let Some(triggers) = cx.try_global::<Triggers>()
                && let Some(held) = triggers.0.borrow_mut().get_mut(&depth)
            {
                held.2 = true
            }
            return div().into_any_element();
        }
        let trigger = w.use_keyed_state(("modal-trigger", self.layer), cx, |w, cx| {
            let focused = w.focused(cx);
            let replaced = cx.try_global::<Triggers>().zip(focused.as_ref()).and_then(|(triggers, focused)| {
                triggers.0.borrow().iter().find_map(|(at, (root, previous, closing))| {
                    let left = (*at == depth || *closing) && root.upgrade()?.contains(focused, w);
                    left.then(|| previous.clone())
                })
            });
            let previous = replaced.unwrap_or_else(|| focused.map(|handle| handle.downgrade()));
            let navigating = focus::pause(w, cx);
            cx.on_release_in(w, move |trigger: &mut Trigger, w, cx| {
                let (root, previous) = trigger.clone();
                w.defer(cx, move |w, cx| {
                    let previous = previous.and_then(|handle| handle.upgrade());
                    if w.focused(cx).is_none_or(|f| !f.is_rendered(w) || root.is_some_and(|root| root.contains(&f, w)))
                        && let Some(target) = previous.clone().filter(|h| h.is_rendered(w)).or_else(|| uppermost(w, cx)).or(previous)
                    {
                        target.focus(w, cx);
                        focus::resume(navigating && focus::keyboard_input(w));
                        w.refresh()
                    }
                });
            })
            .detach();
            (None, previous)
        });
        let state = w.use_keyed_state(key, cx, |w, cx| {
            let root: FocusHandle = cx.focus_handle();
            cx.on_focus_lost(w, |dialog: &mut DialogFocus, w, cx| {
                if w.focus_lost_restore_target(cx).is_some_and(|target| dialog.root.contains(&target, w)) {
                    match &dialog.first {
                        Some((input, first)) if input.is_rendered(w) => first(w, cx),
                        _ => dialog.root.focus(w, cx),
                    }
                }
            })
            .detach();
            root.focus(w, cx);
            DialogFocus {
                root,
                first: None,
                settled: false,
            }
        });
        let focus = state.read(cx).root.clone();
        if closing
            && let Some(focused) = w.focused(cx)
            && focused != focus
            && focus.contains(&focused, w)
        {
            focus.focus(w, cx)
        }
        let previous = trigger.update(cx, |trigger, _| {
            trigger.0 = Some(focus.clone());
            trigger.1.clone()
        });
        if !cx.has_global::<Triggers>() {
            cx.set_global(Triggers::default())
        }
        cx.global::<Triggers>().0.borrow_mut().insert(depth, (focus.downgrade(), previous, closing));
        let cancel = self.reply.clone();
        let (viewport, insets) = (room(w, self.top), crate::frame::insets(w));
        let axis = self.fit.and_then(|min| match (viewport.width < min.width, viewport.height < min.height) {
            (true, true) => Some(ScrollAxis::Both),
            (true, false) => Some(ScrollAxis::Horizontal),
            (false, true) => Some(ScrollAxis::Vertical),
            (false, false) => None,
        });
        let popup = match axis {
            Some(axis) => scroll(("dialog-viewport", self.layer), div().max_w(viewport.width).max_h(viewport.height), axis)
                .child(popup)
                .into_any_element(),
            None => popup.into_any_element(),
        };
        let dialog = base::Dialog::new(cx)
            .pt(insets.top + px(self.top))
            .pb(insets.bottom)
            .layer(index + self.layer, top && !self.covered)
            .focus_handle(focus)
            .accessibility_label(self.title)
            .backdrop(
                div()
                    .size_full()
                    .pt(insets.top)
                    .pr(insets.right)
                    .pb(insets.bottom)
                    .pl(insets.left)
                    .when(self.dimmed, |e| {
                        e.child(crate::frame::round(sheet_backdrop(self.scrim * sample.opacity), crate::frame::corners(w)))
                    })
                    .occlude(),
            )
            .close_on_backdrop_press(false)
            .on_ok(move |_, w, cx| {
                if !closing {
                    (self.reply)(&self.default, w, cx)
                }
                true
            })
            .on_cancel(move |_, w, cx| {
                if !closing {
                    cancel(&false, w, cx)
                }
                true
            })
            .popup(FirstInput { popup, state });
        match self.content.filter(|_| !closing) {
            Some(content) => div()
                .absolute()
                .on_key_down(move |e, _, cx| turn(&content, e, view, cx))
                .child(dialog)
                .into_any_element(),
            None => dialog.into_any_element(),
        }
    }
}
fn turn(content: &ScrollHandle, e: &KeyDownEvent, view: gpui_kit::EntityId, cx: &mut App) {
    let page = match e.keystroke.key.as_str() {
        "pageup" => PAGE,
        "pagedown" => -PAGE,
        _ => return,
    };
    if e.keystroke.modifiers.modified() {
        return;
    }
    let mut offset = content.offset();
    offset.y = (offset.y + content.bounds().size.height * page).clamp(-content.max_offset().y, px(0.));
    content.set_offset(offset);
    cx.stop_propagation();
    cx.notify(view)
}

struct DialogFocus {
    root: FocusHandle,
    first: Option<Claim>,
    settled: bool,
}
type Claim = (FocusHandle, Rc<dyn Fn(&mut Window, &mut App)>);
#[derive(Default)]
struct Claims(Vec<Option<Claim>>);
type Trigger = (Option<FocusHandle>, Option<WeakFocusHandle>);
#[derive(Default)]
struct Live(std::cell::RefCell<std::collections::HashMap<gpui_kit::EntityId, (gpui_kit::WindowId, usize)>>);
impl gpui_kit::Global for Live {}
pub(crate) fn dialog_room(w: &Window, t: &Theme) -> gpui_kit::Size<gpui_kit::Pixels> {
    room(w, t.metrics.h44 - t.metrics.spacing[4])
}
fn room(w: &Window, title: f32) -> gpui_kit::Size<gpui_kit::Pixels> {
    let viewport = crate::frame::inner_size(w);
    gpui_kit::size(viewport.width, viewport.height - px(title))
}
pub(crate) fn any_dialog(window: gpui_kit::WindowId, cx: &App) -> bool {
    cx.try_global::<Live>().is_some_and(|live| live.0.borrow().values().any(|(w, _)| *w == window))
}
pub(crate) fn shows_dialog(view: gpui_kit::EntityId, cx: &App) -> bool {
    cx.try_global::<Live>().is_some_and(|live| live.0.borrow().contains_key(&view))
}
type Held = (WeakFocusHandle, Option<WeakFocusHandle>, bool);
#[derive(Default)]
struct Triggers(std::cell::RefCell<std::collections::HashMap<usize, Held>>);
impl gpui_kit::Global for Triggers {}
fn uppermost(w: &Window, cx: &App) -> Option<FocusHandle> {
    let triggers = cx.try_global::<Triggers>()?.0.borrow();
    let drawn = triggers
        .iter()
        .filter_map(|(depth, (root, ..))| Some((depth, root.upgrade().filter(|root| root.is_rendered(w))?)));
    drawn.max_by_key(|(depth, _)| **depth).map(|(_, root)| root)
}
impl gpui_kit::Global for Claims {}

pub(crate) fn first_input<F: Fn(&mut Window, &mut App) + 'static>(input: FocusHandle, editable: bool, focus: F, cx: &App) -> Option<impl IntoElement + use<F>> {
    claim_focus(input, editable, false, focus, cx)
}
pub(super) fn claim_focus<F: Fn(&mut Window, &mut App) + 'static>(
    input: FocusHandle,
    editable: bool,
    priority: bool,
    focus: F,
    cx: &App,
) -> Option<impl IntoElement + use<F>> {
    let claimable = editable && cx.try_global::<Claims>().is_some_and(|claims| !claims.0.is_empty());
    claimable.then(|| {
        gpui_kit::canvas(
            |_, _, _| {},
            move |bounds, _, w, cx| {
                if w.content_mask().bounds.intersects(&bounds)
                    && let Some(slot) = cx.global_mut::<Claims>().0.last_mut()
                    && (priority || slot.is_none())
                {
                    *slot = Some((input, Rc::new(focus)))
                }
            },
        )
        .absolute()
        .inset_0()
    })
}

#[derive(IntoElement, Clone)]
pub(crate) struct FirstTabStop(pub FocusHandle);
impl FirstTabStop {
    pub(crate) fn focus(&self, w: &mut Window, cx: &mut App) {
        self.0.focus(w, cx);
        w.focus_next(cx)
    }
}
impl RenderOnce for FirstTabStop {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .children(first_input(self.0.clone(), true, move |w, cx| self.focus(w, cx), cx))
    }
}

struct FirstInput {
    popup: AnyElement,
    state: Entity<DialogFocus>,
}
impl gpui_kit::Element for FirstInput {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&gpui_kit::GlobalElementId>,
        _: Option<&gpui_kit::InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (gpui_kit::LayoutId, ()) {
        cx.default_global::<Claims>().0.push(None);
        let layout = self.popup.request_layout(w, cx);
        cx.global_mut::<Claims>().0.pop();
        (layout, ())
    }
    fn prepaint(
        &mut self,
        _: Option<&gpui_kit::GlobalElementId>,
        _: Option<&gpui_kit::InspectorElementId>,
        _: gpui_kit::Bounds<gpui_kit::Pixels>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        cx.default_global::<Claims>().0.push(None);
        self.popup.prepaint(w, cx);
        cx.global_mut::<Claims>().0.pop();
    }
    fn paint(
        &mut self,
        _: Option<&gpui_kit::GlobalElementId>,
        _: Option<&gpui_kit::InspectorElementId>,
        bounds: gpui_kit::Bounds<gpui_kit::Pixels>,
        _: &mut (),
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        if !self.state.read(cx).settled {
            let (scrolled, pressed) = (self.state.clone(), self.state.clone());
            w.on_mouse_event(move |e: &gpui_kit::ScrollEvent, phase, _, cx| {
                if phase.capture() && bounds.contains(&e.position) {
                    scrolled.update(cx, |dialog, _| dialog.settled = true)
                }
            });
            w.on_mouse_event(move |e: &gpui_kit::MouseDownEvent, phase, _, cx| {
                if phase.capture() && bounds.contains(&e.position) {
                    pressed.update(cx, |dialog, _| dialog.settled = true)
                }
            });
        }
        cx.default_global::<Claims>().0.push(None);
        self.popup.paint(w, cx);
        let Some((input, focus)) = cx.global_mut::<Claims>().0.pop().flatten() else {
            return;
        };
        let root = self.state.update(cx, |dialog, _| {
            dialog.first = Some((input, focus.clone()));
            (!dialog.settled && dialog.root.is_focused(w)).then(|| {
                dialog.settled = true;
                dialog.root.clone()
            })
        });
        if let Some(root) = root {
            w.defer(cx, move |w, cx| {
                if root.is_focused(w) {
                    focus(w, cx)
                }
            })
        }
    }
}

fn alert_heading(title: SharedString, t: &Theme) -> gpui_kit::Stateful<Div> {
    let m = &t.metrics;
    div()
        .id("heading")
        .role(gpui_kit::Role::Heading)
        .text_size(px(m.dialog_title))
        .font_weight(SEMIBOLD)
        .text_color(t.color(TextEmphasis))
        .min_h(px(m.h24))
        .child(clipped("dialog-title", title, t))
}

pub fn actions_row(t: &Theme) -> Div {
    div().flex().w_full().items_center().justify_end().gap(px(t.metrics.spacing[1]))
}

pub(crate) fn compact_dialog(
    title: String,
    fields: impl IntoElement,
    actions: Div,
    small: bool,
    t: &Theme,
    reply: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Modal {
    let m = &t.metrics;
    let title: SharedString = title.into();
    let width = if small { m.h32 * 14. } else { m.h40 * 13. };
    let popup = floating(t)
        .debug_selector(|| "compact-dialog".into())
        .flex()
        .flex_col()
        .p(px(m.spacing[4]))
        .text_size(px(m.body))
        .child(alert_heading(title.clone(), t))
        .child(
            div()
                .line_height(px(m.body + m.spacing[0]))
                .mt(px(m.spacing[if small { 1 } else { 4 }]))
                .when(small, |e| e.text_color(t.color(TextSecondary)))
                .child(fields),
        )
        .child(actions.mt(px(m.spacing[4])).justify_end());
    form_popup(title, popup, Rc::new(reply), t).width(width)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum FormFrame {
    Ruled,
    Open,
    Locked,
}

pub fn form_dialog(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    fields: impl IntoElement,
    actions: impl IntoElement,
    t: &Theme,
    reply: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Modal {
    form_dialog_framed(title, subtitle, fields, actions, FormFrame::Ruled, t, reply)
}

pub(crate) fn form_dialog_framed(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    fields: impl IntoElement,
    actions: impl IntoElement,
    frame: FormFrame,
    t: &Theme,
    reply: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Modal {
    let title = title.into();
    let m = &t.metrics;
    let reply = Rc::new(reply);
    let close = (frame != FormFrame::Locked).then(|| {
        let cancel = reply.clone();
        let button = icon_button(rokan_app::i18n::label("ui-close".into()), Glyph::X, IconButtonSize::Toolbar);
        div()
            .debug_selector(|| "form-dialog-close".into())
            .child(button.on_click(move |_, w, cx| cancel(&false, w, cx)).build(t))
    });
    let popup = floating(t)
        .debug_selector(|| "form-dialog".into())
        .flex()
        .flex_col()
        .child(sheet_header(title.clone(), subtitle, t).children(close))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(m.spacing[3]))
                .py(px(m.spacing[3]))
                .mx(px(m.spacing[4]))
                .border_t(px(m.separator))
                .when(frame != FormFrame::Open, |e| e.border_b(px(m.separator)))
                .border_color(t.color(Hairline))
                .child(fields),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .px(px(m.spacing[4]))
                .gap(px(m.spacing[1]))
                .h(px(m.editor_footer_height))
                .child(actions),
        );
    form_popup(title, popup, reply, t).width(m.editor_simple_width)
}

pub(crate) fn form_popup(title: SharedString, popup: Div, reply: Listener<bool>, t: &Theme) -> Modal {
    Modal {
        key: None,
        dimmed: false,
        scrim: t.elevation.scrim as f32,
        above: false,
        covered: false,
        fit: None,
        top: t.metrics.h44 - t.metrics.spacing[4],
        title,
        popup,
        reply,
        default: true,
        layer: 0,
        motion: t.motion,
        width: None,
        life: SheetLife::default(),
        exit: None,
        removes: true,
        content: None,
    }
}

#[cfg(test)]
pub(crate) fn assert_exit_plays(
    cx: &mut gpui_kit::VisualTestContext,
    shown: impl Fn(&mut gpui_kit::VisualTestContext) -> bool,
    close: impl FnOnce(&mut gpui_kit::VisualTestContext),
) {
    cx.update(|w, _| w.activate_window());
    crate::shot::finish_frames(cx);
    assert!(shown(cx), "shown before the close");
    close(cx);
    crate::bridge::draw(cx);
    assert!(shown(cx), "kept while the exit plays");
    crate::shot::finish_frames(cx);
    assert!(!shown(cx), "cleared when the exit ends");
}
#[cfg(test)]
pub(crate) fn assert_motion_timing(
    cx: &mut gpui_kit::VisualTestContext,
    selector: &'static str,
    m: rokan_app::theme::MotionTokens,
    close: impl FnOnce(&mut gpui_kit::VisualTestContext),
) {
    use gpui_kit::base::motion::Easing;
    const STEP: f64 = 0.02;
    let width = |cx: &mut gpui_kit::VisualTestContext| cx.debug_bounds(selector).map(|b| f32::from(b.size.width));
    let step = |cx: &mut gpui_kit::VisualTestContext| {
        cx.executor().advance_clock(std::time::Duration::from_secs_f64(STEP));
        cx.update(|w, cx| w.simulate_next_frame(cx));
        crate::bridge::draw(cx);
    };
    let expected = |open: bool, elapsed: f64| {
        let (duration, c) = if open { (m.appear_transform, m.enter) } else { (m.disappear, m.exit) };
        let easing = Easing::CubicBezier {
            x1: c.x1 as f32,
            y1: c.y1 as f32,
            x2: c.x2 as f32,
            y2: c.y2 as f32,
        };
        let eased = easing.sample((elapsed / duration).min(1.) as f32);
        1. - (1. - m.appear_scale as f32) * if open { 1. - eased } else { eased }
    };
    let frames = |open: bool, cx: &mut gpui_kit::VisualTestContext| {
        let count = ((if open { m.appear_transform } else { m.disappear }) / STEP) as usize;
        let mut frames = vec![];
        for i in 0..count {
            if i > 0 {
                step(cx)
            }
            frames.extend(width(cx));
        }
        frames
    };
    let enter = frames(true, cx);
    crate::shot::finish_frames(cx);
    let full = width(cx).unwrap();
    close(cx);
    let exit = frames(false, cx);
    for (open, frames) in [(true, enter), (false, exit)] {
        let want: Vec<_> = (0..frames.len()).map(|i| full * expected(open, i as f64 * STEP)).collect();
        assert!(
            frames.len() > 2 && frames.iter().zip(&want).all(|(a, b)| (a - b).abs() <= 1.),
            "{selector} open={open}: {frames:?} {want:?}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    #[gpui_kit::test]
    fn dialog_restores_trigger_unless_focus_moved(cx: &mut TestAppContext) {
        use gpui_kit::Focusable;
        for action in ["escape", "enter", "dialog-cancel", "dialog-confirm", "form", "redirect", "retitle", "replace"] {
            let (view, cx) = fixture(cx, 100, |s, cx| {
                let trigger = control("trigger", "Open", &s.theme).child("Open").on_click(cx.listener(|s, _, _, cx| {
                    s.events.push(1);
                    cx.notify()
                }));
                let root = div().child(trigger).child(text_input(&s.input, &s.theme).build());
                if s.events.last() != Some(&1) {
                    return root;
                }
                let reply = cx.listener(|s, _: &bool, w, cx| {
                    if s.events.first() == Some(&3) {
                        s.input.focus_handle(cx).focus(w, cx);
                    }
                    if s.events.first() == Some(&4) && s.ratio <= 1. {
                        s.ratio = 2.
                    } else {
                        s.events.push(0)
                    }
                    cx.notify()
                });
                if s.events.first() == Some(&4) {
                    let id = ("prompt", (s.ratio > 1.) as usize);
                    root.child(form_popup("Prompt".into(), div(), std::rc::Rc::new(reply), &s.theme).id(id).width(300.))
                } else if s.events.first() == Some(&2) {
                    root.child(form_dialog(if s.ratio > 1. { "Closing" } else { "Edit" }, None, div(), div(), &s.theme, reply))
                } else {
                    root.child(confirm_dialog("Edit", "Change", "OK", false).build(&s.theme, reply))
                }
            });
            view.update(cx, |s, _| {
                s.events.push(match action {
                    "form" | "retitle" => 2,
                    "redirect" => 3,
                    "replace" => 4,
                    _ => 0,
                })
            });
            key(cx, "tab");
            key(cx, "enter");
            match action {
                "escape" | "enter" => key(cx, action),
                "form" => click(cx, SharedString::from(rokan_app::i18n::label("ui-close".into()))),
                "redirect" => key(cx, "escape"),
                "replace" => {
                    key(cx, "escape");
                    draw(cx);
                    key(cx, "escape")
                }
                "retitle" => {
                    view.update(cx, |s, cx| {
                        s.ratio = 2.;
                        cx.notify()
                    });
                    draw(cx);
                    key(cx, "escape")
                }
                _ => click(cx, action),
            }
            draw(cx);
            cx.update(|w, _| {
                assert_eq!(w.find("trigger").focused(), Some(action != "redirect"), "{action}");
                if action == "redirect" {
                    assert_eq!(w.find_by_label("Name").focused(), Some(true));
                }
            });
            view.read_with(cx, |s, _| assert_eq!(s.events.last(), Some(&0)));
        }
    }

    #[gpui_kit::test]
    fn the_key_that_ends_a_composition_reaches_nothing_else(cx: &mut TestAppContext) {
        for (dialog, end, then) in [(true, "enter", 1), (true, "escape", 0), (false, "enter", 9), (false, "escape", 9)] {
            let (view, cx) = fixture(cx, 100, |s, cx| {
                let field = text_input(&s.input, &s.theme).build();
                let outer = div().on_key_down(cx.listener(|s: &mut Fixture, e: &gpui_kit::KeyDownEvent, _, _| {
                    if matches!(e.keystroke.key.as_str(), "enter" | "escape") {
                        s.events.push(9)
                    }
                }));
                if s.ratio <= 1. {
                    return outer.child(field);
                }
                let reply = cx.listener(|s: &mut Fixture, ok: &bool, _, cx| {
                    s.events.push(*ok as usize);
                    cx.notify()
                });
                outer.child(form_dialog("Edit", None, field, div(), &s.theme, reply))
            });
            view.update(cx, |s, cx| {
                s.ratio = if dialog { 2. } else { 0.5 };
                cx.notify()
            });
            draw(cx);
            draw(cx);
            if !dialog {
                key(cx, "tab");
            }
            let input = view.read_with(cx, |s, _| s.input.clone());
            compose(cx, &input, "zhong");
            key(cx, end);
            view.read_with(cx, |s, cx| {
                assert!(s.events.is_empty(), "{end} that ends a composition went on (dialog {dialog})");
                assert!(!input.read(cx).is_composing());
                assert_eq!(input_value(&input, cx), "zhong");
            });
            key(cx, end);
            view.read_with(cx, |s, _| assert_eq!(s.events, [then], "{end}, dialog {dialog}"));
        }
    }

    #[gpui_kit::test]
    fn dialog_focuses_its_first_enabled_text_input(cx: &mut TestAppContext) {
        use gpui_kit::{Focusable, Role};
        #[derive(Default)]
        struct Area(Option<Entity<base::input::EditorState>>);
        impl gpui_kit::Global for Area {}
        for case in ["prefilled", "disabled", "editor", "none"] {
            let (view, cx) = fixture(cx, 100, |s, cx| {
                let Some(&case) = s.events.first() else { return div() };
                let fields = div()
                    .children(cx.global::<Area>().0.as_ref().map(|area| code_editor(area, &s.theme).h(px(60.))))
                    .child(text_input(&s.input, &s.theme).build())
                    .children(s.next.as_ref().map(|next| text_input(next, &s.theme).build()));
                let (outside, fields) = if case == 3 { (Some(fields), div()) } else { (None, fields) };
                div().children(outside).child(form_dialog("Edit", None, fields, div(), &s.theme, |_, _, _| {}))
            });
            view.update_in(cx, |s, w, cx| {
                fill_input(&s.input, "prefilled", w, cx);
                s.input.update(cx, |i, cx| i.set_disabled(case == "disabled", cx));
                s.next = Some(input_state("Next", "", false, w, cx));
                let area = (case == "editor").then(|| code_editor::state("Area", "line", false, w, cx));
                cx.set_global(Area(area));
                s.events
                    .push(["prefilled", "disabled", "editor", "none"].iter().position(|c| *c == case).unwrap());
                cx.notify()
            });
            draw(cx);
            draw(cx);
            let (input, next, area) = view.read_with(cx, |s, cx| (s.input.clone(), s.next.clone().unwrap(), cx.global::<Area>().0.clone()));
            cx.update(|w, cx| {
                let focused = [input.focus_handle(cx), next.focus_handle(cx)].map(|f| f.is_focused(w));
                let area = area.as_ref().map(|a| (a.focus_handle(cx).is_focused(w), a.read(cx).selected_range()));
                let dialog = w.find_all_by_role(Role::Dialog)[0].focused();
                match case {
                    "prefilled" => assert_eq!((focused, input.read(cx).selected_range()), ([true, false], 0..9)),
                    "disabled" => assert_eq!(focused, [false, true]),
                    "editor" => assert_eq!((focused, area), ([false, false], Some((true, 0..0)))),
                    _ => assert_eq!((focused, dialog), ([false, false], Some(true))),
                }
            });
            if case == "prefilled" {
                cx.update(|w, cx| w.input("x", cx));
                assert_eq!(cx.read(|cx| input_value(&input, cx)), "x");
            }
            crate::shot::finish_frames(cx);
        }
    }
    #[gpui_kit::test]
    fn every_dialog_enters_from_hidden(cx: &mut TestAppContext) {
        for (kind, selector) in [(1, "form-dialog"), (2, "confirm-dialog")] {
            let (view, cx) = fixture(cx, 100, |s, _| match s.events.first() {
                Some(1) => div().child(form_dialog("Edit", None, div(), div(), &s.theme, |_, _, _| {})),
                Some(2) => div().child(confirm_dialog("Edit", "Change", "OK", false).build(&s.theme, |_, _, _| {})),
                _ => div(),
            });
            view.update(cx, |s, cx| {
                s.events.push(kind);
                cx.notify()
            });
            draw(cx);
            let first = cx.debug_bounds(selector).unwrap().size.width;
            crate::shot::finish_frames(cx);
            assert!(first < cx.debug_bounds(selector).unwrap().size.width, "{selector}");
        }
    }
    #[gpui_kit::test]
    fn leaving_dialog_ignores_clicks_and_keys(cx: &mut TestAppContext) {
        let form: fn(&Fixture, &mut Context<Fixture>) -> Div = |s, cx| {
            let inner = button("Inner", ButtonKind::Secondary, ControlSize::Regular)
                .id("inner")
                .on_click(cx.listener(|s, _, _, cx| {
                    s.events.push(7);
                    cx.notify()
                }))
                .build(&s.theme);
            let reply = cx.listener(|s, _: &bool, _, cx| {
                s.events.push(8);
                cx.notify()
            });
            div().child(form_popup("Edit".into(), div().child(inner), std::rc::Rc::new(reply), &s.theme).life(SheetLife::exiting(s.events.contains(&9))))
        };
        let confirm: fn(&Fixture, &mut Context<Fixture>) -> Div = |s, cx| {
            let inner = button("Inner", ButtonKind::Secondary, ControlSize::Regular)
                .id("inner")
                .on_click(cx.listener(|s, _, _, cx| {
                    s.events.push(7);
                    cx.notify()
                }))
                .build(&s.theme);
            let reply = cx.listener(|s, _: &bool, _, cx| {
                s.events.push(8);
                cx.notify()
            });
            div().child(
                confirm_dialog("Delete", "Sure?", "Delete", true)
                    .alternative(inner)
                    .life(SheetLife::exiting(s.events.contains(&9)))
                    .build(&s.theme, reply),
            )
        };
        for render in [form, confirm] {
            let (view, cx) = fixture(cx, 100, render);
            crate::shot::finish_frames(cx);
            click(cx, "inner");
            view.update(cx, |s, cx| {
                s.events.push(9);
                cx.notify()
            });
            draw(cx);
            let before = view.read_with(cx, |s, _| s.events.clone());
            assert_eq!(before, [7, 9]);
            click(cx, "inner");
            for key in ["enter", "space", "escape"] {
                cx.update(|w, cx| w.press(key, cx));
                draw(cx);
            }
            assert_eq!(view.read_with(cx, |s, _| s.events.clone()), before);
        }
    }
    #[gpui_kit::test]
    fn closing_confirmation_keeps_keys_from_its_trigger_until_the_exit_ends(cx: &mut TestAppContext) {
        use gpui_kit::Focusable;
        let (view, cx) = fixture(cx, 100, |s, cx| {
            let root = div().child(text_input(&s.input, &s.theme).build());
            if !s.events.contains(&1) || s.events.contains(&2) {
                return root;
            }
            root.child(
                confirm_dialog("Open link", "Open it?", "Open", false)
                    .life(SheetLife::exiting(s.events.contains(&9)))
                    .on_exit(cx.listener(|s, _, _, cx| {
                        s.events.push(2);
                        cx.notify()
                    }))
                    .build(
                        &s.theme,
                        cx.listener(|s, _: &bool, _, cx| {
                            s.events.push(9);
                            cx.notify()
                        }),
                    ),
            )
        });
        view.update_in(cx, |s, w, cx| {
            fill_input(&s.input, "ls", w, cx);
            s.input.focus_handle(cx).focus(w, cx);
            s.events.push(1);
            cx.notify()
        });
        crate::shot::finish_frames(cx);
        key(cx, "escape");
        key(cx, "enter");
        view.read_with(cx, |s, _| assert!(s.submitted.is_empty() && s.events == [1, 9]));
        crate::shot::finish_frames(cx);
        cx.update(|w, cx| assert!(view.read(cx).input.focus_handle(cx).is_focused(w)));
        key(cx, "enter");
        view.read_with(cx, |s, _| assert_eq!(s.submitted.as_ref(), "ls"));
    }
    #[gpui_kit::test]
    fn exit_hook_runs_once_while_its_owner_closes_later(cx: &mut TestAppContext) {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        static EXITS: AtomicUsize = AtomicUsize::new(0);
        let (view, cx) = fixture(cx, 100, |s, _| {
            div().when(!s.events.is_empty() && EXITS.load(Relaxed) < 3, |e| {
                e.child(
                    form_dialog("Edit", None, div(), div(), &s.theme, |_, _, _| {})
                        .life(SheetLife::exiting(true))
                        .on_exit(|_, _, _| {
                            EXITS.fetch_add(1, Relaxed);
                        }),
                )
            })
        });
        view.update(cx, |s, cx| {
            s.events.push(1);
            cx.notify()
        });
        draw(cx);
        draw(cx);
        assert_eq!(EXITS.load(Relaxed), 1);
    }
    #[gpui_kit::test]
    fn reduced_motion_fades_in_and_exits_at_once(cx: &mut TestAppContext) {
        struct Probe(Option<bool>, Vec<(f32, f32)>);
        impl Render for Probe {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                if let Some(open) = self.0 {
                    let p = motion::popover(&"probe".into(), open, rokan_app::theme::MOTION, w, cx);
                    self.1.push((p.opacity, p.scale));
                }
                div()
            }
        }
        cx.update(base::init);
        cx.update(|cx| base::set_reduce_motion_preference(base::ReduceMotionPreference::Reduce, cx));
        let (view, cx) = cx.add_window_view(|_, _| Probe(None, vec![]));
        cx.update(|w, _| w.activate_window());
        draw(cx);
        view.update(cx, |p, cx| {
            p.0 = Some(true);
            cx.notify()
        });
        draw(cx);
        let step = rokan_app::theme::MOTION.reduced_fade / 2.;
        cx.executor().advance_clock(std::time::Duration::from_secs_f64(step));
        cx.update(|w, cx| w.simulate_next_frame(cx));
        draw(cx);
        crate::shot::finish_frames(cx);
        view.update(cx, |p, cx| {
            p.0 = Some(false);
            cx.notify()
        });
        draw(cx);
        let seen = view.read_with(cx, |p, _| p.1.clone());
        let (first, mid, last) = (seen[0], seen[seen.len() / 2], seen[seen.len() - 1]);
        assert!(first.0 == 0. && seen.iter().all(|s| s.1 == 1.), "{seen:?}");
        assert!(seen.iter().any(|s| s.0 > 0. && s.0 < 1.) && mid.0 > 0., "{seen:?}");
        assert_eq!(seen[seen.len() - 2].0, 1.);
        assert_eq!(last.0, 0.);
    }
    #[gpui_kit::test]
    fn the_scrim_fades_in_with_its_dialog_to_the_theme_strength(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let reply: Listener<bool> = std::rc::Rc::new(|_, _, _| {});
            div().size_full().when(!s.events.is_empty(), |e| {
                e.child(form_popup("Dim".into(), div().size(px(100.)), reply, &s.theme).dimmed())
            })
        });
        s.update(cx, |s, cx| {
            s.events.push(0);
            cx.notify()
        });
        draw(cx);
        frame(cx, std::time::Duration::from_millis(40));
        let scrim = |cx: &mut VisualTestContext| {
            let bounds = cx.debug_bounds("sheet-scrim").unwrap();
            cx.update(|w, _| {
                let bounds = bounds.scale(w.scale_factor());
                w.painted_scene()
                    .quads
                    .iter()
                    .find(|q| q.bounds == bounds)
                    .map_or(0., |q| q.background.as_solid().unwrap().a)
            })
        };
        let full = s.read_with(cx, |s, _| s.theme.elevation.scrim as f32);
        let entering = scrim(cx);
        assert!(entering > 0. && entering < full, "{entering}");
        crate::shot::finish_frames(cx);
        assert!((scrim(cx) - full).abs() < 1e-4, "{}", scrim(cx));
    }
    #[gpui_kit::test]
    fn a_modal_layer_keeps_hover_and_tooltips_from_everything_behind_it(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            let reply: Listener<bool> = std::rc::Rc::new(|_, _, _| {});
            let tip = |name: &'static str| icon_button(name, Glyph::Bell, IconButtonSize::Toolbar).build(t);
            div()
                .size_full()
                .child(tip("Back"))
                .when(!s.events.is_empty(), |e| {
                    e.child(form_popup("One".into(), div().size(px(400.)).child(tip("Front")), reply.clone(), t))
                })
                .when(s.events.len() > 1, |e| {
                    e.child(form_popup("Two".into(), div().size(px(100.)).child(tip("Top")), reply, t).layer(1))
                })
        });
        let wait = s.read_with(cx, |s, _| s.theme.motion.tooltip_delay + 0.01);
        let shows = |cx: &mut VisualTestContext, id: &'static str| {
            let away = cx.update(|w, _| w.viewport_size()).map(|d| d - px(2.));
            cx.simulate_mouse_move(point(away.width, away.height), None, Default::default());
            frame(cx, std::time::Duration::from_secs(1));
            let at = cx.update(|w, _| w.find(id).bounds().center());
            cx.simulate_mouse_move(at, None, Default::default());
            draw(cx);
            frame(cx, std::time::Duration::from_secs_f64(wait));
            draw(cx);
            cx.debug_bounds(format!("tooltip: {id}").leak()).is_some()
        };
        let open = |s: &Entity<Fixture>, cx: &mut VisualTestContext| {
            s.update(cx, |s, cx| {
                s.events.push(0);
                cx.notify()
            });
            crate::shot::finish_frames(cx);
        };
        assert!(shows(cx, "Back"));
        open(&s, cx);
        assert!(!shows(cx, "Back"), "behind the dialog");
        assert!(shows(cx, "Front"), "inside the dialog");
        open(&s, cx);
        assert!(cx.debug_bounds("tooltip: Front").is_none(), "the stacked dialog covers the shown tip at once");
        assert!(!shows(cx, "Front"), "behind the stacked dialog");
        assert!(!shows(cx, "Back"));
        assert!(shows(cx, "Top"), "inside the stacked dialog");
    }
    #[gpui_kit::test]
    fn wide_dialog_scrolls_sideways_with_a_plain_wheel(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, _| {
            let popup = div().w(px(2400.)).child(text_input(&s.input, &s.theme).build());
            let reply: Listener<bool> = std::rc::Rc::new(|_, _, _| {});
            div().child(form_popup("Wide".into(), popup, reply, &s.theme).fit_window(gpui_kit::size(px(2400.), px(0.))))
        });
        let field = |cx: &mut VisualTestContext| cx.update(|w, _| w.find_all_by_role(gpui_kit::Role::TextInput)[0].bounds());
        let before = field(cx);
        cx.simulate_event(gpui_kit::ScrollEvent {
            position: before.center(),
            delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-200.))),
            ..Default::default()
        });
        draw(cx);
        assert_eq!(field(cx).origin.x, before.origin.x - px(200.));
    }
    #[gpui_kit::test]
    fn scrolling_an_input_into_view_leaves_focus_alone(cx: &mut TestAppContext) {
        use gpui_kit::Focusable;
        let (view, cx) = fixture(cx, 100, |s, _| {
            let body = scroll("body", div().h(px(100.)), ScrollAxis::Vertical)
                .child(div().h(px(300.)))
                .child(text_input(&s.input, &s.theme).build());
            let reply: Listener<bool> = std::rc::Rc::new(|_, _, _| {});
            div().child(form_popup("Long".into(), div().child(body), reply, &s.theme))
        });
        let input = view.update_in(cx, |s, w, cx| {
            fill_input(&s.input, "prefilled", w, cx);
            s.input.clone()
        });
        draw(cx);
        let state = |cx: &mut VisualTestContext| {
            cx.update(|w, cx| {
                let dialog = w.find_all_by_role(gpui_kit::Role::Dialog)[0].focused();
                (dialog, input.focus_handle(cx).is_focused(w), input.read(cx).selected_range())
            })
        };
        let before = state(cx);
        assert_eq!(before.0, Some(true));
        let area = cx.update(|w, _| w.find_all_by_role(gpui_kit::Role::Dialog)[0].bounds());
        cx.simulate_event(gpui_kit::ScrollEvent {
            position: area.center(),
            delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-300.))),
            ..Default::default()
        });
        crate::shot::finish_frames(cx);
        assert!(cx.update(|w, _| w.find_all_by_role(gpui_kit::Role::TextInput)[0].bounds()).top() < area.bottom());
        assert_eq!(state(cx), before);
    }
    #[gpui_kit::test]
    fn only_editable_fields_inside_a_dialog_mount_a_claim(cx: &mut TestAppContext) {
        use std::cell::RefCell;
        thread_local!(static SEEN: RefCell<Vec<(&'static str, bool)>> = const { RefCell::new(Vec::new()) });
        #[derive(IntoElement)]
        struct Probe(&'static str, bool);
        impl RenderOnce for Probe {
            fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
                let mounted = first_input(cx.focus_handle(), self.1, |_, _| {}, cx).is_some();
                SEEN.with_borrow_mut(|seen| seen.push((self.0, mounted)));
                div()
            }
        }
        let (_, cx) = fixture(cx, 100, |s, _| {
            let fields = div().child(Probe("dialog", true)).child(Probe("read-only", false));
            div()
                .child(Probe("outside", true))
                .child(form_dialog("Edit", None, fields, div(), &s.theme, |_, _, _| {}))
        });
        draw(cx);
        let mut seen = SEEN.take();
        seen.sort();
        seen.dedup();
        assert_eq!(seen, [("dialog", true), ("outside", false), ("read-only", false)]);
    }
    #[gpui_kit::test]
    fn single_confirmation_has_one_button(cx: &mut TestAppContext) {
        for (key_name, expected) in [("enter", 1), ("escape", 0)] {
            let (s, cx) = fixture(cx, 100, |s, cx| {
                let reply = cx.listener(|s, confirmed: &bool, _, cx| {
                    s.events.push(*confirmed as usize);
                    cx.notify()
                });
                let dialog = confirm_dialog("Refused", "Not a valid package.", "Close", false).single();
                div().when(s.events.is_empty(), |e| e.child(dialog.build(&s.theme, reply)))
            });
            cx.update(|w, _| {
                assert!(w.try_find("dialog-confirm").is_some());
                assert!(w.try_find("dialog-cancel").is_none());
            });
            key(cx, key_name);
            s.read_with(cx, |s, _| assert_eq!(s.events, [expected], "{key_name}"));
        }
    }
    #[gpui_kit::test]
    fn enter_presses_the_button_beside_the_default_one(cx: &mut TestAppContext) {
        for (id, expected) in [("other", 7), ("dialog-cancel", 0)] {
            for danger in [false, true] {
                let render = if danger {
                    |s: &Fixture, cx: &mut Context<Fixture>| dialog(s, true, cx)
                } else {
                    |s: &Fixture, cx: &mut Context<Fixture>| dialog(s, false, cx)
                };
                let (s, cx) = fixture(cx, 100, render);
                crate::shot::tab_to(id, cx);
                key(cx, "enter");
                s.read_with(cx, |s, _| assert_eq!(s.events, [expected], "{danger} {id}"));
            }
        }
        fn dialog(s: &Fixture, danger: bool, cx: &mut Context<Fixture>) -> Div {
            if !s.events.is_empty() {
                return div();
            }
            let other = button("Other", ButtonKind::Secondary, ControlSize::Regular)
                .id("other")
                .on_click(cx.listener(|s, _, _, cx| {
                    s.events.push(7);
                    cx.notify()
                }));
            let reply = cx.listener(|s, confirmed: &bool, _, cx| {
                s.events.push(*confirmed as usize);
                cx.notify()
            });
            div().child(
                confirm_dialog("Apply", "Change this item?", "Continue", danger)
                    .alternative(other.build(&s.theme))
                    .build(&s.theme, reply),
            )
        }
    }
    #[gpui_kit::test]
    fn enter_in_a_form_presses_what_has_the_focus_unless_it_accepts(cx: &mut TestAppContext) {
        let close = rokan_app::i18n::t("ui-close");
        for (id, expected) in [
            (close.as_str(), 0),
            ("Cancel", 2),
            ("Copy", 3),
            ("Reveal", 4),
            ("Terms", 5),
            ("Save", 1),
            ("Delete", 1),
            ("Upgrade", 1),
        ] {
            let (s, cx) = fixture(cx, 100, form);
            crate::shot::tab_to(SharedString::from(id.to_owned()), cx);
            key(cx, "enter");
            s.read_with(cx, |s, _| assert_eq!(s.events, [expected], "{id}"));
        }
        fn form(s: &Fixture, cx: &mut Context<Fixture>) -> Div {
            let t = &s.theme;
            let press = |event| cx.listener(move |s: &mut Fixture, _: &gpui_kit::ClickEvent, _, _| s.events.push(event));
            let face = |name: &'static str, kind, event| button(name, kind, ControlSize::Regular).on_click(press(event));
            let actions = div()
                .flex()
                .child(face("Cancel", ButtonKind::Secondary, 2).build(t))
                .child(face("Copy", ButtonKind::Text, 3).build(t))
                .child(face("Save", ButtonKind::Primary, 6).build(t))
                .child(face("Delete", ButtonKind::Danger, 7).build(t))
                .child(face("Upgrade", ButtonKind::Secondary, 8).no_return().build(t));
            let fields = div()
                .child(icon_button("Reveal", Glyph::X, IconButtonSize::Inline).on_click(press(4)).build(t))
                .child(control("Terms", "Terms", t).child("Terms").on_click(press(5)));
            let reply = cx.listener(|s, yes: &bool, _, _| s.events.push(*yes as usize));
            div().child(form_dialog("Edit", None, fields, actions, t, reply))
        }
    }
    #[gpui_kit::test]
    fn enter_on_a_trigger_in_a_form_opens_its_menu_once(cx: &mut TestAppContext) {
        for id in ["Choice", "Plain", "Button", "Icon"] {
            let (s, cx) = fixture(cx, 100, form);
            let shown = |cx: &mut VisualTestContext| cx.update(|w, _| w.try_find(("menu-item", 0usize)).is_some());
            crate::shot::tab_to(id, cx);
            crate::shot::press("enter", cx);
            assert!(shown(cx), "{id}");
            crate::shot::press("down", cx);
            crate::shot::press("enter", cx);
            assert!(!shown(cx), "{id}");
            s.read_with(cx, |s, _| assert_eq!(s.events, [9], "{id}"));
        }
        fn form(s: &Fixture, cx: &mut Context<Fixture>) -> Div {
            let t = &s.theme;
            let owner = cx.entity();
            let pick = move || {
                let owner = owner.clone();
                move |_: &mut Window, cx: &mut App| owner.update(cx, |s, _| s.events.push(9))
            };
            let item = || menu(vec![MenuItem::new("Pick", Glyph::X, pick())]);
            let choose = pick();
            let fields = div()
                .child(dropdown("Choice", vec![Choice::new("Pick")], 0, t, move |_, w, cx| choose(w, cx)))
                .child(item().build("plain-menu", control("Plain", "Plain", t).child("Plain"), t))
                .child(item().build(
                    "button-menu",
                    button("Button", ButtonKind::Secondary, ControlSize::Regular).build(t).trigger(t),
                    t,
                ))
                .child(item().build("icon-menu", icon_button("Icon", Glyph::X, IconButtonSize::Inline).trigger(t), t));
            let reply = cx.listener(|s, yes: &bool, _, _| s.events.push(*yes as usize));
            div().child(form_dialog("Edit", None, fields, div(), t, reply))
        }
    }
    #[gpui_kit::test]
    fn a_disabled_confirmation_takes_no_enter(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let reply = cx.listener(|s, confirmed: &bool, _, _| s.events.push(*confirmed as usize));
            div().child(
                confirm_dialog("Apply", "Change this item?", "Continue", false)
                    .disabled(true)
                    .build(&s.theme, reply),
            )
        });
        key(cx, "enter");
        key(cx, "escape");
        s.read_with(cx, |s, _| assert_eq!(s.events, [0]));
    }
    #[gpui_kit::test]
    fn confirm_dialog_buttons(cx: &mut TestAppContext) {
        for (danger, key_name, expected) in [(false, "enter", 1), (false, "escape", 0), (true, "enter", 0), (true, "click", 1)] {
            let (s, cx) = fixture(cx, 100, if danger { destructive } else { regular });
            if key_name == "click" {
                click(cx, "dialog-confirm");
            } else {
                key(cx, key_name);
            }
            s.read_with(cx, |s, _| assert_eq!(s.events, [expected], "{danger} {key_name}"));
        }
        fn regular(s: &Fixture, cx: &mut Context<Fixture>) -> Div {
            dialog(s, false, cx)
        }
        fn destructive(s: &Fixture, cx: &mut Context<Fixture>) -> Div {
            dialog(s, true, cx)
        }
        fn dialog(s: &Fixture, danger: bool, cx: &mut Context<Fixture>) -> Div {
            if !s.events.is_empty() {
                return div();
            }
            let dialog = confirm_dialog("Apply", "Change this item?", "Continue", danger);
            if danger {
                let mut button = button(dialog.action.clone(), dialog.confirm_kind(), ControlSize::Regular).build(&s.theme);
                assert_eq!(button.text_style().color, Some(s.theme.color(TextAlert)));
            }
            div().child(dialog.build(
                &s.theme,
                cx.listener(|s, confirmed: &bool, _, cx| {
                    s.events.push(*confirmed as usize);
                    cx.notify()
                }),
            ))
        }
    }
}
