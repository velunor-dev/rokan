//! Right-click triggers keep Enter and Space for the row via the same key context as popover children.
//! Menu shots dispatch Confirm to the rendered trigger and wait for the focused popup to finish opening.
//! A menu on a row of a roving list (`rove`) lets its trigger carry the list's focus instead of its own. A right click
//! picks the row and moves the focus to the list first, as Windows does, so the popover gives the focus back to the list
//! when the menu closes and the keys go on from the row that was clicked.
//! An action item always carries an icon and a choice item its check column, so the constructors are the only way to
//! set the mark; a choice may add a decorative icon after the check, as the Mac dropdown row does.
//! `state` writes a word about an item, such as «offline», where a shortcut stands and makes it part of the spoken name.
//! A submenu item holds its children and opens them in place of the list with Enter, Right or a click; Left or Escape
//! go back to it. An item that `stays` leaves the menu open when it is chosen, also with Space, so that several can be ticked.
//! The cursor ignores a row the list no longer has, so a menu whose items change while open never acts
//! on a lost row. Labels show on one line: a multi-line label (a quick command) joins its lines with spaces, since
//! `shape_line` takes a single line. A menu is as wide as its widest row (measured like the Mac `MenuList.size`),
//! between 160 and 320 pt; a select list (`fit`) is at least as wide as its trigger. Both stay inside the window.
//! Disabling the trigger of an open menu closes it for good: the popover only obeys `open(false)` and reports no change,
//! so the menu clears its own open state too, or re-enabling would leave the motion waiting for a placement that never
//! comes.
use super::*;
use gpui_kit::{Anchor, Div, Hsla, Role, accesskit::Toggled};
use std::{cell::Cell, rc::Rc};

pub type MenuAction = Rc<dyn Fn(&mut Window, &mut App)>;
#[derive(Clone, Copy)]
enum Mark {
    Icon(Glyph),
    Check(bool, Option<Glyph>),
    Blank,
}
pub struct MenuItem {
    pub label: SharedString,
    pub id: Option<ElementId>,
    mark: Mark,
    children: Vec<MenuItem>,
    pub(crate) svg: Option<SharedString>,
    pub shortcut: Option<String>,
    pub hint: Option<SharedString>,
    pub name: Option<SharedString>,
    pub separator: bool,
    pub action: MenuAction,
    pub destructive: bool,
    pub disabled: bool,
    stays: bool,
}
impl MenuItem {
    fn marked(label: impl Into<SharedString>, mark: Mark, action: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        let label: SharedString = label.into();
        Self {
            label: if label.contains('\n') {
                label.lines().collect::<Vec<_>>().join(" ").into()
            } else {
                label
            },
            id: None,
            mark,
            children: vec![],
            svg: None,
            shortcut: None,
            hint: None,
            name: None,
            separator: false,
            action: Rc::new(action),
            destructive: false,
            disabled: false,
            stays: false,
        }
    }
    pub fn new(label: impl Into<SharedString>, icon: Glyph, action: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self::marked(label, Mark::Icon(icon), action)
    }
    pub fn submenu(label: impl Into<SharedString>, icon: Glyph, children: Vec<MenuItem>) -> Self {
        let mut item = Self::marked(label, Mark::Icon(icon), |_, _| {});
        item.children = children;
        item.shortcut = Some("›".into());
        item
    }
    pub fn choice(label: impl Into<SharedString>, checked: bool, action: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self::marked(label, Mark::Check(checked, None), action)
    }
    pub fn choice_with_icon(label: impl Into<SharedString>, icon: Glyph, checked: bool, action: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self::marked(label, Mark::Check(checked, Some(icon)), action)
    }
    pub fn header(label: impl Into<SharedString>) -> Self {
        Self::marked(label, Mark::Blank, |_, _| {}).disabled(true)
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn stays(mut self) -> Self {
        self.stays = true;
        self
    }
    pub(crate) fn state(mut self, state: &str) -> Self {
        self.name = Some(format!("{}, {state}", self.label).into());
        self.shortcut = Some(state.to_owned());
        self
    }
}

pub struct Menu {
    items: Vec<MenuItem>,
    separators: Vec<usize>,
    selected: Option<usize>,
    rove: Option<Rove>,
}
type Rove = (bool, super::list_nav::ListFocus, Rc<dyn Fn(&mut App)>);
pub fn menu(items: Vec<MenuItem>) -> Menu {
    Menu {
        items,
        separators: vec![],
        selected: None,
        rove: None,
    }
}
impl Menu {
    pub fn rove(mut self, selected: bool, focus: &super::list_nav::ListFocus, pick: impl Fn(&mut App) + 'static) -> Self {
        self.rove = Some((selected, focus.clone(), Rc::new(pick)));
        self
    }
    pub fn separators(mut self, before: Vec<usize>) -> Self {
        self.separators = before;
        self
    }
    pub fn selected(mut self, index: usize) -> Self {
        self.selected = Some(index);
        self
    }

