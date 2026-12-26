//! Mirrors ForwardActions in RokanViews/Forwards/ForwardsPage.swift.
//! Capture the ID and intent together. Recheck the originating listing after every async hop, except after a confirmed
//! deletion: the forward it names may have left the filtered list meanwhile.
use super::*;

pub(super) fn label(action: Action) -> (&'static str, &'static str) {
    match action {
        Action::Start => ("ui-forward-action-start", "forward-action-start"),
        Action::Stop => ("ui-forward-action-stop", "forward-action-stop"),
        Action::Edit => ("ui-host-action-edit", "forward-action-edit"),
        Action::RouteTest => ("ui-route-open", "forward-action-route"),
        Action::CopyAddress => ("ui-host-action-copy-address", "forward-action-copy-address"),
        Action::OpenInBrowser => ("ui-forward-action-open", "forward-action-open"),
        Action::Delete => ("ui-delete", "forward-action-delete"),
    }
}
pub(super) fn menu(store: &Entity<Store>, list: Listing, id: &str, items: &[ForwardMenuItem]) -> ui::Menu {
    ui::menu(
        items
            .iter()
            .map(|item| {
                let action = item.action;
                let (key, name) = label(action);
                let (store, id) = (store.clone(), id.to_owned());
                let mut entry = ui::MenuItem::new(t(key), rokan_app::forwards::forward_action_icon(action), move |w, cx| {
                    perform(&store, list, &id, action, w, cx)
                })
                .disabled(!item.enabled);
                entry.id = Some(name.into());
                entry.destructive = rokan_app::forwards::forward_action_destructive(action);
                entry
            })
            .collect(),
    )
}

fn enabled(model: &Forwards, list: Listing, id: &str, action: Action) -> bool {
    model.action_enabled(list, id.into(), action)
}

pub(super) fn perform(store: &Entity<Store>, list: Listing, id: &str, action: Action, w: &mut Window, cx: &mut App) {
    let feature = store.read(cx).features.forwards.clone();
    let model = feature.read(cx).model.clone();
    if !enabled(&model, list, id, action) {
        return;
    }
    let id = id.to_owned();
    match action {
        Action::Start | Action::Stop => {
            let on = action == Action::Start;
            let token = model.begin_switch(id.clone(), on);
            ForwardsStore::run(&feature, cx, async move {
                let result = if on {
                    model.start_listed(list, id.clone()).await
                } else {
                    if enabled(&model, list, &id, action) {
                        model.stop(id.clone()).await;
                    }
                    Ok(())
                };
                model.finish_switch(id, token);
                result
            })
        }
        Action::CopyAddress => copy(&feature, id.clone(), model.address(id), cx),
        Action::OpenInBrowser => {
            if let Some(url) = model.url(id) {
                cx.open_url(&url)
            } else {
                feature.update(cx, |s, cx| {
                    s.error.show(t("ui-forward-open-failed"));
                    cx.notify()
                })
            }
        }
        Action::Edit => {
            model.begin_edit(id, ForwardOrigin::Page);
            sheet::present(store.clone(), w, cx)
        }
        Action::RouteTest => {
            let entry = rokan_app::route::RouteEntry::Forward { id };
            w.dispatch_action(Box::new(crate::shortcuts::OpenRoute { entry }), cx)
        }
        Action::Delete => confirm(store, Some((list, id)), w, cx),
    }
}

pub(super) fn copy(feature: &Entity<ForwardsStore>, id: String, text: String, cx: &mut App) {
    if text.is_empty()
        || !feature
            .read(cx)
            .model
            .menu(id.clone())
            .iter()
            .any(|i| i.action == Action::CopyAddress && i.enabled)
    {
        return;
    }
    ui::clipboard::copy(text, cx)
}

pub(super) fn confirm(store: &Entity<Store>, target: Option<(Listing, String)>, w: &mut Window, cx: &mut App) {
    let feature = store.read(cx).features.forwards.clone();
    let snapshot = &feature.read(cx).snapshot;
    let (title, message, action) = if let Some((list, id)) = &target {
        let Some(row) = store::listing(snapshot, *list).0.iter().find(|r| &r.id == id) else {
            return;
        };
        ("ui-forward-delete-confirm", row.title.clone(), "ui-delete")
    } else {
        ("ui-forwards-stop-all-confirm", snapshot.stop_all_note.clone(), "ui-forwards-stop-all")
    };
    crate::sheet::ask(
        move |_| ui::confirm_dialog(t(title), message.clone(), t(action), true),
        |_| true,
        move |yes, _, cx| {
            if !yes {
                return;
            }
            let model = feature.read(cx).model.clone();
            ForwardsStore::run(&feature, cx, async move {
                if let Some((_, id)) = target {
                    return model.delete(id).await;
                }
                model.stop_all().await;
                Ok(())
            })
        },
        w,
        cx,
    )
}
