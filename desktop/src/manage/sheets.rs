//! Mirrors ManagePage.swift and SiteSheets.swift. Reconcile outside the shell
//! observer so the stack can update the shell, including during a hidden lock.
//! A key that leaves closes its sheet through sheet::close, which plays the exit, so a sheet that renders from data it holds
//! needs nothing of its own; one replaced in place by the next key goes at once. life is for a sheet that renders from
//! store data its answer clears: it keeps the answer until the exit ends and only then hands it to the model.
use super::*;
use gpui_kit::EntityId;
#[derive(Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub(super) enum SheetKey {
    Plugin(u64),
    PluginFiles(u64),
    Service(u64),
    CronEditor(u64),
    CronHistory(u64),
    CronConfirm,
    Package(u64),
    Rule,
    FirewallQuestion(u64),
    Security(SecuritySheet),
    Site(u64),
    Config(String),
    SitePrompt(String, site_sheets::Prompt),
    StatsSettings,
    Upload(u64),
    UploadConfirm(u64),
    DeleteCert(String),
    ForceRenewal(String),
    Order(u64),
    OrderConfirm(String, OrderKind),
}
#[derive(Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub(super) enum OrderKind {
    Renew,
    Replace,
}
pub(crate) fn observe(root: &Entity<Store>, w: &mut Window, cx: &mut Context<Shell>) {
    let stack = std::rc::Rc::new(std::cell::RefCell::new((Vec::new(), None)));
    cx.observe_in(&root.read(cx).features.manage.clone(), w, move |_, store, w, cx| {
        sites::sync_search(&store, w, cx);
        let stack = stack.clone();
        w.defer(cx, move |w, cx| {
            let (stack, draft) = &mut *stack.borrow_mut();
            if store.read(cx).sheets_hidden {
                stack.clear();
                return;
            }
            if !reconcile(stack, &store, w, cx) {
                return;
            }
            let s = store.read(cx);
            if s.section() == ManageSection::Sites {
                let next = s.packages.pane.draft_ticket;
                if next.is_some() && *draft != next {
                    site_form::open(&store, w, cx)
                }
                *draft = next;
            }
        })
    })
    .detach()
}
fn wanted(s: &ManageStore) -> Vec<SheetKey> {
    let mut keys = Vec::new();

    for wanted in [
        plugin_sheets::wanted,
        services::wanted,
        cron::wanted,
        logs::wanted,
        install::wanted,
        firewall::wanted,
        security::wanted,
        sites::wanted,
        site_form::wanted,
        stats::wanted,
        upload::wanted,
        certs::wanted,
        issue::wanted,
    ] {
        wanted(s, &mut keys)
    }
    keys
}
pub(crate) fn hide(store: Entity<ManageStore>, cx: &mut App) {
    store.update(cx, |m, cx| {
        use SheetKey::*;
        m.sheets_hidden = true;
        for key in wanted(m).into_iter().rev() {
            match key {
                PluginFiles(_) if m.plugins.reading.take().is_some() => {}
                Plugin(id) | PluginFiles(id) => m.model.close_plugin_dialog(id),
                Service(id) => {
                    m.model.answer_service(id, false);
                }
                CronEditor(_) | Site(_) | Config(_) => {}
                CronHistory(id) => m.model.close_history(id),
                CronConfirm => m.cron.question = None,
                Package(id) => {
                    m.model.answer_package(id, false);
                }
                Rule => m.firewall.editor = None,
                FirewallQuestion(id) => {
                    m.model.answer_firewall(id, false, false);
                }
                Security(_) => m.model.set_security_sheet(None),
                SitePrompt(..) => m.sites.prompt = None,
                StatsSettings => m.stats.editing = false,
                Upload(id) => upload::close(m, id, cx),
                UploadConfirm(_) => {}
                DeleteCert(_) | ForceRenewal(_) | OrderConfirm(..) => m.certs.question = None,
                Order(id) => m.model.show_order(id, false),
            }
        }
        m.update(cx);
        cx.notify()
    })
}
#[allow(clippy::disallowed_methods)]
fn reconcile(stack: &mut Vec<(SheetKey, EntityId)>, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> bool {
    let keys = wanted(store.read(cx));
    let kept = stack
        .iter()
        .zip(&keys)
        .take_while(|((key, id), other)| key == *other && sheet::presented(*id, w, cx))
        .count();
    if let Some((_, id)) = stack.get(kept) {
        if keys.len() > kept {
            sheet::close_now(*id, w, cx)
        } else {
            sheet::close(*id, w, cx)
        }
        stack.truncate(kept)
    }
    if !sheet::root(w, cx).is_some_and(|root| sheet::can_push(root.read(cx), cx)) {
        return false;
    }
    for key in keys.into_iter().skip(kept) {
        let view = [
            plugin_sheets::build,
            services::build,
            cron::build,
            logs::build,
            install::build,
            firewall::build,
            security::build,
            sites::build,
            site_form::build,
            stats::build,
            upload::build,
            certs::build,
            issue::build,
        ]
        .into_iter()
        .find_map(|build| build(&key, store, w, cx));
        if let Some(view) = view {
            let id = view.entity_id();
            if sheet::push(view, w, cx) {
                stack.push((key, id))
            }
        }
    }
    true
}

#[allow(clippy::type_complexity)]
pub(super) fn life<F: Fn(bool, &mut Window, &mut App) + 'static>(
    w: &mut Window,
    cx: &mut App,
    finish: F,
) -> (
    ui::SheetLife,
    impl Fn(&(), &mut Window, &mut App) + use<F>,
    impl Fn(bool, &mut App) + Clone + use<F>,
) {
    let answer = w.use_keyed_state("manage-answer", cx, |_, _| None);
    let exit = answer.clone();
    let life = ui::SheetLife::exiting(answer.read(cx).is_some());
    (
        life,
        move |_: &(), w: &mut Window, cx: &mut App| {
            if let Some(yes) = *exit.read(cx) {
                finish(yes, w, cx)
            }
        },
        move |yes, cx: &mut App| {
            answer.update(cx, |value, cx| {
                if value.is_none() {
                    *value = Some(yes);
                    cx.notify()
                }
            })
        },
    )
}