    #[allow(clippy::disallowed_methods)]
    fn rows(mut self, t: &Theme, outer: Div) -> impl FnOnce() -> MenuList + use<> {
        let submenus: Vec<Option<Box<dyn FnOnce() -> MenuList>>> = self
            .items
            .iter_mut()
            .map(|item| {
                let children = std::mem::take(&mut item.children);
                (!children.is_empty()).then(|| Box::new(menu(children).rows(t, div())) as Box<dyn FnOnce() -> MenuList>)
            })
            .collect();
        let m = &t.metrics;
        let outer = outer.flex().flex_col().p(px(m.spacing[0]));
        let (height, gap, radius, body, size, caption, line) = (m.h28, m.spacing[1], m.radius_panel, m.body, m.icon, m.caption, m.separator);
        let small = m.icon_small;
        let [text, muted, alert, separator, highlight, pointer] = [Text, TextTertiary, TextAlert, Separator, SelectionNav, HoverRow].map(|name| t.color(name));
        let motion = t.motion;
        let tip = tooltip::Tip::new("".into(), t);
        let heading = heading(t);
        let fade = super::Fade::new(PanelRaised, t);
        let fixed = size + 4. * gap + 2. * (m.spacing[0] + line);
        let bounds = (m.spacing[6] * 5., m.spacing[6] * 10.);
        move || {
            let mut actions = Vec::with_capacity(self.items.len());
            let texts = self
                .items
                .iter()
                .map(|item| {
                    let extra = if matches!(item.mark, Mark::Check(_, Some(_))) { small + gap } else { 0. };
                    (item.label.clone(), item.shortcut.clone().map(SharedString::from), extra)
                })
                .collect();
            let rows = self
                .items
                .into_iter()
                .enumerate()
                .map(|(i, item)| {
                    let label = tip
                        .clone()
                        .clipped("menu-label", item.hint.clone().unwrap_or_else(|| item.label.clone()))
                        .shown(item.label.clone())
                        .debug_selector(|| "menu-label".into())
                        .flex_1()
                        .min_w_0();
                    let ink = if item.disabled {
                        muted
                    } else if item.destructive {
                        alert
                    } else {
                        text
                    };
                    actions.push((!item.disabled).then_some((item.action, item.stays)));
                    let (glyph, decor) = match item.mark {
                        Mark::Icon(g) => (Some(g), None),
                        Mark::Check(on, decor) => (on.then_some(Glyph::Check), decor),
                        Mark::Blank => (None, None),
                    };
                    let row = base::Button::new(item.id.unwrap_or_else(|| ("menu-item", i).into()));
                    let row = match item.mark {
                        Mark::Check(on, _) => row.role(Role::MenuItemCheckBox).aria_toggled(if on { Toggled::True } else { Toggled::False }),
                        Mark::Icon(_) | Mark::Blank => row.role(Role::MenuItem),
                    };
                    let button = row
                        .accessibility_label(match (item.name, item.hint) {
                            (Some(name), _) => name,
                            (None, Some(hint)) => format!("{} — {hint}", item.label).into(),
                            (None, None) => item.label,
                        })
                        .disabled(item.disabled)
                        .focusable(false)
                        .flex_none()
                        .w_full()
                        .h(px(height))
                        .px(px(gap))
                        .gap(px(gap))
                        .rounded(px(radius))
                        .text_color(ink)
                        .text_size(px(body))
                        .line_height(gpui_kit::relative(super::ROW_LINE))
                        .when(matches!(item.mark, Mark::Blank), heading);
                    let content = div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(gap))
                        .child(div().flex_none().size(px(size)).when_some(glyph, |e, g| {
                            e.child(match item.svg {
                                Some(path) => gpui_kit::svg().path(path).size(px(size)).text_color(ink),
                                None => icon(g, px(size), ink),
                            })
                        }))
                        .when_some(decor, |e, g| e.child(icon(g, px(small), ink).flex_none()))
                        .child(label)
                        .when_some(item.shortcut, |e, key| e.child(div().text_size(px(caption)).text_color(muted).child(key)));
                    let divider = (item.separator || self.separators.contains(&i))
                        .then(|| div().flex().items_center().h(px(gap)).child(div().w_full().h(px(line)).bg(separator)));
                    Row { divider, button, content }
                })
                .collect();
            MenuList {
                outer,
                rows,
                actions: Rc::new(actions),
                selected: self.selected,
                highlight,
                pointer,
                radius,
                motion,
                fade,
                texts,
                submenus: submenus.into_iter().map(|rows| rows.map(|rows| rows())).collect(),
                sizes: (body, caption),
                fixed,
                bounds,
            }
        }
    }
    pub fn list(self, t: &Theme) -> Div {
        let list = self.rows(t, div())();
        let outer = list.outer.min_w(px(list.bounds.0)).max_w(px(list.bounds.1));
        MenuList { outer, ..list }.render(None)
    }
    #[allow(clippy::disallowed_methods)]
    fn loose(self, id: ElementId, t: &Theme) -> ActionMenu {
        self.triggered(id, base::Button::new("anchor").tab_stop(false).size(px(0.)), t, gpui_kit::MouseButton::Right)
    }
    pub(crate) fn controlled(self, id: ElementId, open: Entity<bool>, sample: motion::Popup, t: &Theme) -> impl IntoElement {
        let mut menu = self.loose(id, t);
        menu.controlled = Some((open, sample));
        menu
    }

    pub(crate) fn over(self, id: &'static str, area: Div, t: &Theme) -> impl IntoElement + use<> {
        MenuArea {
            area,
            menu: self.loose(id.into(), t),
        }
    }

