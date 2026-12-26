//! Mirrors SyncInputSheet and SyncBanner. A selection authorizes one connection epoch.
use super::{banners::Sheet, page::*};
use rokan_app::sessions::SyncChoice;
use std::collections::HashMap;
type Targets = HashMap<String, SyncTarget>;
fn target(s: &SessionView) -> SyncTarget {
    SyncTarget {
        generation: s.generation,
        epoch: s.epoch,
    }
}
fn initial(state: &SessionsSnapshot) -> Targets {
    let chosen = state.sync_choices.iter().filter(|c| c.chosen);
    chosen.map(|c| (c.session.clone(), c.target.clone())).collect()
}
pub(super) fn receiving(snapshot: &SessionsSnapshot) -> u32 {
    snapshot.sessions.iter().filter(|v| v.receiving).count() as u32
}
pub(super) struct Selection {
    targets: Targets,
    stale: bool,
}
impl Selection {
    pub(super) fn refresh(&mut self, state: &SessionsSnapshot) {
        self.targets
            .retain(|id, key| state.sync_choices.iter().any(|c| &c.session == id && &c.target == key))
    }
    pub(super) fn save(&mut self, sessions: &Sessions) -> bool {
        if self.targets.is_empty() {
            return false;
        }
        self.stale = !sessions.set_sync_targets(self.targets.clone());
        !self.stale
    }
}
impl TerminalPage {
    pub(super) fn sync_input(&mut self, edit: bool, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        if !edit && store.sessions().sync_input {
            store.core().sessions().set_sync_targets(HashMap::new());
            return;
        }
        self.sheet = Some(Sheet::Sync(Selection {
            targets: initial(store.sessions()),
            stale: false,
        }));
        self.life = Default::default();
        cx.notify()
    }
    pub(super) fn sync_sheet(&self, selection: &Selection, cx: &Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let state = store.sessions();
        let theme = store.theme();
        let m = &theme.metrics;
        let mut list = div().flex().flex_col().max_h(px(m.h36 * 9.));
        let checkbox = |text: String, group: &[&SyncChoice]| {
            let count = group.iter().filter(|c| selection.targets.get(&c.session) == Some(&c.target)).count();
            let on = count == group.len();
            let mixed = count != 0 && !on;
            let keys: Targets = group.iter().map(|c| (c.session.clone(), c.target.clone())).collect();
            let page = cx.weak_entity();
            ui::labeled_checkbox(text, on, mixed, ui::ButtonState::Normal, theme).on_change(move |_, _, _, cx| {
                let _ = page.update(cx, |p, cx| {
                    if let Some(Sheet::Sync(sel)) = &mut p.sheet {
                        if on {
                            sel.targets.retain(|k, _| !keys.contains_key(k))
                        } else {
                            sel.targets.extend(keys.clone())
                        }
                        sel.stale = false;
                        cx.notify()
                    }
                });
            })
        };
        for (local, key) in [(false, "ui-sync-remote"), (true, "ui-sync-local")] {
            let group: Vec<_> = state.sync_choices.iter().filter(|c| c.local == local).collect();
            if group.is_empty() {
                continue;
            }
            list = list.child(div().min_h(px(m.h32)).child(checkbox(format!("{}  {}", t(key), group.len()), &group)));
            for choice in group {
                list = list.child(
                    div()
                        .flex()
                        .min_h(px(m.h36))
                        .items_center()
                        .pl(px(m.spacing[3]))
                        .gap(px(m.spacing[1]))
                        .child(checkbox(choice.name.clone(), &[choice]))
                        .child(super::pane_header::dot(choice.dot, theme))
                        .child(div().truncate().text_color(theme.color(TextTertiary)).child(choice.detail.clone())),
                )
            }
        }
        let fields = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[1]))
            .child(t("ui-sync-input-help"))
            .child(ui::scroll("sync-sessions", list, ui::ScrollAxis::Vertical))
            .when(selection.stale, |e| e.child(ui::error_text("sync-stale", t("ui-sync-stale"), theme)));
        let actions = div().flex().gap(px(m.spacing[2])).child(self.dismiss("ui-cancel", cx)).child(
            ui::button(
                t(if state.sync_input { "ui-save" } else { "ui-sync-start" }),
                ui::ButtonKind::Primary,
                ui::ControlSize::Regular,
            )
            .disabled(selection.targets.is_empty() || self.life.closing())
            .on_click(cx.listener(|p, _, w, cx| p.reply(true, w, cx)))
            .build(theme),
        );
        ui::form_dialog(
            label_count("ui-sync-title".into(), selection.targets.len() as u32),
            None,
            fields,
            actions,
            theme,
            cx.listener(|p, _, w, cx| p.reply(false, w, cx)),
        )
        .dimmed()
        .life(self.life)
        .on_exit(Self::sheet_exit(cx))
        .into_any_element()
    }
    pub(super) fn sync_banner(&self, s: &SessionView, cx: &Context<Self>) -> Option<Div> {
        let store = self.store.read(cx);
        let state = store.sessions();
        if !state.sync_input || s.status != SessionStatus::Connected {
            return None;
        }
        let theme = store.theme();
        let m = &theme.metrics;
        let (msg, key) = if s.receiving {
            (label_count("ui-sync-receiving".into(), receiving(state) - 1), "ui-sync-exclude")
        } else {
            (t("ui-sync-not-receiving"), "ui-sync-include")
        };
        let sessions = store.core().sessions();
        let id = s.id.clone();
        let stamp = target(s);
        let on = !s.receiving;
        Some(
            div()
                .flex()
                .items_center()
                .flex_none()
                .h(px(m.h32))
                .px(px(m.spacing[2]))
                .bg(theme.color(Toolbar))
                .text_color(theme.color(if on { TextSecondary } else { StatusWarn }))
                .child(div().flex_1().truncate().child(msg))
                .child(
                    ui::button(t(key), ui::ButtonKind::Text, ui::ControlSize::Compact)
                        .on_click(move |_, _, _| sessions.set_receiving(id.clone(), stamp.clone(), on))
                        .build(theme),
                ),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bridge::wait_until, shell::tests::shutdown, terminal::page::tests::fixture};
    use rokan_app::backend::mock::SHOWCASE_HOSTS;
    #[gpui_kit::test]
    fn sync_sheet_selects_and_saves(cx: &mut gpui_kit::TestAppContext) {
        let (store, _, core, cx) = fixture(cx);
        let s = core.sessions();
        let a = s.open_local();
        let b = s.connect(SHOWCASE_HOSTS[8].to_string());
        wait_until(cx, |_| s.state().sessions.iter().any(|v| v.id == b && v.status == SessionStatus::Connected));
        let targets = initial(&s.state());
        assert!(targets.contains_key(&b) && !targets.contains_key(&a));
        assert!(s.set_sync_targets(targets.clone()));
        assert_eq!(initial(&s.state()), targets);
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn minimising_keeps_the_terminal_sheets_and_leaving_closes_them(cx: &mut gpui_kit::TestAppContext) {
        use crate::{bridge::draw, terminal::page::tests::ready};
        use gpui_kit::WindowVisibility::{Hidden, Visible};
        use rokan_app::backend::mock::MockKeeping;
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let host = SHOWCASE_HOSTS[8].to_string();
        assert!(core.mock_keep(host.clone(), true));
        assert!(core.mock_keeping(host.clone(), MockKeeping::On));
        let a = s.open_local();
        let b = s.connect(host);
        ready(&page, &b, cx);
        wait_until(cx, |_| {
            s.state().sessions.iter().all(|v| v.status == SessionStatus::Connected) && s.state().sessions.iter().any(|v| v.keeping)
        });
        let minimise = |cx: &mut gpui_kit::VisualTestContext| {
            for visibility in [Hidden, Visible] {
                cx.simulate_visibility_change(visibility);
                draw(cx);
            }
        };
        page.update(cx, |p, cx| p.sync_input(true, cx));
        let edited = page.update(cx, |p, _| {
            let Some(Sheet::Sync(sel)) = &mut p.sheet else { panic!("no sync sheet") };
            sel.targets
                .insert(a.clone(), target(&s.state().sessions.iter().find(|v| v.id == a).unwrap().clone()));
            sel.targets.clone()
        });
        minimise(cx);
        page.read_with(cx, |p, _| assert!(matches!(&p.sheet, Some(Sheet::Sync(sel)) if sel.targets == edited)));
        core.navigate(rokan_app::app::AppPage::Overview);
        wait_until(cx, |cx| page.read_with(cx, |p, _| p.sheet.is_none()));
        core.navigate(rokan_app::app::AppPage::Terminal);
        ready(&page, &b, cx);
        page.update_in(cx, |p, w, cx| p.end(b.clone(), w, cx));
        let asking = |cx: &mut gpui_kit::VisualTestContext| cx.update(|w, _| gpui_kit::test::TestWindowExt::try_find(w, "dialog-confirm").is_some());
        minimise(cx);
        assert!(asking(cx));
        assert_eq!(s.state().ending.as_ref(), Some(&b));
        cx.update(crate::shell::hide);
        draw(cx);
        assert!(!asking(cx));
        wait_until(cx, |_| s.state().ending.is_none());
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn sync_banner_toggles_receiving(cx: &mut gpui_kit::TestAppContext) {
        let (store, _, core, cx) = fixture(cx);
        let s = core.sessions();
        let a = s.open_local();
        let b = s.open_local();
        wait_until(cx, |_| s.state().sessions.iter().all(|v| v.status == SessionStatus::Connected));
        let targets: HashMap<_, _> = s.state().sessions.iter().map(|v| (v.id.clone(), target(v))).collect();
        assert!(s.set_sync_targets(targets.clone()));
        let check = |count| {
            assert_eq!(
                super::super::commands::destination(&s.state()),
                (label_count("ui-sync-active".into(), count), count == 0)
            )
        };
        check(2);
        s.set_receiving(a.clone(), targets[&a].clone(), false);
        assert!(!initial(&s.state()).contains_key(&a));
        assert!(initial(&s.state()).contains_key(&b));
        check(1);
        s.set_receiving(b.clone(), targets[&b].clone(), false);
        check(0);
        shutdown(&store, cx);
    }
}
