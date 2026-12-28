//! Mirrors RokanViews/Overview/OverviewPage.swift HostActions and RevokeFlow.
//! Confirm the captured IDs, then let the core own deployment checks and one-use tickets.
//! Ask stands beside sheet::ask because a deployment's question can have a third answer. One that the stack refuses is
//! cancelled, so the core drops its ticket and says what was done before it.
//! A login that was refused would be refused again, so `terminal` opens the editor for it.
use super::*;
use gpui_kit::{Pixels, Point, WeakEntity, anchored};
use rokan_app::{
    app::{App as Core, AppError, HostOpen},
    deployments::{ActionPrompt, DeleteTarget, PromptAnswer, RevokeStep},
    hosts::{GroupNode, HostAction, HostRow, HostStatus, MenuItem, host_action_destructive, host_action_icon},
    i18n::label_count,
    route::RouteEntry,
};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) enum Question {
    Hosts(Vec<String>, String),
    Group(GroupNode),
    Revoke(std::rc::Rc<ActionPrompt>),
    Batch(rokan_app::batch::BatchRequest),
}

struct Menu {
    at: Point<Pixels>,
    ids: Vec<String>,
    card: bool,
    open: Entity<bool>,
}
impl Menu {
    fn groups(&self, s: &Store) -> Vec<Vec<MenuItem>> {
        if self.card {
            return s.core().desktops().menu(self.ids[0].clone());
        }
        let mut items = available(s, &self.ids);
        let last = items.iter().position(|item| item.action == HostAction::Delete).unwrap_or(items.len());
        let last = items.split_off(last);
        [items, last].into_iter().filter(|group| !group.is_empty()).collect()
    }
}

