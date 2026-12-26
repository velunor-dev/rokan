//! Mirrors RokanViews/Editor/EditorModel.swift. Input entities hold drafts until flush.
//! Parse the whole address first and never put a rejected address in notices or hints.
//! Pending approval belongs to the original group and lock generation.
//! A save that conflicts reloads the draft. Inputs that still show the previous snapshot follow the new one, otherwise
//! the next flush would write the old values back.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Input {
    User,
    Host,
    Port,
    Name,
    Password,
    ProxyHost,
    ProxyPort,
    ProxyUser,
    ProxyPassword,
    Tags,
    Startup,
    Notes,
}
pub(super) const INPUTS: [(Input, &str, &str); 12] = [
    (User, "editor-user", "ui-editor-user"),
    (Host, "editor-host", "ui-editor-host"),
    (Port, "editor-port", "ui-editor-port"),
    (Name, "editor-name", "ui-editor-name"),
    (Password, "editor-password", "ui-auth-password"),
    (ProxyHost, "editor-proxy-host", "ui-editor-proxy-host"),
    (ProxyPort, "editor-proxy-port", "ui-editor-port"),
    (ProxyUser, "editor-proxy-user", "ui-editor-user"),
    (ProxyPassword, "editor-proxy-password", "ui-auth-password"),
    (Tags, "editor-tags", "ui-editor-tags"),
    (Startup, "editor-startup", "ui-editor-startup"),
    (Notes, "editor-notes", "ui-editor-notes"),
];
impl Input {
    pub(super) fn field(self) -> Option<Field> {
        Some(match self {
            User => Field::User,
            Host => Field::Host,
            Port => Field::Port,
            Name => Field::Name,
            Notes => Field::Notes,
            Startup => Field::Startup,
            Tags => Field::Tags,
            _ => return None,
        })
    }
    fn stored(self, s: &EditorSnapshot) -> &str {
        match self {
            User => &s.user,
            Host => &s.host,
            Port => &s.port,
            Name => &s.name,
            Notes => &s.notes,
            Startup => &s.startup,
            ProxyHost => s.proxy.as_ref().map_or("", |p| &p.host),
            ProxyPort => s.proxy.as_ref().map_or("", |p| &p.port),
            ProxyUser => s.proxy.as_ref().map_or("", |p| &p.user),
            _ => "",
        }
    }
}
#[derive(Clone)]
pub(super) enum Next {
    Editor(OpenEditor),
    Windows(Option<String>),
}
pub(super) enum After {
    Reopen(Option<Next>),
    Window(crate::sheet::Then),
}
pub(super) enum Question {
    Discard(After),
    Clear(String),
    Remove(String, u64),
    Revoke(Box<ActionPrompt>),
}
pub(super) struct Sheet {
    pub store: Entity<Store>,
    pub core: Arc<Core>,
    pub editor: Arc<Editor>,
    pub fields: [Entity<InputState>; INPUTS.len()],
    pub paths: Vec<(usize, Entity<InputState>)>,
    pub advanced: bool,
    pub section: Section,
    pub nav: ui::list_nav::ListFocus,
    pub address_error: Option<&'static str>,
    pub error: Option<String>,
    pub pending: Option<bool>,
    pub question: Option<Question>,
    pub exiting: Option<(String, String, String)>,
    pub saves: u64,
    pub removing: bool,
    pub deploying: bool,
    pub saving_forward: bool,
    pub life: ui::SheetLife,
    pub nested: Option<AnyView>,
    picked: Option<(AuthKind, Vec<AuthChoice>)>,
    kept: [Option<Vec<AuthChoice>>; 3],
    pub restart: Option<Next>,
    rejection: Option<TestRejection>,
    pub shown: EditorSnapshot,
}
impl Sheet {
    pub(super) fn new(store: Entity<Store>, core: Arc<Core>, s: &EditorSnapshot, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = core.editor();
        let advanced = store.read(cx).settings().editor_advanced || editor_needs_advanced(s);
        let fields = std::array::from_fn(|n| {
            let (key, _, label) = INPUTS[n];
            let input = ui::input_state(t(label), "", matches!(key, Password | ProxyPassword), w, cx);
            ui::fill_input(&input, key.stored(s).to_owned(), w, cx);
            cx.subscribe_in(&input, w, move |this, input, event: &InputEvent, w, cx| {
                if this.busy() || input.read(cx).is_composing() || !matches!(event, InputEvent::Change) {
                    return;
                }
                this.changed(cx);
                if key == Host {
                    this.address_error = None;
                    this.hint(w, cx)
                }
                if key == Tags {
                    this.tags(false, w, cx)
                }
            })
            .detach();
            if key == Tags {
                ui::on_enter(&input, w, cx, |this, _, _, w, cx| {
                    if !this.busy() {
                        this.tags(true, w, cx)
                    }
                })
            }
            input
        });
        cx.on_release_in(w, move |this, w, cx| {
            this.clear(w, cx);
            if !this.life.closing() {
                this.editor.close()
            }
        })
        .detach();
        cx.observe_in(&store.read(cx).pulse(ModelId::Editor).clone(), w, |this, _, w, cx| {
            let snapshot = this.editor.state();
            if !this.life.closing() && snapshot.open {
                this.saved_hints(&snapshot, w, cx);
                if snapshot.test_rejection != this.rejection {
                    this.rejection = snapshot.test_rejection.clone();
                    if let Some(rejection) = &this.rejection {
                        this.reveal(&[rejection.field])
                    }
                }
                this.adopt(snapshot, w, cx);
                cx.notify()
            }
        })
        .detach();
        cx.observe(&store.read(cx).features.forwards.clone(), |s, _, cx| {
            if s.advanced {
                cx.notify()
            }
        })
        .detach();
        let mut sheet = Self {
            store,
            editor,
            core,
            fields,
            advanced,
            section: Section::Basic,
            nav: ui::list_nav::ListFocus::new(cx),
            address_error: None,
            error: None,
            pending: None,
            saves: 0,
            question: None,
            exiting: None,
            removing: false,
            deploying: false,
            saving_forward: false,
            paths: vec![],
            life: Default::default(),
            nested: None,
            kept: Default::default(),
            picked: None,
            restart: None,
            rejection: s.test_rejection.clone(),
            shown: s.clone(),
        };
        sheet.hint(w, cx);
        sheet.saved_hints(s, w, cx);
        sheet.sync_paths(s, w, cx);
        sheet
    }
    fn saved_hints(&self, s: &EditorSnapshot, w: &mut Window, cx: &mut App) {
        for (key, saved) in [(Password, s.has_password), (ProxyPassword, s.has_proxy_password)] {
            self.fields[key as usize].update(cx, |i, cx| {
                i.set_placeholder(if saved { t("ui-editor-password-saved") } else { String::new() }, w, cx)
            })
        }
    }
    fn hint(&self, w: &mut Window, cx: &mut App) {
        let name = match split_address(self.value(Host, cx)) {
            EditorAddress::Parsed { host, .. } => host,
            _ => String::new(),
        };
        self.fields[Name as usize].update(cx, |i, cx| i.set_placeholder(name, w, cx))
    }
    pub(super) fn value(&self, k: Input, cx: &App) -> String {
        ui::input_value(&self.fields[k as usize], cx).to_string()
    }
    pub(super) fn set(&self, k: Input, value: &str, w: &mut Window, cx: &mut App) {
        ui::fill_input(&self.fields[k as usize], value.to_owned(), w, cx)
    }
    fn adopt(&mut self, new: EditorSnapshot, w: &mut Window, cx: &mut Context<Self>) {
        for (k, _, _) in INPUTS {
            let (old, new) = (k.stored(&self.shown), k.stored(&new));
            if old != new && self.value(k, cx) == old {
                self.set(k, new, w, cx)
            }
        }
        if self.mirrors(&self.shown.auth, cx) && !self.mirrors(&new.auth, cx) {
            self.sync_paths(&new, w, cx)
        }
        self.shown = new;
        self.hint(w, cx)
    }
    fn mirrors(&self, auth: &[AuthChoice], cx: &App) -> bool {
        let mut inputs = self.paths.iter();
        auth.iter().enumerate().all(|(n, item)| match item {
            AuthChoice::AgentPath { path } => inputs.next().is_some_and(|(k, i)| *k == n && ui::input_value(i, cx).as_ref() == path),
            _ => true,
        }) && inputs.next().is_none()
    }
    fn clear(&self, w: &mut Window, cx: &mut App) {
        for k in [Password, ProxyPassword, Host] {
            self.set(k, "", w, cx)
        }
    }
    pub(super) fn changed(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.editor.cancel_test();
        cx.notify()
    }
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some() || self.life.closing() || self.question.is_some() || self.nested.is_some()
    }
    fn dirty(&self, cx: &App) -> bool {
        let s = self.editor.state();
        s.dirty || INPUTS.iter().any(|(k, _, _)| self.value(*k, cx) != k.stored(&s)) || !self.mirrors(&s.auth, cx)
    }
    pub(super) fn flush(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.adopt(self.editor.state(), w, cx);
        let s = self.shown.clone();
        self.address_error = match split_address(self.value(Host, cx)) {
            EditorAddress::Invalid { issue } => Some(match issue {
                AddressIssue::Password => "ui-editor-address-password",
                AddressIssue::User => "ui-editor-address-user",
                AddressIssue::Host => "ui-editor-address-host",
                AddressIssue::Port => "ui-editor-address-port",
            }),
            EditorAddress::Parsed { user, host, port } => {
                for (key, value) in [(Host, Some(host)), (User, user), (Port, port)] {
                    if let Some(text) = value
                        && text != self.value(key, cx)
                    {
                        self.set(key, &text, w, cx)
                    }
                }
                None
            }
        };
        for k in [Host, User, Port, Name, Startup, Notes] {
            if k == Host && self.address_error.is_some() {
                continue;
            }
            let text = self.value(k, cx);
            if text != k.stored(&s) {
                self.editor.set_text(k.field().unwrap(), text)
            }
        }
        if let Some(proxy) = s.proxy {
            let p = ProxyInput {
                kind: proxy.kind,
                host: self.value(ProxyHost, cx),
                port: self.value(ProxyPort, cx),
                user: self.value(ProxyUser, cx),
            };
            if proxy != p {
                self.editor.set_proxy(Some(p))
            }
        }
        let mut auth = s.auth;
        let mut changed = false;
        for (index, input) in &self.paths {
            let value = ui::input_value(input, cx);
            if let Some(AuthChoice::AgentPath { path }) = auth.get_mut(*index)
                && *path != value.as_ref()
            {
                *path = value.to_string();
                changed = true
            }
        }
        if changed {
            self.editor.set_auth(auth)
        }
        self.tags(true, w, cx);
        for k in [Password, ProxyPassword] {
            let secret = std::mem::take(&mut *ui::input_secret(&self.fields[k as usize], cx));
            if !secret.is_empty() {
                self.set(k, "", w, cx);
                if k == Password {
                    self.editor.set_password(Some(secret))
                } else {
                    self.editor.set_proxy_password(Some(secret))
                }
            }
        }
        cx.notify();
        if self.address_error.is_some() {
            self.reveal(&[Field::Host]);
            false
        } else {
            true
        }
    }
    pub(super) fn auth_kind(&self, s: &EditorSnapshot) -> Option<AuthKind> {
        self.picked
            .as_ref()
            .filter(|(_, over)| over == &s.auth)
            .map(|(k, _)| *k)
            .or_else(|| editor_auth_kind(s.auth.clone()))
    }
    pub(super) fn pick(&mut self, k: AuthKind, w: &mut Window, cx: &mut Context<Self>) {
        let s = self.editor.state();
        if self.busy() || Some(k) == self.auth_kind(&s) {
            return;
        }
        if let Some(current) = editor_auth_kind(s.auth.clone()) {
            self.kept[current as usize] = Some(s.auth.clone())
        }
        let auth = self.kept[k as usize].clone().or_else(|| {
            Some(vec![match k {
                AuthKind::Password => AuthChoice::Password,
                AuthKind::Agent => AuthChoice::Agent,
                AuthKind::Key => AuthChoice::Key {
                    id: s.options.keys.first()?.id.clone(),
                },
            }])
        });
        self.changed(cx);
        let Some(auth) = auth else {
            self.picked = Some((k, s.auth));
            return;
        };
        self.picked = None;
        if !auth.contains(&AuthChoice::Password) {
            self.set(Password, "", w, cx)
        }
        self.flush(w, cx);
        self.editor.set_auth(auth)
    }
    pub(super) fn reveal(&mut self, fields: &[Field]) {
        if let Some(target) = editor_reveal(fields) {
            self.section = target.section;
            self.advanced |= target.advanced
        }
    }
    pub(super) fn cancel(&mut self, next: Option<Next>, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if self.dirty(cx) {
            self.question = Some(Question::Discard(After::Reopen(next)));
            cx.notify()
        } else {
            self.finish(next, w, cx)
        }
    }
    pub(super) fn keeps(&mut self, then: crate::sheet::Then, cx: &mut Context<Self>) -> bool {
        if self.life.closing() || !self.dirty(cx) {
            return false;
        }
        if !self.busy() {
            self.question = Some(Question::Discard(After::Window(then)));
            cx.notify()
        }
        true
    }
    fn finish(&mut self, next: Option<Next>, w: &mut Window, cx: &mut Context<Self>) {
        self.clear(w, cx);
        self.editor.close();
        self.restart = next;
        self.life.close(cx);
    }
    fn set_pending(&mut self, pending: Option<bool>, cx: &mut Context<Self>) {
        self.pending = pending;
        for input in self.fields.iter().chain(self.paths.iter().map(|(_, i)| i)) {
            input.update(cx, |i, cx| i.set_disabled(pending.is_some(), cx))
        }
        cx.notify()
    }
    pub(super) fn save(&mut self, connect: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.removing {
            return;
        }
        self.saves += 1;
        self.error = None;
        if !self.flush(w, cx) {
            return;
        }
        let s = self.editor.state();
        self.set_pending(Some(connect), cx);
        if let Some(message) = s.clear_message {
            self.question = Some(Question::Clear(message))
        } else {
            self.submit(w, cx)
        }
    }
    pub(super) fn answer(&mut self, yes: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.exiting = self.question();
        let Some(question) = self.question.take() else { return };
        cx.notify();
        match question {
            Question::Clear(_) if yes => self.submit(w, cx),
            Question::Clear(_) => self.set_pending(None, cx),
            Question::Discard(After::Reopen(next)) if yes => self.finish(next, w, cx),
            Question::Discard(After::Window(then)) if yes => {
                self.finish(None, w, cx);
                w.defer(cx, move |w, cx| then(w, cx))
            }
            Question::Remove(key, saves) if yes && saves == self.saves && !self.removing && !self.busy() => self.remove_key(key, cx),
            Question::Revoke(p) => self.answer_revoke(p.ticket, yes, cx),
            _ => {}
        }
    }
    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let core = self.core.clone();
        let guard = crate::lock::Guard::new(self.store.read(cx));
        let connect = self.pending == Some(true);
        cx.spawn_in(w, async move |weak, cx| {
            let editor = core.editor();
            let saved = crate::ai::approving(cx, |approval| editor.save(approval)).await;
            let current = || guard.valid() && !core.state().lock.locked;
            let result = match saved {
                Ok(Some(id)) if connect && current() => core.open_host(id).await.map(|opened| matches!(opened, HostOpen::Connected { .. })),
                Ok(saved) => Ok(saved.is_some()),
                Err(e) => Err(e),
            };
            if !current() {
                return;
            }
            let _ = weak.update_in(cx, |s, w, cx| {
                s.set_pending(None, cx);
                match result {
                    Ok(true) => s.finish(None, w, cx),
                    Ok(false) => {}
                    Err(e) => {
                        let snap = s.editor.state();
                        if snap.errors.is_empty() {
                            s.error = Some(e.to_string())
                        } else {
                            s.reveal(&snap.errors.iter().map(|e| e.field).collect::<Vec<_>>())
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach()
    }
}
