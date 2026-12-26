//! Mirrors RokanViews/Overview/OverviewPage.swift and OverviewToolbar.swift.
use super::*;
use crate::shortcuts::OpenImporter;
use rokan_app::{
    backend::SourceKind,
    hosts::{HostFilter, HostStatusFilter as Filter, Scope},
    i18n::label_count,
    settings::OverviewMode,
};
use ui::{ButtonKind, ControlSize};

const MODES: [OverviewMode; 3] = [OverviewMode::List, OverviewMode::Matrix, OverviewMode::Topology];

fn index(h: &HostsSnapshot) -> usize {
    h.filters.iter().position(|item| item.filter == h.status_filter).unwrap()
}
fn create(s: &Store, kind: ButtonKind, label: String) -> ui::ButtonFace {
    let group = match &s.hosts().scope {
        Scope::Group { id } => Some(id.clone()),
        _ => None,
    };
    ui::button(label, kind, ControlSize::Regular)
        .id("overview-new")
        .icon(Glyph::Plus)
        .on_click(move |_, w, cx| {
            w.dispatch_action(
                Box::new(crate::shortcuts::OpenEditor {
                    group: group.clone(),
                    ..Default::default()
                }),
                cx,
            )
        })
        .build(s.theme())
}
fn import(empty: bool, w: &mut Window, cx: &mut App) {
    w.dispatch_action(
        Box::new(OpenImporter {
            kind: empty.then_some(SourceKind::SshConfig),
        }),
        cx,
    )
}
pub(super) fn empty(s: &Store, state: Content) -> Div {
    if state == Content::Loading {
        return div();
    }
    let theme = s.theme();
    let m = &theme.metrics;
    let count = s
        .import()
        .sources
        .iter()
        .find(|item| item.kind == SourceKind::SshConfig && item.available)
        .and_then(|item| item.count);
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(m.spacing[3]))
        .child(crate::welcome::logo(m.h44))
        .child(
            div()
                .text_size(px(m.dialog_title))
                .font_weight(ui::SEMIBOLD)
                .text_color(theme.color(TextEmphasis))
                .child(t("ui-empty-overview")),
        )
        .child(div().text_color(theme.color(TextSecondary)).child(t("ui-empty-hosts-note")))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(m.spacing[2]))
                .child(create(s, ButtonKind::Secondary, t("ui-host-new")))
                .child(
                    ui::button(t("ui-empty-hosts-import"), ButtonKind::Secondary, ControlSize::Regular)
                        .id("overview-import")
                        .on_click(|_, w, cx| import(true, w, cx))
                        .build(theme),
                )
                .children(count.map(|n| {
                    div()
                        .text_size(px(m.caption))
                        .text_color(theme.color(TextTertiary))
                        .child(label_count("ui-empty-configs".into(), n))
                })),
        )
        .child(crate::backup::buttons(s, "overview-restore", ButtonKind::Text))
}
pub(super) fn no_match(s: &Store) -> gpui_kit::Stateful<Div> {
    let h = s.hosts();
    let hosts = s.core().hosts();
    let filter = s.overview.clone();
    ui::empty_state(None, t("ui-hosts-no-match"), None, s.theme())
        .size_full()
        .gap(px(s.theme().metrics.spacing[2]))
        .children(h.no_match_note.clone())
        .child(
            ui::button(t("ui-clear-filter"), ButtonKind::Secondary, ControlSize::Regular)
                .on_click(move |_, w, cx| {
                    if let Some(input) = filter.read(cx).filter.clone() {
                        ui::fill_input(&input, "", w, cx)
                    }
                    hosts.set_query(String::new());
                    hosts.set_scope(Scope::All);
                    hosts.set_status_filter(Filter::All)
                })
                .build(s.theme()),
        )
}
impl HostsView {
    pub(super) fn toolbar(&self, s: &Store, width: f32, w: &Window, cx: &Context<Self>) -> Div {
        let theme = s.theme();
        let m = &theme.metrics;
        let h = s.hosts();
        if s.overview.read(cx).batch.active() {
            return batch::header(s, cx);
        }
        let name = h.title.clone();
        let mut bar = div()
            .w_full()
            .flex()
            .items_center()
            .flex_none()
            .h(px(m.h44))
            .px(px(m.spacing[3]))
            .gap(px(m.spacing[2]))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.color(TextEmphasis))
                    .text_size(px(m.title))
                    .font_weight(ui::SEMIBOLD)
                    .child(name.clone()),
            );
        if h.total == 0 {
            return bar;
        }
        let numbers: Vec<_> = h.filters.iter().map(|item| item.count.to_string()).collect();
        let weight = w.text_style().font_weight;
        let pairs = self.filter_widths.get(
            std::array::from_fn(|i| {
                if i % 2 == 0 {
                    (h.filters[i / 2].title.as_str(), m.body, weight)
                } else {
                    (numbers[i / 2].as_str(), m.caption, weight)
                }
            }),
            w,
        );
        let (batch_label, new_label, import_label) = (t("ui-batch"), t("ui-host-new"), t("ui-host-import"));
        let strip = |texts: &[f32], count: usize| {
            let text: f32 = texts.iter().map(|width| width.ceil()).sum();
            text + count as f32 * (2. * m.spacing[2] + m.accent_line) + m.accent_line
        };
        let filter_width = strip(&pairs, h.filters.len()) + h.filters.len() as f32 * m.spacing[0];
        let views = [t("ui-hosts-list"), t("ui-hosts-matrix"), t("ui-hosts-topology")];
        let [title_width, batch_width, new_width, import_width, view_widths @ ..] = self.label_widths.get(
            [
                (&name, m.title, weight),
                (&batch_label, m.caption, weight),
                (&new_label, m.body, ui::MEDIUM),
                (&import_label, m.body, ui::MEDIUM),
                (&views[0], m.body, weight),
                (&views[1], m.body, weight),
                (&views[2], m.body, weight),
            ],
            w,
        );
        let choices = h
            .filters
            .iter()
            .zip(numbers)
            .map(|(item, n)| ui::Choice::new(item.title.clone()).detail(n))
            .collect();
        let (hosts, filters) = (s.core().hosts(), h.filters.clone());
        let pick = move |i: usize| {
            let filter = filters[i].filter;
            hosts.set_status_filter(if hosts.state().status_filter == filter { Filter::All } else { filter })
        };
        let mode = s.core().settings().overview_mode();
        let button = |text: f32| text + 2. * (m.spacing[2] + m.separator);
        let batch = batch_width + m.icon_small + m.spacing[0] + 2. * m.spacing[1];
        let create_width = button(new_width) + m.icon + m.spacing[0];
        let room = width - 2. * m.spacing[3] - 4. * m.spacing[2] - title_width.min(m.detail_min) - batch - create_width - filter_width;
        let switch = strip(&view_widths, views.len()) + m.spacing[2];
        let menu = m.spacing[2] + m.h32;
        let more = room < switch + m.spacing[1] + button(import_width) + m.spacing[1] + m.h32;
        let folded = more && room < switch + menu;
        let trigger = |key: &'static str, glyph| {
            ui::icon_button(t(key), glyph, ui::IconButtonSize::Toolbar)
                .id(key)
                .look(ui::IconLook::Bare)
                .trigger(theme)
        };
        bar = if !folded || room >= menu {
            bar.child(ui::seg_control(
                "overview-filter",
                choices,
                index(h),
                ControlSize::Regular,
                theme,
                move |i, _, _| pick(*i),
            ))
        } else {
            let item = |(i, item): (usize, &HostFilter)| {
                let pick = pick.clone();
                ui::MenuItem::choice(format!("{} {}", item.title, item.count), i == index(h), move |_, _| pick(i))
            };
            let items = h.filters.iter().enumerate().map(item).collect();
            bar.child(
                ui::menu(items)
                    .selected(index(h))
                    .build("filters", trigger("ui-panel-filter", Glyph::Funnel), theme),
            )
        };
        let start = s.overview.clone();
        let view = cx.entity().downgrade();
        let current = MODES.iter().position(|other| *other == mode).unwrap();
        let show = {
            let view = view.clone();
            move |i: usize, cx: &mut App| {
                let _ = view.update(cx, |s, cx| s.show_mode(MODES[i], cx));
            }
        };
        bar = bar.child(div().flex_1());
        if !folded {
            let show = show.clone();
            bar = bar.child(ui::seg_control(
                "overview-view",
                views.clone().map(ui::Choice::new).into(),
                current,
                ControlSize::Regular,
                theme,
                move |i, _, cx| show(*i, cx),
            ))
        }
        bar = bar.child(
            ui::button(batch_label, ButtonKind::Text, ControlSize::Compact)
                .icon(Glyph::Lightning)
                .id("overview-batch")
                .on_click(move |_, w, cx| start.update(cx, |s, cx| s.start_batch("", w, cx)))
                .build(theme)
                .font_weight(gpui_kit::FontWeight::NORMAL),
        );
        let a = s.overview.clone();
        let refresh = move |_: &mut Window, cx: &mut App| {
            a.update(cx, |s, cx| {
                let hosts = s.core.hosts();
                s.core.tunnels().refresh_topology();
                s.run(async move { hosts.reload().await }, cx)
            })
        };
        if more {
            let mut items: Vec<_> = views
                .into_iter()
                .enumerate()
                .filter(|_| folded)
                .map(|(i, view)| {
                    let show = show.clone();
                    ui::MenuItem::choice(view, current == i, move |_, cx| show(i, cx))
                })
                .collect();
            let mut other = ui::MenuItem::new(import_label, Glyph::DownloadSimple, |w, cx| import(false, w, cx));
            other.separator = folded;
            items.extend([other, ui::MenuItem::new(t("ui-hosts-refresh"), Glyph::ArrowClockwise, refresh)]);
            bar.child(create(s, ButtonKind::Secondary, new_label))
                .child(ui::menu(items).build("overview-more", trigger("ui-more", Glyph::DotsThree), theme))
        } else {
            bar.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[1]))
                    .child(
                        ui::button(import_label, ButtonKind::Secondary, ControlSize::Regular)
                            .id("overview-import")
                            .on_click(|_, w, cx| import(false, w, cx))
                            .build(theme),
                    )
                    .child(create(s, ButtonKind::Secondary, new_label))
                    .child(
                        ui::icon_button(t("ui-hosts-refresh"), Glyph::ArrowClockwise, ui::IconButtonSize::Toolbar)
                            .id("refresh-hosts")
                            .animate_icon()
                            .on_click(move |_, w, cx| refresh(w, cx))
                            .press()
                            .build(theme),
                    ),
            )
        }
    }
}