    pub fn build(self, id: impl Into<ElementId>, trigger: base::Button, t: &Theme) -> impl IntoElement {
        self.action(id, trigger, t)
    }
    pub(crate) fn action(self, id: impl Into<ElementId>, trigger: base::Button, t: &Theme) -> ActionMenu {
        self.triggered(id.into(), trigger, t, gpui_kit::MouseButton::Left)
    }
    pub(crate) fn context(self, id: impl Into<ElementId>, trigger: base::Button, t: &Theme) -> impl IntoElement {
        self.triggered(id.into(), trigger.key_context("PopoverContent"), t, gpui_kit::MouseButton::Right)
    }
    fn triggered(mut self, id: ElementId, trigger: base::Button, t: &Theme, mouse: gpui_kit::MouseButton) -> ActionMenu {
        let surface = floating(t);
        ActionMenu {
            id,
            mouse,
            controlled: None,
            sample: None,
            fit: false,
            rove: self.rove.take(),
            trigger,
            initial: self.selected,
            gap: t.metrics.spacing[0],
            motion: t.motion,
            height: t.metrics.h32,
            anchor: Anchor::TopLeft,
            list: {
                let rows = self.rows(t, surface);
                Box::new(move |_| rows())
            },
        }
    }
}

pub(crate) fn deferred_menu(
    id: impl Into<ElementId>,
    trigger: base::Button,
    selected: usize,
    store: Entity<crate::bridge::Store>,
    cx: &App,
    items: impl FnOnce() -> Vec<MenuItem> + 'static,
) -> ActionMenu {
    let t = store.read(cx).theme();
    ActionMenu {
        id: id.into(),
        mouse: gpui_kit::MouseButton::Left,
        controlled: None,
        sample: None,
        fit: true,
        rove: None,
        trigger,
        initial: Some(selected),
        gap: t.metrics.spacing[0],
        motion: t.motion,
        height: t.metrics.h32,
        anchor: Anchor::TopLeft,
        list: Box::new(move |cx| {
            let t = store.read(cx).theme();
            menu(items()).selected(selected).rows(t, floating(t))()
        }),
    }
}

pub(crate) fn title_menu(trigger: base::Button, store: Entity<crate::bridge::Store>, t: &Theme) -> gpui_kit::AnyElement {
    ActionMenu {
        id: "title-popover".into(),
        mouse: gpui_kit::MouseButton::Left,
        controlled: None,
        sample: None,
        fit: false,
        rove: None,
        trigger,
        anchor: Anchor::TopRight,
        initial: None,
        gap: t.metrics.spacing[0],
        height: t.metrics.h32,
        motion: t.motion,
        list: Box::new(move |cx| {
            let s = store.read(cx);
            let items = crate::shortcuts::menu(s);
            let last = items.len() - 1;
            let theme = s.theme();
            menu(items).separators(vec![2, last]).rows(theme, floating(theme))()
        }),
    }
    .into_any_element()
}

type Actions = Rc<Vec<Option<(MenuAction, bool)>>>;
struct Row {
    divider: Option<Div>,
    button: base::Button,
    content: Div,
}
struct MenuList {
    outer: Div,
    rows: Vec<Row>,
    actions: Actions,
    selected: Option<usize>,
    highlight: Hsla,
    pointer: Hsla,
    radius: f32,
    motion: rokan_app::theme::MotionTokens,
    fade: super::Fade,
    texts: Vec<(SharedString, Option<SharedString>, f32)>,
    submenus: Vec<Option<MenuList>>,
    sizes: (f32, f32),
    fixed: f32,
    bounds: (f32, f32),
}

#[derive(Clone)]
struct Cursor {
    row: Entity<Option<usize>>,
    level: Entity<Option<usize>>,
    popup: Entity<base::PopoverState>,
}
impl Cursor {
    fn set(&self, level: Option<usize>, row: Option<usize>, cx: &mut App) {
        self.level.update(cx, |s, _| *s = level);
        self.row.update(cx, |s, cx| {
            *s = row;
            cx.notify()
        });
    }
    fn choose(&self, i: usize, actions: &Actions, opens: &[bool], w: &mut Window, cx: &mut App) {
        if opens.get(i) == Some(&true) {
            self.set(Some(i), None, cx)
        } else if let Some(Some((action, stays))) = actions.get(i) {
            if !stays {
                self.popup.update(cx, |p, cx| p.dismiss(w, cx))
            }
            action(w, cx);
        }
    }
}

impl MenuList {
    fn width(&self, w: &Window) -> f32 {
        let style = w.text_style();
        let shape = |text: &SharedString, size: f32| f32::from(w.text_system().shape_line(text.clone(), px(size), &[style.to_run(text.len())], None).width);
        let widest = self
            .texts
            .iter()
            .map(|(label, key, extra)| shape(label, self.sizes.0) + key.as_ref().map_or(0., |key| shape(key, self.sizes.1)) + extra)
            .fold(0., f32::max);
        (widest.ceil() + self.fixed).clamp(self.bounds.0, self.bounds.1)
    }
    fn opens(&self) -> Rc<[bool]> {
        self.submenus.iter().map(Option::is_some).collect()
    }
    fn render(self, interactive: Option<Cursor>) -> Div {
        let opens = self.opens();
        let mut surface = self.outer;
        for (i, Row { divider, button, content }) in self.rows.into_iter().enumerate() {
            let selected = self.selected == Some(i);
            let lit = motion::Feedback::new(self.highlight, px(self.radius).into(), self.motion).lit(selected);
            let mut row = button.aria_selected(selected).child(lit).child(content);
            if let Some(cursor) = &interactive
                && self.actions[i].is_some()
            {
                let (hover, click) = (cursor.clone(), cursor.clone());
                let (actions, opens) = (self.actions.clone(), opens.clone());
                row = row
                    .on_hover(move |over, _, cx| {
                        if *over && *hover.row.read(cx) != Some(i) {
                            hover.row.update(cx, |s, cx| {
                                *s = Some(i);
                                cx.notify()
                            });
                        }
                    })
                    .on_click(move |_, w, cx| click.choose(i, &actions, &opens, w, cx));
            }
            surface = surface.child(div().flex_none().children(divider).child(row));
        }
        surface
    }
}

