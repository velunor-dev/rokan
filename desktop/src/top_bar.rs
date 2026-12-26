//! Mirrors RokanViews/TopBar.swift and TopBarLayout.search.
//! When space runs out the local terminal button loses its title first, then the update button, then pages overflow.
//! The update button keeps its last content while it closes. What fits is decided from its full width and what moves
//! follows its current width, so opening it changes the titles and the overflow once and slides the search field.
use crate::{bridge::Store, shell::Shell, shortcuts, shot::ShotPage, theme::ThemeColorName::*, titlebar::TitleBar, ui};
use gpui_kit::{AnyView, App, Context, Entity, Task, WeakEntity, Window, base, div, prelude::*, px};
use rokan_app::{
    app::AppPage,
    i18n::{label_count, t},
    icons::Icon as Glyph,
    shortcuts::{ShortcutAction as A, shortcut_label_id},
    update::UpdateButton,
};
pub(crate) const PAGES: [(AppPage, &str); 7] = [
    (AppPage::Overview, "ui-nav-overview"),
    (AppPage::Terminal, "ui-nav-terminal"),
    (AppPage::Transfers, "ui-nav-transfers"),
    (AppPage::Containers, "ui-nav-containers"),
    (AppPage::Manage, "ui-nav-manage"),
    (AppPage::Forwards, "ui-nav-forwards"),
    (AppPage::Ai, "ui-nav-ai"),
];
pub struct TopBar {
    owner: WeakEntity<Shell>,
    settings: Entity<crate::settings::SettingsView>,
    update: Option<UpdateButton>,
    pub(crate) field: AnyView,
    activity: AnyView,
    widths: ui::Widths<{ PAGES.len() + 3 }>,
}
pub(crate) fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    if page == ShotPage::UpdateNarrow {
        w.resize(gpui_kit::size(px(960.), px(600.)));
    }
    let settings = shell.read(cx).settings.clone();
    settings.update(cx, |s, cx| {
        s.updates.preview(page == ShotPage::UpdateDownloading);
        cx.notify();
    });
    let store = shell.read(cx).store.clone();
    let motion = store.read(cx).theme().motion;
    if page != ShotPage::UpdateHidden {
        return page.after_transition(motion, w);
    }
    let button = settings.read(cx).updates.button(None).unwrap();
    let top = shell.read(cx).top.clone();
    let hiding = top.update(cx, |top, cx| top.hide(button.version, cx));
    w.spawn(cx, async move |cx| {
        hiding.await;
        let _ = cx.update(|w, _| page.after_transition(motion, w));
    })
    .detach();
}
impl TopBar {
    pub fn new(
        owner: WeakEntity<Shell>,
        store: Entity<Store>,
        settings: Entity<crate::settings::SettingsView>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&store.read(cx).features.transfers.clone(), |_, _, cx| cx.notify()).detach();
        cx.observe(&store.read(cx).features.forwards.clone(), |_, _, cx| cx.notify()).detach();
        Self {
            owner,
            settings,
            update: None,
            field: crate::global_search::field(store.clone(), w, cx),
            activity: crate::overview::activity::popover(store, cx),
            widths: ui::Widths::default(),
        }
    }
    fn hide(&self, version: String, cx: &mut Context<Self>) -> Task<()> {
        let settings = self.owner.upgrade().unwrap().read(cx).store.read(cx).core().settings();
        cx.spawn(async move |_, cx| {
            let saved = settings.hide_update(version).await;
            cx.update(|cx| match saved {
                Ok(()) => ui::show_toast(t("ui-update-hidden"), cx),
                Err(error) => ui::show_failure(error.to_string(), cx),
            })
        })
    }
}
impl Render for TopBar {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.owner.upgrade().unwrap();
        let hidden = owner.read(cx).store.read(cx).settings().update_hidden.clone();
        let update = self.settings.read(cx).updates.button(hidden);
        let waiting = self.settings.read(cx).updates.waiting_for_import;
        let motion = owner.read(cx).store.read(cx).theme().motion;
        let opening = ui::motion::expansion("update-width", update.is_some(), motion, w, cx);
        if update.is_some() || !opening.shown() {
            self.update = update;
        }
        let selected = PAGES.iter().position(|(page, _)| *page == owner.read(cx).page()).unwrap_or(PAGES.len());
        let owner = owner.read(cx);
        let store = &owner.store;
        let tooltip = owner.tooltip;
        let dock = owner.dock();
        let s = store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let core = s.core().clone();
        let mut choices: Vec<_> = PAGES
            .iter()
            .map(|(page, title)| {
                let (count, key) = match page {
                    AppPage::Terminal => (s.sessions().tabs.len() as u32, None),
                    AppPage::Transfers => (s.features.transfers.read(cx).header.running, Some("ui-transfers-running-count")),
                    AppPage::Forwards => (s.features.forwards.read(cx).snapshot.running, Some("ui-forwards-running-count")),
                    _ => (0, None),
                };
                let mut choice = ui::Choice::new(t(title));
                if *page == AppPage::Manage {
                    choice.id = Some("nav-manage");
                }
                if count > 0 {
                    let detail = count.to_string();
                    choice.spoken = Some(format!(
                        "{} {}",
                        choice.title,
                        key.map_or_else(|| detail.clone(), |key: &str| label_count(key.into(), count))
                    ));
                    choice = choice.detail(detail);
                }
                choice
            })
            .collect();
        let open = dock.map_or([None; 3], |d| d.read(cx).open(w, cx));
        let width = f32::from(w.viewport_size().width);
        let margin = m.spacing[2];
        let captions = crate::titlebar::CAPTIONS_WIDTH;
        let local = t("ui-local-terminal");
        let verb = t("ui-update-button");
        let weight = w.text_style().font_weight;
        let widths = self.widths.get(
            std::array::from_fn(|i| match choices.get(i) {
                Some(c) => (c.title.as_ref(), m.body, weight),
                None => ([local.as_str(), verb.as_str(), "100%"][i - PAGES.len()], m.body, ui::MEDIUM),
            }),
            w,
        );
        let extra = widths[PAGES.len()] + m.spacing[2];
        let update_title = widths[PAGES.len() + 1].max(widths[PAGES.len() + 2]) + m.spacing[2];
        let slot = |titled| match self.update {
            Some(_) => m.h32 + m.spacing[0] + if titled { update_title } else { 0. },
            None => 0.,
        };
        let error = dock.and_then(|d| d.read(cx).error.as_ref());
        let right_width = m.h32 * 7. + m.spacing[0] * 7. + m.separator + captions + margin + if error.is_some() { m.icon_small + m.spacing[0] } else { 0. };
        let budget = (width - right_width - m.search_max_width * 0.4 - 3. * margin).max(0.);
        let gap = m.spacing[0];
        let tabs: [f32; PAGES.len()] = std::array::from_fn(|i| widths[i] + 2. * margin);
        let span = |n: usize| tabs[..n].iter().map(|w| w + gap).sum::<f32>();
        let full = span(PAGES.len()) - gap;
        let roomy = full + extra + slot(true) <= budget;
        let titled = full + slot(true) <= budget;
        let budget = (budget - slot(titled)).max(0.);
        let visible = ui::fitting(&tabs, gap, m.h32, budget, None).len();
        let nav_width = if visible == PAGES.len() { full } else { span(visible) + m.h32 };
        let low = nav_width + 2. * margin;
        let opened = opening.height(slot(titled));
        let high = (width - right_width - opened - margin - if roomy { extra } else { 0. }).max(low);
        let size = m.search_max_width.min(high - low);
        let x = ((width - size) * 0.5).clamp(low, (high - size).max(low));
        let active = (visible..PAGES.len()).contains(&selected);
        let more = (visible < PAGES.len()).then(|| {
            let mut menu = ui::menu(
                choices
                    .drain(visible..)
                    .enumerate()
                    .map(|(i, c)| {
                        let core = core.clone();
                        let mut item = ui::MenuItem::choice(c.title, i + visible == selected, move |_, _| core.navigate(PAGES[i + visible].0));
                        item.shortcut = c.detail.map(|v| v.to_string());
                        item
                    })
                    .collect(),
            );
            if active {
                menu = menu.selected(selected - visible)
            }
            let trigger = ui::icon_button(t("ui-nav-more"), Glyph::DotsThree, ui::IconButtonSize::Toolbar)
                .id("nav-more")
                .look(ui::IconLook::Tool)
                .ink(TextSecondary)
                .selected(active)
                .trigger(theme)
                .when(active, |e| ui::raised(e, theme, false, true).debug_selector(|| "nav-more-selected".into()));
            menu.action(("nav-overflow", visible), trigger, theme)
        });
        let nav = ui::nav_tabs("nav", choices, selected, theme, move |i, _, _| core.navigate(PAGES[*i].0)).sliding(true);
        let nav = match more {
            Some(more) => nav.trailing(m.h32, PAGES.len() - visible, more),
            None => nav,
        };
        let left = div().flex().items_center().pl(px(margin)).child(nav).when(size > 0., |e| {
            e.child(TitleBar::drag(|d| d.flex_none().w(px(x - nav_width - margin)).h(px(m.h44))))
                .child(div().w(px(size)).flex_none().child(self.field.clone()))
        });
        let mut right = div().flex().items_center().gap(px(m.spacing[0])).pr(px(margin));
        if let Some(error) = error.cloned() {
            right = right.child(ui::tooltip(
                "layout-error",
                error,
                crate::icons::icon(Glyph::WarningFill, px(m.icon_small), theme.color(StatusAlert)),
                theme,
            ));
        }
        let icon = |id: &'static str, name: String, glyph: Glyph| {
            ui::icon_button(name, glyph, ui::IconButtonSize::Toolbar)
                .id(id)
                .look(ui::IconLook::Tool)
                .press()
        };
        if let Some(update) = self.update.clone() {
            let button = icon("update", update.label.clone(), Glyph::ArrowUp)
                .ink(StatusInfo)
                .busy(update.busy)
                .disabled(waiting)
                .when(titled, |b| b.caption(update.title))
                .help(update.help.clone())
                .on_click(cx.listener(|s, _, w, cx| s.settings.update(cx, |s, cx| s.advance_update(w, cx))))
                .build(theme)
                .bg(theme.color(Control))
                .when(update.help != update.label, |b| b.aria_description(update.help.clone()))
                .when(!update.value.is_empty(), |b| b.aria_value(update.value))
                .when(titled, |b| b.w(px(m.h32 + update_title)));
            let version = update.version;
            let hide = ui::icon_button(t("ui-update-hide"), Glyph::X, ui::IconButtonSize::Inline)
                .id("update-hide")
                .look(ui::IconLook::Bare)
                .ink(TextSecondary)
                .on_click(cx.listener(move |s, _, _, cx| s.hide(version.clone(), cx).detach()))
                .build(theme);
            let gap = m.spacing[0];
            right = right.child(
                div()
                    .flex()
                    .flex_none()
                    .w(px((opened - gap).max(0.)))
                    .mr(px((opened - gap).min(0.)))
                    .opacity(opening.progress)
                    .when(!opening.full_height(), |e| e.overflow_hidden())
                    .debug_selector(|| "update-slot".into())
                    .child(ui::corner_action(button, hide, update.help, theme)),
            );
        }
        right = right.child(
            icon("new-local", local.clone(), Glyph::TerminalWindow)
                .when(roomy, |b| b.caption(local))
                .help(t("ui-tip-local-terminal"))
                .on_click(|_, w, cx| w.dispatch_action(Box::new(shortcuts::NewLocalTerminal), cx))
                .build(theme)
                .bg(theme.color(Control))
                .when(roomy, |b| b.w(px(m.h32 + extra))),
        );
        let hint = |a: A| {
            let mut name = if a == A::Settings { t("ui-nav-settings") } else { t(&shortcut_label_id(a)) };
            if let Some(entry) = s.shortcuts().iter().find(|e| e.action == a && !e.key.is_empty()) {
                name.push(' ');
                name.push_str(&shortcuts::display(entry, std::env::consts::OS));
            }
            name
        };
        for (i, (edge, action)) in [
            (ui::PanelEdge::Left, A::ToggleSidebar),
            (ui::PanelEdge::Bottom, A::ToggleBottomPanel),
            (ui::PanelEdge::Right, A::ToggleRightPanel),
        ]
        .into_iter()
        .enumerate()
        {
            right = right.child(
                ui::panel_toggle(edge, open[i])
                    .help(hint(action))
                    .press()
                    .on_click(move |_, w, cx| w.dispatch_action(shortcuts::action(action), cx))
                    .build(theme),
            );
        }
        let unread = s.activity().unread_alerts;
        let bell = icon("notifications", t("ui-notifications"), Glyph::Bell)
            .animate_icon()
            .badge(unread > 0)
            .build(theme)
            .when(unread > 0, |b| b.aria_value(label_count("ui-notifications-unread".into(), unread)));
        let activity = self.activity.clone();
        let (aw, ah) = (m.sheet_width * 0.6, m.bottom_height * 1.5);
        let tip = hint(A::Settings);
        let gear = icon("nav-settings", t("ui-nav-settings"), Glyph::Gear)
            .animate_icon()
            .help(tip.clone())
            .selected(selected == PAGES.len())
            .on_click(|_, w, cx| w.dispatch_action(Box::new(shortcuts::Settings), cx))
            .build(theme);
        right = right
            .child(div().h(px(m.icon)).w(px(m.separator)).bg(theme.color(Separator)))
            .child(
                base::Popover::new("activity")
                    .trigger_with(move |open, _, _| bell.aria_expanded(open).into_any_element())
                    .content(move |_, _, _| div().w(px(aw)).h(px(ah)).child(activity)),
            )
            .child(div().relative().child(gear).when(tooltip, |e| e.child(ui::pinned(tip, theme))))
            .child(TitleBar::menu(theme, store.clone()));
        TitleBar::render(theme, cfg!(windows), w, left, right)
    }
}
