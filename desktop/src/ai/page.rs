//! Mirrors RokanViews/Ai/AiPage.swift. Only the active page triggers a reload.
use super::*;
use rokan_app::app::BootScreen;
pub(super) struct Page {
    pub store: Entity<Store>,
    pub filter: usize,
    pub list: ui::list_nav::ListFocus,
    pub rows: gpui_kit::ScrollHandle,
    calls: AnyView,
}
pub fn page(store: Entity<Store>, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        cx.observe(&store.read(cx).features.ai.clone(), |p: &mut Page, feature, cx| {
            p.reconcile(feature.read(cx));
            cx.notify()
        })
        .detach();
        cx.subscribe(&store, |_: &mut Page, _, _: &crate::bridge::SettingsChanged, cx| cx.notify())
            .detach();
        let mut active = false;
        cx.observe(&store, move |_: &mut Page, store, cx| {
            let s = store.read(cx);
            let next = s.boot().screen == BootScreen::Shell && s.boot().page == AppPage::Ai;
            let model = s.core().ai();
            if active != next {
                active = next;
                model.set_visible(next && s.visible);
                if next { run(Some(model.reload(false)), cx) } else { model.dismiss() }
            }
            if active {
                cx.notify()
            }
        })
        .detach();
        Page {
            calls: calls::view(store.clone(), false, cx),
            store,
            filter: 0,
            list: ui::list_nav::ListFocus::new(cx),
            rows: gpui_kit::ScrollHandle::new(),
        }
    })
    .into()
}
impl Render for Page {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let theme = s.theme();
        let ai = s.features.ai.read(cx);
        let state = &ai.state;
        let model = ai.model.clone();
        let mut root = column(theme);
        if state.paused_key_count > 0 {
            root = root.child(paused(ai, theme));
        }
        if let Some(error) = state.error.clone().or_else(|| ai.servers.last_error.clone()) {
            root = root.child(
                line(theme)
                    .child(ui::error_text("ai-error", error, theme).flex_1().min_w_0().truncate())
                    .when(state.error.is_some(), |e| {
                        e.child(
                            button("ai-dismiss-error", "ui-close")
                                .on_click(move |_, _, _| model.set_error(None))
                                .build(theme),
                        )
                    }),
            )
        }
        match state.section {
            AiSection::Keys => root.child(self.keys(cx)),
            AiSection::Calls => root.child(self.calls.clone()),
            AiSection::Secrets => root.child(secrets::page(&self.store, &self.list, &self.rows, cx)),
            AiSection::Clients => root.child(clients::page(&self.store, w, cx)),
        }
    }
}

pub fn paused(ai: &AiStore, theme: &Theme) -> Div {
    let model = ai.model.clone();
    let state = &ai.state;
    let banner = line(theme)
        .h(px(theme.metrics.h44))
        .text_color(theme.color(TextAlert))
        .child(arg("ui-cloud-keys-paused", "n", state.paused_key_count.to_string()))
        .child(cell(t("ui-cloud-keys-check")))
        .child(
            button("ai-enable-all", "ui-cloud-keys-enable")
                .disabled(state.saving)
                .on_click(move |_, _, cx| run(model.enable_key(None), cx))
                .build(theme),
        );
    div().flex_none().child(ui::tooltip("ai-paused-tip", t("ui-tip-key-paused"), banner, theme))
}

impl Page {
    pub fn copy(&mut self, _: &gpui_kit::base::input::Copy, w: &mut Window, cx: &mut Context<Self>) {
        if !self.list.owns(w) {
            return cx.propagate();
        }
        let ai = self.store.read(cx).features.ai.read(cx);
        let text = if ai.state.section == AiSection::Secrets {
            ai.state.selected_secret.as_ref().map(|r| r.name.clone())
        } else {
            ai.state.selected.as_ref().map(|r| r.prefix.clone())
        };
        match text {
            Some(text) => copy(text, cx),
            None => cx.propagate(),
        }
    }
    pub fn key(&mut self, event: &gpui_kit::KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let ai = self.store.read(cx).features.ai.read(cx);
        let secret = ai.state.section == AiSection::Secrets;
        let (model, ids, current) = if secret {
            (
                ai.model.clone(),
                ai.catalog.secrets.iter().enumerate().map(|(i, r)| (r.id.clone(), i)).collect::<Vec<_>>(),
                ai.state.secret_selection.as_ref(),
            )
        } else {
            let mut child = 0;
            let ids = (ai.catalog.keys.iter().filter(|r| self.includes(r)))
                .map(|r| {
                    let at = child;
                    child += 1 + ai.catalog.pauses.iter().filter(|p| p.key_id == r.id && r.revoked_at.is_none()).count();
                    (r.id.clone(), at)
                })
                .collect();
            (ai.model.clone(), ids, ai.state.selection.as_ref())
        };
        let current = ids.iter().position(|(id, _)| Some(id) == current);
        let rows = &self.rows;
        let reveal = |p: usize| rows.scroll_to_item(ids[p].1);
        if let Some(p) = ui::arrows(current, ids.len()).reveal(&reveal).focus(self.list.row()).key(event, w, cx) {
            let id = Some(ids[p].0.clone());
            return if secret { model.select_secret(id) } else { model.select_key(id) };
        }
        if !self.list.owns(w) {
            return;
        }
        let ai = self.store.read(cx).features.ai.read(cx);
        let key = event.keystroke.key.as_str();
        if secret {
            let Some(r) = ai.state.selected_secret.clone() else { return };
            match key {
                "enter" | "f2" => secrets::edit(self.store.clone(), Some(r), w, cx),
                "delete" => prompt::ask(AiQuestion::DeleteSecret { id: r.id }, w, cx).detach(),
                _ => return,
            }
        } else {
            let Some(r) = ai.state.selected.clone() else { return };
            match key {
                "enter" | "f2" if r.revoked_at.is_none() => sheets::edit(self.store.clone(), Some(r), w, cx),
                "delete" if r.revoked_at.is_none() => prompt::ask(AiQuestion::Revoke { id: r.id }, w, cx).detach(),
                _ => return,
            }
        }
        cx.stop_propagation()
    }
}
