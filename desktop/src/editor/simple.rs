//! Mirrors RokanViews/Editor/EditorSimple.swift. Leave composite methods intact.
use super::*;

pub(super) struct Form<'a, 'b> {
    pub sheet: &'a Sheet,
    pub row: &'a EditorSnapshot,
    pub theme: &'a Theme,
    pub cx: &'a Context<'b, Sheet>,
}
impl Form<'_, '_> {
    pub fn column(&self) -> Div {
        div().flex().flex_col().gap(px(self.theme.metrics.spacing[3]))
    }
    pub fn line(&self) -> Div {
        div().flex().items_start().gap(px(self.theme.metrics.spacing[2]))
    }
    pub fn note(&self, key: &str) -> Div {
        div()
            .text_size(px(self.theme.metrics.caption))
            .text_color(self.theme.color(TextSecondary))
            .child(t(key))
    }
    pub fn error(&self, field: Field) -> Option<Div> {
        self.row
            .errors
            .iter()
            .find(|e| e.field == field)
            .map(|e| div().child(ui::error_text_small(("editor-error", field as usize), e.message.clone(), self.theme)))
    }
    pub fn label(&self, key: &str, content: impl IntoElement) -> Div {
        self.column().gap(px(self.theme.metrics.spacing[1])).child(self.note(key)).child(content)
    }
    pub fn field(&self, key: Input) -> Div {
        let (_, id, label) = INPUTS[key as usize];
        let input = &self.sheet.fields[key as usize];
        let mut field = ui::text_input(input, self.theme)
            .label(t(label))
            .mono(!matches!(key, Name | Notes | Tags | Password | ProxyPassword));
        if matches!(key, Password | ProxyPassword) && input.read(self.cx).text().len() != 0 {
            field = field.large_mask();
        }
        let error = if key == Host { self.sheet.address_error.map(t) } else { None }
            .or_else(|| self.row.errors.iter().find(|e| Some(e.field) == key.field()).map(|e| e.message.clone()));
        if let Some(error) = error {
            field = field.error(error)
        }
        let note = match key {
            Host => Some("ui-editor-host-note"),
            Name => Some("ui-editor-name-note"),
            Password => Some("ui-editor-password-note"),
            _ => None,
        };
        self.column()
            .debug_selector(move || id.into())
            .gap(px(self.theme.metrics.spacing[1]))
            .child(field.build())
            .when(!self.sheet.advanced, |d| {
                d.children(note.map(|key| self.note(key).line_height(px(self.theme.metrics.title))))
            })
    }
    pub fn password(&self, key: Input) -> Div {
        let proxy = key == ProxyPassword;
        let saved = if proxy { self.row.has_proxy_password } else { self.row.has_password };
        self.line().child(self.field(key).min_w_0().flex_1()).when(saved, |d| {
            d.child(
                div().mt(px(self.theme.metrics.h20)).child(
                    ui::button(t("ui-editor-password-clear"), Secondary, Regular)
                        .id(if proxy { "editor-proxy-password-clear" } else { "editor-password-clear" })
                        .on_click(self.cx.listener(move |s, _, w, cx| {
                            if s.busy() {
                                return;
                            }
                            s.set(key, "", w, cx);
                            if proxy {
                                s.editor.set_proxy_password(Some(String::new()))
                            } else {
                                s.editor.set_password(Some(String::new()))
                            }
                            s.changed(cx)
                        }))
                        .build(self.theme),
                ),
            )
        })
    }
    pub fn select(&self, key: &str, options: &[Choice], selected: &str, apply: impl Fn(&Editor, String) + 'static) -> Div {
        let index = options.iter().position(|o| o.id == selected).unwrap_or(options.len());
        let choices = options.iter().map(|o| ui::Choice::new(o.title.clone())).collect();
        let ids: Vec<_> = options.iter().map(|o| o.id.clone()).collect();
        self.label(
            key,
            ui::dropdown(
                t(key),
                choices,
                index,
                self.theme,
                self.cx.listener(move |s, n: &usize, w, cx| {
                    if s.busy() {
                        return;
                    }
                    s.flush(w, cx);
                    apply(&s.editor, ids[*n].clone());
                    s.changed(cx)
                }),
            ),
        )
    }
    pub fn address(&self) -> Div {
        let m = &self.theme.metrics;
        self.line()
            .child(self.field(User).w(px(m.editor_simple_width * 2. / 9.)))
            .child(self.field(Host).flex_1().min_w_0())
            .child(self.field(Port).w(px(if self.sheet.advanced {
                m.editor_advanced_width * 18. / 215.
            } else {
                m.editor_simple_width * 16. / 135.
            })))
    }
    pub fn identity(&self) -> Div {
        let mut groups = vec![Choice {
            id: String::new(),
            title: t("ui-editor-group-none"),
        }];
        groups.extend_from_slice(&self.row.options.groups);
        self.line().child(self.field(Name).flex_1().min_w_0()).child(
            self.select("ui-editor-group", &groups, self.row.group.as_deref().unwrap_or(""), |e, id| {
                e.set_text(Field::Group, id)
            })
            .w(px(self.theme.metrics.editor_simple_width * 8. / 27.))
            .children(self.error(Field::Group)),
        )
    }
    pub fn auth_title(&self, auth: &AuthChoice) -> String {
        match auth {
            AuthChoice::Password => t("ui-auth-password"),
            AuthChoice::Agent => t("ui-auth-agent"),
            AuthChoice::AgentPath { .. } => t("ui-auth-agent-path"),
            AuthChoice::KeyboardInteractive => t("ui-auth-keyboard"),
            AuthChoice::Key { id } => self
                .row
                .options
                .keys
                .iter()
                .find(|k| k.id == *id)
                .map_or_else(|| id.clone(), |k| k.title.clone()),
        }
    }
    pub fn warning(&self, proxy: bool) -> Option<Div> {
        let (cleared, key) = if proxy {
            (self.row.proxy_password_cleared_on_save, "ui-editor-proxy-password-cleared")
        } else {
            (self.row.password_cleared_on_save, "ui-editor-password-cleared")
        };
        cleared.then(|| self.note(key).text_color(self.theme.color(StatusWarn)))
    }
    pub fn simple(&self) -> Div {
        let kind = self.sheet.auth_kind(self.row);
        let auth = if !self.row.auth.is_empty() && editor_auth_kind(self.row.auth.clone()).is_none() {
            self.line()
                .items_center()
                .child(self.row.auth.iter().map(|a| self.auth_title(a)).collect::<Vec<_>>().join(" · "))
                .child(
                    ui::button(t("ui-editor-auth-advanced"), ui::ButtonKind::Text, Compact)
                        .id("editor-auth-advanced")
                        .on_click(self.cx.listener(|s, _, _, cx| {
                            s.advanced = true;
                            s.section = Section::Auth;
                            cx.notify()
                        }))
                        .build(self.theme),
                )
        } else {
            let choices = ["ui-auth-password", "ui-editor-auth-key", "ui-auth-agent"]
                .map(|k| ui::Choice::new(t(k)))
                .into();
            let selected = kind.map_or(3, |k| k as usize);
            let change = self
                .cx
                .listener(|s, n: &usize, w, cx| s.pick([AuthKind::Password, AuthKind::Key, AuthKind::Agent][*n], w, cx));
            div().child(ui::seg_control("editor-auth-kind", choices, selected, Regular, self.theme, change))
        };
        self.column()
            .child(self.address())
            .child(self.label("ui-editor-section-auth", auth).items_start().children(self.error(Field::Auth)))
            .when(kind == Some(AuthKind::Password), |d| d.child(self.password(Password)))
            .when(kind == Some(AuthKind::Key), |d| {
                let keys = &self.row.options.keys;
                if keys.is_empty() {
                    d.child(self.note("ui-editor-keys-none"))
                } else {
                    let selected = match self.row.auth.first() {
                        Some(AuthChoice::Key { id }) => id.as_str(),
                        _ => "",
                    };
                    d.child(self.select("ui-editor-auth-key", keys, selected, |e, id| e.set_auth(vec![AuthChoice::Key { id }])))
                }
            })
            .children(self.warning(false))
            .child(self.identity())
    }
}