pub(crate) struct Actions {
    pub(super) store: WeakEntity<Store>,
    pub core: Arc<Core>,
    pub filter: Option<Entity<base::input::InputState>>,
    menu: Option<Menu>,
    request_id: u64,
    resets: u64,
    pub batch: batch::State,
    pub error: crate::lock::Failure,
}
impl Actions {
    pub fn new(store: WeakEntity<Store>, core: Arc<Core>) -> Self {
        Self {
            store,
            core,
            filter: None,
            batch: Default::default(),
            menu: None,
            request_id: 0,
            resets: 0,
            error: Default::default(),
        }
    }
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.request_id += 1;
        self.error.clear();
        self.batch = Default::default();
        self.resets += 1;
        cx.notify();
    }
    fn guard(&self, cx: &App) -> Option<crate::lock::Guard> {
        Some(crate::lock::Guard::new(self.store.upgrade()?.read(cx)))
    }
    pub fn run(&mut self, work: impl Future<Output = Result<(), AppError>> + 'static, cx: &mut Context<Self>) {
        let resets = self.resets;
        crate::lock::report(self, |s| &mut s.error, move |s| s.resets == resets, work, cx)
    }
    fn edit(id: String, w: &mut Window, cx: &mut App) {
        let editor = crate::shortcuts::OpenEditor {
            id: Some(id),
            ..Default::default()
        };
        w.dispatch_action(Box::new(editor), cx)
    }
    pub fn open(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        let core = self.core.clone();
        if core.hosts().requires_edit(id.clone()) {
            return Self::edit(id, w, cx);
        }
        let Some(guard) = self.guard(cx) else { return };
        self.run(
            async move {
                if guard.valid() && !core.state().lock.locked {
                    match core.open_host(id).await? {
                        HostOpen::Connected { .. } | HostOpen::Editing => {}
                    }
                }
                Ok(())
            },
            cx,
        )
    }
    pub(super) fn terminal(&mut self, row: HostRow, w: &mut Window, cx: &mut Context<Self>) {
        match row.status {
            HostStatus::LoginFailed { .. } => Self::edit(row.id, w, cx),
            _ if self.core.show_terminal(row.id.clone()) => {}
            _ => self.open(row.id, w, cx),
        }
    }
    pub fn connection(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.core.hosts().row(id.clone()) else { return };
        let sessions = self.core.sessions();
        match row.status {
            HostStatus::Idle | HostStatus::Connected { .. } | HostStatus::LoginFailed { .. } => self.terminal(row, w, cx),
            HostStatus::Connecting { session } => sessions.cancel_connection(session),
            HostStatus::Reconnecting { session, .. } => sessions.stop_reconnecting(session),
            HostStatus::Failed { session } => {
                self.error.set(sessions.reconnect(session));
                cx.notify()
            }
            HostStatus::HostKey { session, .. } => self.core.review_host_key(session),
            HostStatus::Background { terminal: true, .. } => self.terminal(row, w, cx),
            HostStatus::Background { reason: None, .. } => self.core.disconnect_host(id),
            HostStatus::Background { .. } => self.core.background().retry(id),
        }
    }
    pub(super) fn connect_desktop(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.core.hosts().requires_edit(id.clone()) {
            return Self::edit(id, w, cx);
        }
        let background = self.core.background();
        self.run(async move { background.ask(id).await }, cx)
    }
    pub fn copy(&self, id: String, cx: &mut App) {
        let address = self.core.hosts().address(id);
        if !address.is_empty() {
            ui::clipboard::copy(address, cx)
        }
    }
    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = &self.menu {
            menu.open.update(cx, |open, cx| {
                *open = false;
                cx.notify()
            });
            cx.notify()
        }
    }
    pub fn menu(&mut self, ids: Vec<String>, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.show_menu(ids, false, at, cx)
    }
    pub fn card_menu(&mut self, id: String, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.show_menu(vec![id], true, at, cx)
    }
    fn show_menu(&mut self, ids: Vec<String>, card: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        let open = cx.new(|_| true);
        self.menu = Some(Menu { at, ids, card, open });
        cx.notify()
    }
    pub fn perform(&mut self, action: HostAction, ids: Vec<String>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = ids.first() else { return };
        let hosts = self.core.hosts();
        match action {
            HostAction::Connect => self.open(first.clone(), w, cx),
            HostAction::Edit | HostAction::DuplicateConnection => w.dispatch_action(
                Box::new(crate::shortcuts::OpenEditor {
                    id: Some(first.clone()),
                    duplicate: action == HostAction::DuplicateConnection,
                    ..Default::default()
                }),
                cx,
            ),
            HostAction::RouteTest => {
                let entry = RouteEntry::Host { connection: first.clone() };
                w.dispatch_action(Box::new(crate::shortcuts::OpenRoute { entry }), cx)
            }
            HostAction::ForwardToHost => {
                if let Some(store) = self.store.upgrade() {
                    crate::tunnels::open_between(&store, first.clone(), None, w, cx)
                }
            }
            HostAction::MonitorLatency => {
                if let Some(store) = self.store.upgrade() {
                    crate::latency::mutual::open(store, ids, w, cx)
                }
            }
            HostAction::CopyAddress if ids.len() == 1 => self.copy(first.clone(), cx),
            HostAction::Favorite | HostAction::Unfavorite => self.run(async move { hosts.set_favorite(ids, action == HostAction::Favorite).await }, cx),
            HostAction::PinToMenuBar | HostAction::UnpinFromMenuBar => {
                let id = first.clone();
                let pins = self.core.pins();
                self.run(
                    async move {
                        if action == HostAction::PinToMenuBar {
                            pins.pin(id).await
                        } else {
                            pins.unpin(id).await
                        }
                    },
                    cx,
                )
            }
            HostAction::Delete => {
                let name = if ids.len() == 1 {
                    let Some(row) = hosts.row(first.clone()) else { return };
                    row.name
                } else {
                    label_count("hosts-count".into(), ids.len() as u32)
                };
                self.ask(Question::Hosts(ids, name), w, cx);
            }
            HostAction::OpenTerminal => {
                if let Some(row) = hosts.row(first.clone()) {
                    self.terminal(row, w, cx)
                }
            }
            HostAction::OpenFiles => w.dispatch_action(Box::new(crate::shortcuts::ShowFiles { connection: first.clone() }), cx),
            HostAction::OpenPreview | HostAction::ClosePreview => self.core.desktops().allow_preview(first.clone(), action == HostAction::OpenPreview),
            HostAction::Disconnect => self.core.disconnect_host(first.clone()),
            HostAction::CopyAddress | HostAction::MoveToGroup => {}
        }
    }
    pub fn ask(&mut self, question: Question, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(store), Some(guard)) = (self.store.upgrade(), self.guard(cx)) else {
            return;
        };
        self.request_id += 1;
        let asked = Asked {
            question,
            guard,
            request: self.request_id,
        };
        let actions = cx.entity();
        let view = cx.new(|_| Ask {
            store,
            actions,
            asked: asked.clone(),
            life: Default::default(),
        });
        if !crate::sheet::push(view.into(), w, cx) {
            self.answer(asked, PromptAnswer::Cancel, w, cx)
        }
    }
    fn answer(&mut self, asked: Asked, answer: PromptAnswer, w: &mut Window, cx: &mut Context<Self>) {
        let Asked { question, guard, request } = asked;
        let core = self.core.clone();
        if !guard.valid() || core.state().lock.locked {
            return;
        }
        let yes = answer == PromptAnswer::Action;
        if let Question::Batch(request) = question {
            if yes {
                self.execute(request, cx)
            }
            return;
        }
        let since = self.error.since();
        cx.spawn_in(w, async move |weak, cx| {
            let step = match question {
                Question::Revoke(p) => core.answer_revoke(p.ticket, answer).await,
                Question::Hosts(ids, _) if yes => core.begin_delete(DeleteTarget::Hosts { ids }).await,
                Question::Group(g) if yes => match core.hosts().delete_group(g.id).await {
                    Ok(()) => RevokeStep::Done,
                    Err(e) => RevokeStep::Failed { message: e.to_string() },
                },
                _ => return,
            };
            guard.apply_in(&weak, cx, |s, w, cx| {
                if s.request_id != request {
                    return;
                }
                match step {
                    RevokeStep::Ask { prompt } => s.ask(Question::Revoke(prompt.into()), w, cx),
                    RevokeStep::Done => s.error.settle(since, Ok::<_, String>(())),
                    RevokeStep::Cancelled => return,
                    RevokeStep::Failed { message } => s.error.show(message),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
#[derive(Clone)]
struct Asked {
    question: Question,
    guard: crate::lock::Guard,
    request: u64,
}
struct Ask {
    store: Entity<Store>,
    actions: Entity<Actions>,
    asked: Asked,
    life: ui::SheetLife,
}
impl Ask {
    fn answer(&mut self, answer: PromptAnswer, w: &mut Window, cx: &mut Context<Self>) {
        if self.life.close(cx) {
            crate::sheet::close(cx.entity_id(), w, cx);
            self.actions.update(cx, |s, cx| s.answer(self.asked.clone(), answer, w, cx))
        }
    }
}
impl Render for Ask {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.store.read(cx).theme();
        let mut other = None;
        let mut detail = div();
        let (title, message, action) = match &self.asked.question {
            Question::Hosts(_, name) => (arg("ui-host-delete-confirm", "name", name.clone()), t("ui-host-delete-note"), t("ui-delete")),
            Question::Group(g) => (t("ui-group-delete-confirm"), g.name.clone(), t("ui-delete")),
            Question::Batch(request) => {
                detail = detail.child(batch::detail(request, theme));
                (
                    arg("ui-batch-confirm", "count", request.targets.len().to_string()),
                    t("ui-batch-note"),
                    t("ui-batch-execute"),
                )
            }
            Question::Revoke(p) => {
                other = p.other.clone();
                (
                    p.title.clone(),
                    [Some(p.message.clone()), p.warning.clone()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join("\n"),
                    p.action.clone(),
                )
            }
        };
        let detail = detail.children(other.map(|text| {
            ui::button(text, ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                .disabled(self.life.closing())
                .on_click(cx.listener(|s, _, w, cx| s.answer(PromptAnswer::Other, w, cx)))
                .no_return()
                .build(theme)
        }));
        ui::confirm_dialog(title, message, action, true).detail(detail).life(self.life).build(
            theme,
            cx.listener(|s, yes: &bool, w, cx| s.answer(if *yes { PromptAnswer::Action } else { PromptAnswer::Cancel }, w, cx)),
        )
    }
}

pub(crate) fn available(s: &Store, ids: &[String]) -> Vec<MenuItem> {
    let hosts = s.core().hosts();
    hosts
        .menu(ids.to_vec())
        .into_iter()
        .filter(|i| match i.action {
            HostAction::Connect => ids.len() == 1,
            _ => true,
        })
        .collect()
}
fn label(action: HostAction) -> &'static str {
    match action {
        HostAction::Connect => "ui-host-action-connect",
        HostAction::Edit => "ui-host-action-edit",
        HostAction::RouteTest => "ui-route-open",
        HostAction::ForwardToHost => "ui-host-action-forward-to",
        HostAction::MonitorLatency => "ui-host-action-monitor-latency",
        HostAction::DuplicateConnection => "ui-host-action-duplicate",
        HostAction::Favorite => "ui-host-action-favorite",
        HostAction::Unfavorite => "ui-host-action-unfavorite",
        HostAction::CopyAddress => "ui-host-action-copy-address",
        HostAction::MoveToGroup => "ui-host-action-move",
        HostAction::Delete => "ui-host-action-delete",
        HostAction::PinToMenuBar => "ui-host-action-pin",
        HostAction::UnpinFromMenuBar => "ui-host-action-unpin",
        HostAction::OpenTerminal => "manage-terminal",
        HostAction::OpenFiles => "desktop-open-files",
        HostAction::ClosePreview => "desktop-close-preview",
        HostAction::OpenPreview => "desktop-open-preview",
        HostAction::Disconnect => "ui-host-action-disconnect",
    }
}

impl Render for Actions {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.upgrade().unwrap();
        let motion = store.read(cx).theme().motion;
        if self
            .menu
            .as_ref()
            .is_some_and(|menu| *menu.open.read(cx) && menu.groups(store.read(cx)).is_empty())
        {
            self.close_menu(cx)
        }
        let shown = self.menu.as_ref().is_some_and(|menu| *menu.open.read(cx));
        let sample = ui::motion::menu(&"host-menu".into(), shown, motion, w, cx);
        let s = store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let mut layer = div().absolute().inset_0();
        if let Some(menu) = self.menu.as_ref().filter(|_| shown || sample.opacity > 0.) {
            let Menu { at, ids, open, .. } = menu;
            let this = cx.weak_entity();
            let groups = std::iter::once(None)
                .chain(s.hosts().groups.iter().map(Some))
                .enumerate()
                .map(|(i, g)| {
                    let (ids, this) = (ids.clone(), this.clone());
                    let group = g.map(|g| g.id.clone());
                    let name = g.map_or_else(|| t("hosts-ungrouped"), |g| g.name.clone());
                    let glyph = if g.is_some() { Glyph::Folder } else { Glyph::Minus };
                    let mut entry = ui::MenuItem::new(name, glyph, move |w, cx| {
                        let _ = this.update(cx, |s, cx| {
                            let (hosts, ids, group) = (s.core.hosts(), ids.clone(), group.clone());
                            let mut window = w.to_async(cx);
                            let moved = async move {
                                crate::ai::approving(&mut window, |approval| hosts.move_to_group(ids.clone(), group.clone(), approval))
                                    .await
                                    .map(drop)
                            };
                            s.run(moved, cx);
                        });
                    });
                    entry.id = Some(("move-to", i).into());
                    entry
                })
                .collect::<Vec<_>>();
            let mut groups = Some(groups);
            let (mut items, mut separators) = (vec![], vec![]);
            for group in menu.groups(s) {
                if !items.is_empty() {
                    separators.push(items.len())
                }
                for item in group {
                    let (ids, this, action) = (ids.clone(), this.clone(), item.action);
                    let mut entry = match groups.take_if(|_| action == HostAction::MoveToGroup) {
                        Some(groups) => ui::MenuItem::submenu(t(label(action)), host_action_icon(action), groups),
                        None => ui::MenuItem::new(t(label(action)), host_action_icon(action), move |w, cx| {
                            let _ = this.update(cx, |s, cx| {
                                s.perform(action, ids.clone(), w, cx);
                                cx.notify()
                            });
                        }),
                    }
                    .disabled(!item.enabled);
                    entry.id = Some(label(action).into());
                    entry.destructive = host_action_destructive(action);
                    items.push(entry)
                }
            }
            layer = layer.child(
                anchored().position(*at).snap_to_window().child(
                    div()
                        .debug_selector(|| "host-menu".into())
                        .child(
                            ui::menu(items)
                                .separators(separators)
                                .controlled("host-menu".into(), open.clone(), sample, theme),
                        ),
                ),
            );
        }
        if let Some(error) = self.error.text() {
            layer = layer.child(
                div().absolute().bottom(px(m.h24)).left(px(m.spacing[3])).child(
                    ui::button(error.clone(), ui::ButtonKind::Danger, ui::ControlSize::Regular)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.error.clear();
                            cx.notify()
                        }))
                        .build(theme),
                ),
            );
        }
        layer
    }
}