#[derive(Default)]
pub(crate) struct MenuSample {
    requested: Cell<bool>,
    pub ready: Cell<bool>,
}

#[derive(IntoElement)]
struct MenuArea {
    area: Div,
    menu: ActionMenu,
}
impl RenderOnce for MenuArea {
    fn render(mut self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = |name| ElementId::from((self.menu.id.clone(), name));
        let open = w.use_keyed_state(id("open"), cx, |_, _| false);
        let at = w.use_keyed_state(id("at"), cx, |_, _| None);
        let sample = motion::menu(&id("motion"), *open.read(cx), self.menu.motion, w, cx);
        let shown = *open.read(cx) || sample.opacity > 0.;
        let place = *at.read(cx);
        self.menu.controlled = Some((open.clone(), sample));
        super::context_area(self.area, move |opening, _, cx| {
            at.write(
                cx,
                match opening {
                    super::Opening::Pointer(at) => Some(at),
                    super::Opening::Keyboard => None,
                },
            );
            open.write(cx, true);
        })
        .when(shown, |e| {
            e.child(match place {
                Some(at) => gpui_kit::anchored().position(at).snap_to_window().child(self.menu).into_any_element(),
                None => div().absolute().left_0().bottom_0().child(self.menu).into_any_element(),
            })
        })
    }
}

