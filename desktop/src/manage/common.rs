//! Mirrors ManagePage.swift and Services.swift.
//! Groups::table wraps every item of a group in the group's key and a row carries its business key as id, so ids
//! inside only need to be unique within their row, and focus, an open menu or hover stay with the item when a
//! filter or a refresh moves it.
pub use super::toolbar::ManageToolbar;
use super::*;
use gpui_kit::{ScrollHandle, SharedString};

#[derive(Default)]
pub(super) struct Output {
    pub(super) text: SharedString,
    scroll: ScrollHandle,
}
impl From<String> for Output {
    fn from(text: String) -> Self {
        Self {
            text: text.into(),
            scroll: Default::default(),
        }
    }
}
impl Output {
    pub(super) fn copy_button(&self, id: &'static str, theme: &Theme) -> ui::ButtonFace {
        let text = self.text();
        ui::button(t("ui-site-copy"), ui::ButtonKind::Text, ui::ControlSize::Compact)
            .id(id)
            .icon(Glyph::Copy)
            .on_click(move |_, _, cx| ui::clipboard::copy(text.to_string(), cx))
            .build(theme)
    }
    pub(super) fn with_copy(&self, id: &'static str, copy: &'static str, theme: &Theme) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(theme.metrics.spacing[1]))
            .child(self.view(id, theme))
            .child(self.copy_button(copy, theme).self_start())
    }
    pub(super) fn text(&self) -> SharedString {
        self.text.clone()
    }
    pub(super) fn view(&self, id: &'static str, theme: &Theme) -> ui::Scroll {
        ui::panel_output(id, self.text(), &self.scroll, theme).debug_selector(move || id.into())
    }
}

pub struct InspectorHeader {
    pub title: AnyElement,
    pub actions: Option<AnyElement>,
}

pub struct ManageRow {
    pub current: bool,
    pub persistent: bool,
    pub list: ui::list_nav::ListFocus,
}
impl ManageRow {
    pub fn view(
        self,
        id: impl Into<gpui_kit::ElementId>,
        label: impl Into<gpui_kit::SharedString>,
        content: impl IntoElement,
        actions: impl IntoElement,
        theme: &Theme,
        select: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let m = &theme.metrics;
        let id = id.into();
        let row = div()
            .id(id.clone())
            .child(ui::RowHover)
            .flex()
            .items_center()
            .h(px(m.h32))
            .px(px(m.spacing[2]))
            .w_full();
        let row = ui::fill(row, self.current, ui::RowKind::Table, theme);
        let button = ui::row_semantics(ui::control(id, label, theme), self.current, ui::RowKind::Table)
            .selected(self.current)
            .flex_1()
            .min_w_0()
            .h_full()
            .justify_start()
            .child(content)
            .on_click(select);
        let show = self.current || self.persistent;
        ui::row_rule(row, theme)
            .child(ui::list_nav::rove(button, self.current, &self.list))
            .child(ui::hover_actions(div().flex().justify_end().w(px(m.h28 * 3.)).child(actions), show, theme))
    }
}
type ApplySearch = fn(&mut ManageStore, String, &mut Context<ManageStore>);
pub(super) struct PendingSearch(gpui_kit::WeakEntity<base::input::InputState>, ApplySearch);
impl ManageStore {
    pub(super) fn schedule_search(&mut self, key: &'static str, cx: &mut Context<Self>) {
        self.debounce(
            key,
            Duration::from_millis(250),
            move |m, cx| {
                if let Some(PendingSearch(input, apply)) = m.searches.remove(key)
                    && let Some(input) = input.upgrade()
                {
                    apply(m, ui::input_value(&input, cx).to_string(), cx)
                }
            },
            cx,
        )
    }
}
pub struct ManageSearch(pub(super) Entity<base::input::InputState>);
impl ManageSearch {
    pub fn new(key: &'static str, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App, apply: ApplySearch) -> Self {
        let input = ui::input_state(t(key), t(key), false, w, cx);
        store.update(cx, |_, cx| {
            cx.subscribe(&input, move |m, i, e: &base::input::InputEvent, cx| {
                if matches!(e, base::input::InputEvent::Change) {
                    m.searches.insert(key, PendingSearch(i.downgrade(), apply));
                    m.schedule_search(key, cx)
                }
            })
            .detach()
        });
        Self(input)
    }
    pub fn view(&self, theme: &Theme) -> Div {
        div()
            .w(px(theme.metrics.dock_min))
            .min_w_0()
            .child(ui::text_input(&self.0, theme).icon(Glyph::MagnifyingGlass).build())
    }
}
pub struct ManageErrorBar;
impl ManageErrorBar {
    pub fn view(store: &Entity<ManageStore>, theme: &Theme, cx: &App) -> Option<Div> {
        let issue = store.read(cx).issue()?;
        let owner = store.clone();
        let mut banner = ui::panel_banner(issue.message.clone(), theme).alert();
        if !issue.action.is_empty() {
            banner = ui::panel_banner(tf("ui-manage-failed-action", &[("action", Arg::Str(issue.action.clone()))]), theme)
                .detail(issue.message.clone())
                .alert()
        }
        let m = store.read(cx);
        if m.local_issue.is_some() || m.snapshot.issue.is_some() {
            banner = banner.dismiss("manage-dismiss", move |_, _, cx| {
                owner.update(cx, |s, cx| {
                    s.local_issue = None;
                    s.model.dismiss_issue();
                    s.sync(s.model.state(), cx);
                    cx.notify()
                })
            });
        }
        Some(
            div()
                .flex()
                .flex_col()
                .child(banner)
                .when_some(issue.detail.as_ref().filter(|d| !d.is_empty()), |e, d| {
                    e.child(ui::diagnostic("manage-diagnostic", d.clone(), theme))
                }),
        )
    }
}

