//! Mirrors FilesPanelModel.swift. Keep each request bound to its originating visit and lock epoch.
use super::*;
pub(super) enum Nav {
    Up,
    Refresh,
    Go(String),
}
impl FilesStore {
    pub(super) fn sync(&mut self, store: &Entity<Store>, cx: &mut Context<Self>) {
        let s = store.read(cx);
        if self.epoch != s.lock_epoch {
            self.epoch = s.lock_epoch;
            self.turn += 1;
            self.reveal = None;
            self.opening = None;
            self.menu = None;
            self.path = None;
            self.filter = None;
            self.filtering = false;
            self.close_name();
            self.error.clear();
            cx.notify()
        }
        if self.browser.session != store.read(cx).sessions().focused {
            self.opening = None;
            self.error.clear();
            self.refresh(cx)
        }
        let s = store.read(cx);
        if let Some((session, _)) = &self.reveal {
            use rokan_app::sessions::SessionStatus::*;
            if let Some(v) = s.sessions().sessions.iter().find(|v| &v.id == session) {
                match &v.status {
                    Failed { message } | Disconnected { reason: message } => {
                        self.error.show(message);
                        self.reveal = None;
                        cx.notify()
                    }
                    Exited { .. } => {
                        self.error.show(t("files-not-connected"));
                        self.reveal = None;
                        cx.notify()
                    }
                    _ if s.sessions().focused.as_ref() != Some(session) => self.reveal = None,
                    _ => {}
                }
            } else if !self.core.sessions().state().sessions.iter().any(|v| &v.id == session) {
                self.error.show(t("session-not-found"));
                self.reveal = None;
                cx.notify()
            }
        }
    }
    pub(super) fn needs_open(&self) -> bool {
        self.browser.session.is_some() && self.browser.snapshot.status == FilesStatus::None && self.opening != self.browser.session
    }
    pub(super) fn open(&mut self, cx: &mut Context<Self>) {
        if !self.needs_open() {
            return;
        }
        let session = self.browser.session.clone().unwrap();
        self.opening = Some(session.clone());
        let files = self.core.files();
        cx.spawn(async move |weak, cx| {
            let result = files.open(session.clone()).await;
            let _ = weak.update(cx, |s, cx| {
                if s.opening.as_ref() != Some(&session) {
                    return;
                }
                s.refresh(cx);
                if let Err(e) = result {
                    s.error.show(e);
                    cx.notify()
                } else {
                    s.opening = None
                }
            });
        })
        .detach()
    }
    pub(super) fn try_reveal(&mut self, cx: &mut Context<Self>) {
        let Some((session, _)) = &self.reveal else { return };
        if self.browser.session.as_ref() != Some(session)
            || !matches!(self.browser.snapshot.status, FilesStatus::Ready | FilesStatus::Loading | FilesStatus::Failed)
        {
            return;
        }
        let (session, id) = self.reveal.take().unwrap();
        let (turn, since) = (self.turn, self.error.since());
        let files = self.core.files();
        let guard = crate::lock::Guard::at(&self.core, self.epoch);
        cx.spawn(async move |weak, cx| {
            let result = files.reveal(session.clone(), id).await;
            guard.apply(&weak, cx, |s, cx| {
                if s.turn != turn {
                    return;
                }
                s.refresh(cx);
                if s.browser.session.as_ref() != Some(&session) {
                    return;
                }
                match result {
                    Ok(Some(r)) if r.dir == s.browser.snapshot.path && r.visit == s.browser.snapshot.visit => {
                        if let (Some(p), Some(name)) = (s.browser.place.clone(), r.name) {
                            s.apply(files.select_ids(p, vec![name]), cx);
                            if let Some(idx) = s.browser.indexes.first() {
                                s.scroll.scroll_to_item(*idx as usize, gpui_kit::ScrollStrategy::Nearest)
                            }
                        }
                        s.error.settle(since, r.note.map_or(Ok(()), Err));
                    }
                    Err(e) => s.error.show(e),
                    _ => {}
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn navigate(&mut self, nav: Nav, cx: &mut Context<Self>) {
        let Some(session) = self.browser.session.clone() else { return };
        let files = self.core.files();
        self.run(
            async move {
                match nav {
                    Nav::Go(path) => files.go(session, path).await,
                    Nav::Refresh => files.refresh(session).await,
                    Nav::Up => files.up(session).await,
                }
            },
            cx,
        )
    }
    pub(super) fn run(&mut self, work: impl Future<Output = Result<(), AppError>> + 'static, cx: &mut Context<Self>) {
        let (epoch, session) = (self.epoch, self.browser.session.clone());
        let current = move |s: &Self| s.epoch == epoch && s.browser.session == session;
        crate::lock::report(self, |s| &mut s.error, current, work, cx)
    }
}