#[derive(IntoElement)]
pub(crate) struct ActionMenu {
    pub sample: Option<Rc<MenuSample>>,
    pub(crate) fit: bool,
    mouse: gpui_kit::MouseButton,
    controlled: Option<(Entity<bool>, motion::Popup)>,
    pub(crate) rove: Option<Rove>,
    id: ElementId,
    pub(super) trigger: base::Button,
    list: Box<dyn FnOnce(&App) -> MenuList>,
    pub(super) anchor: Anchor,
    initial: Option<usize>,
    gap: f32,
    motion: rokan_app::theme::MotionTokens,
    height: f32,
}
impl RenderOnce for ActionMenu {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let initial = self.initial;
        let cursor = w.use_keyed_state(ElementId::NamedChild(self.id.clone().into(), "cursor".into()), cx, |_, _| initial);
        let level = w.use_keyed_state(ElementId::NamedChild(self.id.clone().into(), "level".into()), cx, |_, _| None::<usize>);
        let focus = w
            .use_keyed_state(ElementId::NamedChild(self.id.clone().into(), "focus".into()), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let trigger_focus = match &self.rove {
            Some((true, focus, _)) => focus.row().clone(),
            _ => w
                .use_keyed_state(ElementId::NamedChild(self.id.clone().into(), "trigger".into()), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone(),
        };
        let disabled = self.trigger.is_disabled();
        let reset = (cursor.clone(), level.clone());
        let controlled = self.controlled.is_some();
        let (open, sample) = self.controlled.unwrap_or_else(|| {
            let open = w.use_keyed_state(ElementId::NamedChild(self.id.clone().into(), "shown".into()), cx, |_, _| false);
            if disabled && *open.read(cx) {
                open.update(cx, |open, _| *open = false);
            }
            let sample = motion::menu(&self.id, *open.read(cx), self.motion, w, cx);
            (open, sample)
        });
        let visible = *open.read(cx) && !disabled;
        if let Some(shot) = &self.sample {
            shot.ready.set(false);
            if !disabled && !shot.requested.replace(true) {
                let handle = trigger_focus.clone();
                w.on_next_frame(move |w, cx| {
                    handle.focus(w, cx);
                    handle.dispatch_action(&base::actions::Confirm { secondary: false }, w, cx);
                });
            }
        }
        let fit = self.fit.then(|| {
            w.use_keyed_state(ElementId::NamedChild(self.id.clone().into(), "trigger-width".into()), cx, |_, _| {
                Rc::new(Cell::new(0.))
            })
            .read(cx)
            .clone()
        });
        let trigger = match &self.rove {
            Some((selected, focus, pick)) => {
                let (selected, row, pick) = (*selected, focus.row().clone(), pick.clone());
                super::list_nav::rove(self.trigger, selected, focus).on_mouse_down(gpui_kit::MouseButton::Right, move |_, w, cx| {
                    if !selected {
                        pick(cx)
                    }
                    row.focus(w, cx)
                })
            }
            None => self.trigger,
        };
        let trigger = if self.mouse == gpui_kit::MouseButton::Right && !controlled {
            super::context_key(trigger, |w, cx| w.dispatch_action(Box::new(base::actions::Confirm { secondary: false }), cx))
        } else {
            // The popover opens on Enter, not the button.
            trigger.key_context(gpui_kit::KeyContext::default())
        };
        let trigger = motion::press(trigger, self.id.clone(), self.motion, self.anchor == Anchor::TopRight, self.height, w, cx).0;
        let anchor = self.anchor;
        let gap = self.gap;
        let measured = fit.clone();
        let place = sample.place();
        let rise = sample.rise();
        let at_level = level.clone();
        let surface = move |mut list: MenuList, w: &Window, cx: &App| {
            let open = (*at_level.read(cx)).filter(|i| list.submenus.get(*i).is_some_and(Option::is_some));
            if let Some(sub) = open.and_then(|i| list.submenus[i].take()) {
                list = sub;
            }
            let trigger = fit.as_ref().map_or(0., |width| width.get());
            let width = list.width(w).max(trigger).min(f32::from(crate::frame::inner_size(w).width) - 2. * gap);
            list.outer = list.outer.opacity(sample.opacity).w(px(width)).top(px(rise));
            (list, open)
        };
        let id = self.id.clone();
        let popup = base::Popover::new(self.id)
            .mouse_button(self.mouse)
            .anchor(anchor)
            .offset(px(self.gap))
            .trigger(trigger.track_focus(&trigger_focus))
            .on_position(move |at, trigger| {
                place(at, trigger);
                if let Some(width) = &measured {
                    width.set(f32::from(trigger.size.width))
                }
            })
            .when(controlled || disabled, |popup| popup.open(visible))
            .track_focus(&focus)
            .on_open_change(move |shown, _, cx| {
                open.update(cx, |flag, cx| {
                    *flag = *shown;
                    cx.notify()
                });
                if *shown && (*reset.0.read(cx) != initial || reset.1.read(cx).is_some()) {
                    reset.1.update(cx, |s, _| *s = None);
                    reset.0.update(cx, |s, cx| {
                        *s = initial;
                        cx.notify()
                    });
                }
            });
        if !visible && sample.opacity > 0. {
            let (mut list, _) = surface((self.list)(cx), w, cx);
            list.rows = list
                .rows
                .into_iter()
                .map(|row| Row {
                    button: row.button.disabled(true),
                    ..row
                })
                .collect();
            return base::Popup::new((id, "exit"), popup)
                .anchor(anchor)
                .offset(px(self.gap))
                .content(list.render(None))
                .into_any_element();
        }
        popup
            .content(move |_, w, cx| {
                if let Some(shot) = self.sample {
                    shot.ready.set(visible && sample.opacity == 1. && sample.scale == 1. && focus.is_focused(w));
                }
                let owner = w.current_view();
                let popup = cx.weak_entity();
                w.use_keyed_state(("menu-blur", cx.entity_id()), cx, |w, cx| {
                    let active = focus.clone();
                    let tab = cx.intercept_keystrokes(move |event, w, cx| {
                        if event.keystroke.key == "tab" && active.is_focused(w) {
                            trigger_focus.focus(w, cx);
                        }
                    });
                    let blur = w.on_focus_out(&focus, cx, move |_, w, cx| {
                        let _ = popup.update(cx, |state, cx| state.dismiss(w, cx));
                        cx.notify(owner);
                    });
                    (tab, blur)
                });
                let (mut list, open) = surface((self.list)(cx), w, cx);
                let scroll = w
                    .use_keyed_state(("menu-scroll", cx.entity_id()), cx, |_, _| gpui_kit::ScrollHandle::new())
                    .read(cx)
                    .clone();
                let actions = list.actions.clone();
                let opens = list.opens();
                let cursor = Cursor {
                    row: cursor,
                    level,
                    popup: cx.entity(),
                };
                let live = move |row: &Entity<Option<usize>>, cx: &App| (*row.read(cx)).filter(|i| actions.get(*i).is_some_and(Option::is_some));
                list.selected = live(&cursor.row, cx);
                if !keyboard_input(w) {
                    list.highlight = list.pointer;
                }
                let actions = list.actions.clone();
                let back = cursor.clone();
                let (clear, fade) = (list.fade.height, list.fade.clone());
                super::scroll("items", list.render(Some(cursor.clone())), ScrollAxis::Vertical)
                    .handle(&scroll)
                    .fade(fade)
                    .max_h(crate::frame::inner_size(w).height - px(self.gap * 2.))
                    .role(Role::Menu)
                    .track_focus(&focus)
                    .on_action(move |_: &base::actions::Cancel, _, cx| match open {
                        Some(i) => back.set(None, Some(i), cx),
                        None => cx.propagate(),
                    })
                    .on_key_down(move |ev, w, cx| {
                        let current = live(&cursor.row, cx);
                        let enabled: Vec<usize> = (0..actions.len()).filter(|i| actions[*i].is_some()).collect();
                        let at = current.and_then(|c| enabled.iter().position(|i| *i == c));
                        let reveal = |p: usize| super::reveal_item(&scroll, enabled[p], clear);
                        let arrow = super::arrows(at, enabled.len()).wrap().reveal(&reveal).key(ev, w, cx).map(|p| enabled[p]);
                        let next = match ev.keystroke.key.as_str() {
                            _ if arrow.is_some() => arrow,
                            key @ ("enter" | "right" | "space")
                                if key == "enter"
                                    || current.is_some_and(|i| match key {
                                        "right" => opens.get(i) == Some(&true),
                                        _ => matches!(&actions[i], Some((_, true))),
                                    }) =>
                            {
                                if let Some(i) = current {
                                    cursor.choose(i, &actions, &opens, w, cx);
                                }
                                return cx.stop_propagation();
                            }
                            "left" if open.is_some() => {
                                cursor.set(None, open, cx);
                                return cx.stop_propagation();
                            }
                            _ => return,
                        };
                        cx.stop_propagation();
                        if *cursor.row.read(cx) != next {
                            cursor.row.update(cx, |s, cx| {
                                *s = next;
                                cx.notify()
                            });
                        }
                    })
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    #[gpui_kit::test]
    fn menu_list_has_no_popup_surface(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            div().child(menu(vec![MenuItem::new("Files", Glyph::Folder, |_, _| {})]).selected(0).list(&s.theme))
        });
        cx.update(|w, cx| {
            let t = &s.read(cx).theme;
            let scene = w.painted_scene();
            assert!(scene.quads.iter().any(|q| q.background.as_solid() == Some(t.color(SelectionNav))));
            assert!(
                !scene
                    .quads
                    .iter()
                    .any(|q| q.background.as_solid() == Some(t.color(PanelRaised)) || q.border_color == t.color(Border))
            );
            assert!(scene.shadows.is_empty());
        });
    }
    #[gpui_kit::test]
    fn menu_tracks_focus_and_disabled_trigger(cx: &mut TestAppContext) {
        for cause in ["tab", "disabled", "escape", "redirect"] {
            let (view, cx) = fixture(cx, 100, |s, _| {
                let trigger = control("more", "More", &s.theme).disabled(!s.events.is_empty()).child("More");
                div()
                    .child(menu(vec![MenuItem::new("Choice", Glyph::Copy, |_, _| {})]).build("menu", trigger, &s.theme))
                    .child(text_input(&s.input, &s.theme).build())
            });
            key(cx, "tab");
            key(cx, "enter");
            cx.update(|w, _| assert!(w.try_find_by_label("Choice").is_some()));
            if cause == "redirect" {
                cx.update(|w, cx| gpui_kit::Focusable::focus_handle(&view.read(cx).input, cx).focus(w, cx));
                draw(cx);
            } else if cause == "disabled" {
                view.update(cx, |s, cx| {
                    s.events.push(1);
                    cx.notify()
                });
                draw(cx);
            } else {
                key(cx, cause);
            }
            cx.update(|w, _| {
                assert!(w.try_find_by_label("Choice").is_none(), "{cause}");
                if matches!(cause, "tab" | "redirect") {
                    assert_eq!(w.find_by_label("Name").focused(), Some(true));
                }
                if cause == "escape" {
                    assert_eq!(w.find("more").focused(), Some(true));
                }
            });
            if cause == "disabled" {
                view.update(cx, |s, cx| {
                    s.events.clear();
                    cx.notify()
                });
                crate::shot::finish_frames(cx);
                cx.update(|w, cx| {
                    assert!(w.try_find_by_label("Choice").is_none(), "re-enabling leaves it closed");
                    assert_eq!(w.simulate_next_frame(cx), 0, "at rest once re-enabled");
                });
                click(cx, "more");
                crate::shot::finish_frames(cx);
                cx.update(|w, _| assert!(w.try_find_by_label("Choice").is_some(), "opens again"));
            }
        }
    }

    #[gpui_kit::test]
    fn a_label_that_is_cut_shows_whole_in_a_tooltip(cx: &mut TestAppContext) {
        const LONG: &str = "production-database-replica-with-a-long-name.eu-central.example.com";
        let (_, cx) = fixture(cx, 100, |s, _| {
            let item = MenuItem::choice(LONG, false, |_, _| {}).stays();
            div().child(menu(vec![item]).build("hosts", control("more", "More", &s.theme).child("More"), &s.theme))
        });
        click(cx, "more");
        crate::shot::finish_frames(cx);
        let label = cx.debug_bounds("menu-label").unwrap().center();
        cx.simulate_mouse_move(label, None, Default::default());
        crate::shot::finish_frames(cx);
        assert!(cx.debug_bounds(format!("tooltip: {LONG}").leak()).is_some());
    }

    #[gpui_kit::test]
    fn menu_keyboard_and_dismiss(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let entries = ["One", "Disabled", "Three"]
                .into_iter()
                .enumerate()
                .map(|(i, name)| {
                    let owner = cx.entity();
                    MenuItem::new(name, Glyph::Copy, move |_, cx| owner.update(cx, |s, _| s.events.push(i))).disabled(i == 1)
                })
                .collect();
            div().child(menu(entries).build("actions", control("more", "More", &s.theme).child("More"), &s.theme))
        });
        click(cx, "more");
        for (k, name) in [("down", "One"), ("down", "Three"), ("up", "One"), ("up", "Three")] {
            key(cx, k);
            cx.update(|w, _| assert_eq!(w.find_by_label(name).selected(), Some(true)));
        }
        key(cx, "enter");
        for close in ["enter", "escape", "outside"] {
            if close != "enter" {
                click(cx, "more");
                cx.update(|w, _| assert!(w.try_find_by_label("One").is_some()));
                if close == "outside" {
                    cx.simulate_click(point(px(500.), px(400.)), Default::default());
                    draw(cx);
                } else {
                    key(cx, close);
                }
            }
            cx.update(|w, _| assert!(w.try_find_by_label("One").is_none()));
        }
        s.read_with(cx, |s, _| assert_eq!(s.events, [2]));
    }