pub(super) fn info_header(theme: &Theme) -> Div {
    ui::panel_header(theme)
        .text_size(px(theme.metrics.caption))
        .text_color(theme.color(TextTertiary))
}

pub(super) fn empty_search(theme: &Theme) -> Div {
    div().p(px(theme.metrics.spacing[3])).child(t("ui-search-empty"))
}

pub(super) fn columns(header: bool, theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(px(m.spacing[1]))
        .whitespace_nowrap()
        .text_size(px(if header { m.caption } else { m.body }))
        .text_color(theme.color(if header { TextTertiary } else { Text }))
        .when(header, |d| d.px(px(m.spacing[2])).h(px(m.h28)).flex_none())
}

pub(super) fn header(
    title: String,
    count: Option<usize>,
    open: bool,
    theme: &Theme,
    click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let button = ui::disclosure("group", title.clone(), open)
        .build(theme)
        .justify_start()
        .flex_1()
        .min_w_0()
        .gap(px(theme.metrics.spacing[1]))
        .h_full()
        .child(div().truncate().child(title))
        .when_some(count, |d, n| d.child(div().text_color(theme.color(TextTertiary)).child(n.to_string())))
        .on_click(click);
    ui::panel_header(theme)
        .bg(theme.color(Panel))
        .text_color(theme.color(TextSecondary))
        .text_size(px(theme.metrics.caption))
        .child(button)
}

#[derive(Default)]
pub(super) struct Groups {
    ranges: Vec<(usize, gpui_kit::ElementId, std::ops::Range<usize>, ui::motion::Expansion)>,
    count: usize,
    empty: Option<AnyElement>,
}
impl Groups {
    pub fn empty(&mut self, message: impl IntoElement) {
        self.empty = Some(message.into_any_element())
    }
    pub fn add(&mut self, index: usize, key: gpui_kit::ElementId, n: usize, fold: ui::motion::Expansion) {
        let end = self.count + 1 + if fold.shown() { n } else { 0 };
        self.ranges.push((index, key, self.count..end, fold));
        self.count = end;
    }
    pub fn table(
        self,
        id: &'static str,
        scroll: &gpui_kit::UniformListScrollHandle,
        rove: Option<(&ui::list_nav::ListFocus, bool, SharedString)>,
        render: impl Fn(usize, Option<usize>, &App) -> Div + 'static,
        navigate: impl Fn(&gpui_kit::KeyDownEvent, &mut Window, &mut App) -> Option<(usize, usize)> + 'static,
    ) -> AnyElement {
        let (handle, count) = (scroll.clone(), self.count);
        let list = ui::output_view::rows(id, self.count, scroll, false, {
            let ranges = self.ranges.clone();
            move |visible, _, cx| {
                visible
                    .map(|i| {
                        let (group, key, range, fold) = &ranges[ranges.partition_point(|(_, _, r, _)| r.end <= i)];
                        match (i - range.start).checked_sub(1) {
                            Some(row) => fold.body(key.clone(), render(*group, Some(row), cx).opacity(fold.progress)).into_any_element(),
                            None => render(*group, None, cx).id(key.clone()).into_any_element(),
                        }
                    })
                    .collect()
            }
        });
        let ranges = self.ranges;
        let area = div()
            .id((gpui_kit::ElementId::from(id), "keys"))
            .flex_1()
            .min_h_0()
            .when(count > 0, |e| e.child(list))
            .children(self.empty)
            .on_key_down(move |event, w, cx| {
                if let Some((g, i)) = navigate(event, w, cx)
                    && let Some((_, _, r, _)) = ranges.iter().find(|(index, _, _, _)| *index == g)
                {
                    ui::list_nav::Reveal::reveal(&handle, r.start + 1 + i)
                }
            });
        match rove {
            Some((focus, carried, label)) => ui::list_nav::roving(area, focus, carried, ui::RowKind::Table, label).into_any_element(),
            None => area.into_any_element(),
        }
    }
}