    #[gpui_kit::test]
    fn the_pointer_lights_rows_softer_than_the_keyboard(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let entries = ["One", "Two"].into_iter().map(|name| MenuItem::new(name, Glyph::Copy, |_, _| {})).collect();
            div().child(menu(entries).build("actions", control("more", "More", &s.theme).child("More"), &s.theme))
        });
        let [hover, nav] = s.read_with(cx, |s, _| [HoverRow, SelectionNav].map(|name| s.theme.color(name)));
        let fill = |cx: &mut VisualTestContext, name: &str| {
            frame(cx, std::time::Duration::from_secs(1));
            cx.update(|w, _| {
                let row = w.find_by_label(name).bounds().scale(w.scale_factor());
                let fills: Vec<_> = w
                    .painted_scene()
                    .quads
                    .iter()
                    .filter(|q| row.contains(&q.bounds.center()))
                    .filter_map(|q| q.background.as_solid())
                    .collect();
                (fills.contains(&hover), fills.contains(&nav))
            })
        };
        click(cx, "more");
        let two = cx.update(|w, _| w.find_by_label("Two").bounds().center());
        cx.simulate_mouse_move(two, None, Default::default());
        assert_eq!(fill(cx, "Two"), (true, false));
        key(cx, "up");
        assert_eq!(fill(cx, "One"), (false, true));
    }

    #[gpui_kit::test]
    fn changing_input_over_the_lit_row_leaves_the_other_rows_at_rest(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, _| {
            let entries = ["One", "Two", "Three", "Four"]
                .into_iter()
                .map(|name| MenuItem::new(name, Glyph::Copy, |_, _| {}))
                .collect();
            div().child(menu(entries).build("actions", control("more", "More", &s.theme).child("More"), &s.theme))
        });
        click(cx, "more");
        frame(cx, std::time::Duration::from_secs(1));
        key(cx, "up");
        frame(cx, std::time::Duration::from_secs(1));
        let lit = cx.update(|w, _| {
            ["One", "Two", "Three", "Four"]
                .into_iter()
                .find(|name| w.find_by_label(name).selected() == Some(true))
                .unwrap()
        });
        let at = cx.update(|w, _| w.find_by_label(lit).bounds().center());
        cx.simulate_mouse_move(at, None, Default::default());
        draw(cx);
        frame(cx, std::time::Duration::from_millis(16));
        assert_eq!(cx.update(|w, cx| w.simulate_next_frame(cx)), 0, "no frames for rows that stay dark");
        key(cx, "up");
        frame(cx, std::time::Duration::from_secs(1));
        assert_eq!(cx.update(|w, cx| w.simulate_next_frame(cx)), 0, "nothing pending at rest");
    }

    #[gpui_kit::test]
    fn menus_slide_in_from_their_trigger_at_full_width(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, _| {
            let more = |id: &'static str| {
                let entries = vec![MenuItem::new(format!("{id} one"), Glyph::Copy, |_, _| {})];
                menu(entries).build(id, control(id, id, &s.theme).child(id), &s.theme)
            };
            div()
                .size_full()
                .child(more("top"))
                .child(div().absolute().bottom(px(4.)).left_0().child(more("bottom")))
        });
        let row = |cx: &mut VisualTestContext, label: &str| cx.update(|w, _| w.find_by_label(label).bounds());
        for (trigger, label, below) in [("top", "top one", true), ("bottom", "bottom one", false)] {
            click(cx, trigger);
            frame(cx, std::time::Duration::from_millis(16));
            frame(cx, std::time::Duration::from_millis(30));
            let entering = row(cx, label);
            frame(cx, std::time::Duration::from_secs(1));
            let rest = row(cx, label);
            let at = cx.update(|w, _| w.find(trigger).bounds());
            assert_eq!(rest.top() > at.top(), below, "{trigger}");
            assert_eq!(entering.top() < rest.top(), below, "{trigger}: {entering:?} {rest:?}");
            assert_ne!(entering.top(), rest.top());
            assert_eq!(entering.size.width, rest.size.width, "{trigger}");
            key(cx, "escape");
            frame(cx, std::time::Duration::from_secs(1));
        }
    }

    #[gpui_kit::test]
    fn a_menu_that_shrinks_while_open_ignores_the_lost_row(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let entries = ["One", "Two", "Three"][..3 - s.events.len()]
                .iter()
                .map(|name| MenuItem::new(*name, Glyph::Copy, |_, _| {}))
                .collect();
            div().child(menu(entries).build("actions", control("more", "More", &s.theme).child("More"), &s.theme))
        });
        click(cx, "more");
        key(cx, "up");
        cx.update(|w, _| assert_eq!(w.find_by_label("Three").selected(), Some(true)));
        s.update(cx, |s, cx| {
            s.events.extend([0, 0]);
            cx.notify()
        });
        draw(cx);
        for k in ["right", "left", "enter", "down"] {
            key(cx, k);
        }
        cx.update(|w, _| assert_eq!(w.find_by_label("One").selected(), Some(true)));
    }

    #[gpui_kit::test]
    fn submenus_open_in_place_and_go_back(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let owner = cx.entity();
            let entries = vec![
                MenuItem::new("Open", Glyph::ArrowSquareOut, |_, _| {}),
                MenuItem::submenu(
                    "Move",
                    Glyph::Folder,
                    vec![MenuItem::new("Here", Glyph::Folder, move |_, cx| owner.update(cx, |s, _| s.events.push(7)))],
                ),
            ];
            div().child(menu(entries).build("actions", control("more", "More", &s.theme).child("More"), &s.theme))
        });
        let shown = |label: &str, cx: &mut VisualTestContext| cx.update(|w, _| w.try_find_by_label(label).is_some());
        click(cx, "more");
        for (open, back) in [("right", "left"), ("enter", "escape")] {
            key(cx, "down");
            key(cx, "down");
            key(cx, open);
            assert!(shown("Here", cx) && !shown("Open", cx), "{open}");
            key(cx, back);
            assert!(shown("Open", cx) && !shown("Here", cx), "{back}");
            cx.update(|w, _| assert_eq!(w.find_by_label("Move").selected(), Some(true)));
            key(cx, "escape");
            assert!(!shown("Open", cx));
            click(cx, "more");
        }
        click(cx, ("menu-item", 1usize));
        assert!(shown("Here", cx));
        click(cx, ("menu-item", 0usize));
        assert!(!shown("Here", cx));
        s.read_with(cx, |s, _| assert_eq!(s.events, [7]));
    }

    fn opened<'a>(label: &'static str, cx: &'a mut TestAppContext) -> (Entity<Fixture>, &'a mut VisualTestContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let label = s.submitted.clone();
            let trigger = control("more", "More", &s.theme).child("More");
            div().size_full().child(
                div()
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .child(menu(vec![MenuItem::new(label, Glyph::Copy, |_, _| {})]).build("menu", trigger, &s.theme)),
            )
        });
        s.update(cx, |s, cx| {
            s.submitted = label.into();
            cx.notify()
        });
        draw(cx);
        click(cx, "more");
        frame(cx, std::time::Duration::from_secs(1));
        (s, cx)
    }

    #[gpui_kit::test]
    fn multi_line_labels_show_on_one_line(cx: &mut TestAppContext) {
        let (_, cx) = opened("echo one\necho two", cx);
        cx.update(|w, _| assert!(w.try_find_by_label("echo one echo two").is_some()));
    }

    #[gpui_kit::test]
    fn menu_width_follows_its_widest_row_and_stays_in_the_window(cx: &mut TestAppContext) {
        let long = "A very long menu label that cannot fit in any menu without being cut short at the end";
        for (label, short) in [("Copy", true), (long, false)] {
            let (s, cx) = opened(label, cx);
            cx.update(|w, cx| {
                let m = &s.read(cx).theme.metrics;
                let row = w.find_by_label(label).bounds();
                let width = row.size.width + px(2. * (m.spacing[0] + m.separator));
                if short {
                    assert!(width < px(m.sidebar_width) && width >= px(m.spacing[6] * 5.), "{width:?}");
                } else {
                    assert_eq!(width, px(m.spacing[6] * 10.));
                }
                let window = w.viewport_size();
                assert!(row.right() <= window.width && row.bottom() <= window.height, "{row:?} {window:?}");
                assert!(row.left() >= px(0.) && row.top() >= px(0.), "{row:?}");
            });
        }
    }

    #[test]
    fn choices_draw_only_a_check_when_on() {
        struct List(Theme);
        impl Render for List {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().child(
                    menu(vec![
                        MenuItem::new("Copy", Glyph::Copy, |_, _| {}),
                        MenuItem::choice("On", true, |_, _| {}),
                        MenuItem::choice("Off", false, |_, _| {}),
                        MenuItem::choice_with_icon("Key", Glyph::Key, true, |_, _| {}),
                    ])
                    .list(&self.0),
                )
            }
        }
        let core = crate::bridge::quiet(rokan_app::backend::mock::MockScenario::Showcase);
        let theme = Theme::new(&core.settings().theme());
        core.shutdown();
        let mut window = crate::bridge::asset_app().open_window(|_, _| List(theme));
        window.draw();
        window.update(|view, w, _| {
            let sprites = &w.painted_scene().monochrome_sprites;
            let drawn = |label: &str| {
                let row = w.find_by_label(label).bounds().scale(w.scale_factor());
                sprites
                    .iter()
                    .filter(|s| row.contains(&s.bounds.center()))
                    .map(|s| s.bounds.size.width)
                    .collect::<Vec<_>>()
            };
            let icon = px(view.0.metrics.icon).scale(w.scale_factor());
            assert_eq!(drawn("Copy"), [icon]);
            assert_eq!(drawn("On"), [icon]);
            assert!(drawn("Off").is_empty());
            assert_eq!(w.find_by_label("Copy").checked(), None);
            assert_eq!(w.find_by_label("On").checked(), Some(true));
            assert_eq!(w.find_by_label("Off").checked(), Some(false));
            let small = px(view.0.metrics.icon_small).scale(w.scale_factor());
            assert_eq!(drawn("Key"), [icon, small]);
            let key = w.find_by_label("Key");
            assert_eq!((key.role(), key.checked()), (Some(gpui_kit::Role::MenuItemCheckBox), Some(true)));
        });
    }

    #[gpui_kit::test]
    fn labels_have_the_line_height_of_other_rows(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let trigger = control("more", "More", &s.theme).child("More");
            div().child(menu(vec![MenuItem::new("Syncthing", Glyph::Copy, |_, _| {})]).build("menu", trigger, &s.theme))
        });
        key(cx, "tab");
        key(cx, "enter");
        let body = s.read_with(cx, |s, _| s.theme.metrics.body);
        let height = cx.debug_bounds("menu-label").unwrap().size.height;
        assert!(height >= px((body * super::super::ROW_LINE).floor()), "{height:?}");
    }

    #[gpui_kit::test]
    fn closed_menus_do_not_build_their_labels(cx: &mut TestAppContext) {
        use std::sync::Arc;
        let (s, cx) = fixture(cx, 100, |_, _| div());
        s.read_with(cx, |s, _| {
            let label: Arc<str> = "An action name long enough for shared storage".into();
            let item = MenuItem::new(label.clone(), Glyph::Copy, |_, _| {});
            let before = Arc::strong_count(&label);
            let open = menu(vec![item]).rows(&s.theme, div());
            assert_eq!(Arc::strong_count(&label), before);
            let _list = open();
            assert!(Arc::strong_count(&label) > before);
        });
    }
}
