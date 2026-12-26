//! Offer deployment actions only for keys still present. A page counts what the form and the loaded record hold;
//! the forwards of a connection live in another model, so each app adds their count. A passed test names the jumps
//! of the form, because any edit withdraws the result.

use super::ops::{encoding_choices, fingerprint_of, keepalive_choices};
use super::secrets::present;
use super::{
    Choice, DeploymentRow, EditorField, EditorOptions, EditorPage, EditorSection, EditorSnapshot, FieldError, HostKeyRow, Outcome, State, TestRejection,
    TestView,
};
use crate::deployments::deployment_view_in;
use crate::errors::incomplete_text;
use crate::i18n::{Arg, Text};
use rokan_core::connections::SecretChange;
use uuid::Uuid;

impl State {
    pub(super) fn snapshot(&self, writes: &[Uuid], lang: &str) -> EditorSnapshot {
        let form = &self.form;
        let (draft, _) = self.draft(lang);
        let (password_cleared_on_save, proxy_password_cleared_on_save) = self.cleared_on_save(&draft);
        let keep = |change: &SecretChange| matches!(change, SecretChange::Keep);
        EditorSnapshot {
            open: self.open,
            id: self.id.map(|id| id.to_string()),
            name: form.name.render(lang),
            host: form.host.clone(),
            port: form.port.clone(),
            user: form.user.clone(),
            group: form.group.clone(),
            notes: form.notes.clone(),
            tags: form.tags.clone(),
            auth: form.auth.clone(),
            jump: form.jump.clone(),
            proxy: form.proxy.clone(),
            keepalive: form.keepalive.to_string(),
            encoding: form.encoding.clone(),
            startup: form.startup.clone(),
            forward_agent: form.forward_agent,
            shell_integration: form.shell_integration,
            keep: form.keep,
            has_password: present(&self.password, self.stored_password),
            has_proxy_password: present(&self.proxy_password, self.stored_proxy_password),
            clear_message: (password_cleared_on_save || proxy_password_cleared_on_save).then(|| {
                [
                    (password_cleared_on_save, "ui-editor-password-cleared"),
                    (proxy_password_cleared_on_save, "ui-editor-proxy-password-cleared"),
                ]
                .into_iter()
                .filter(|(clear, _)| *clear)
                .map(|(_, key)| Text::new(key).render(lang))
                .collect::<Vec<_>>()
                .join("\n")
            }),
            password_cleared_on_save,
            proxy_password_cleared_on_save,
            import_warnings: self
                .base
                .incomplete
                .iter()
                .filter(|reason| {
                    !matches!(
                        reason,
                        rokan_core::import::Incomplete::MissingUser | rokan_core::import::Incomplete::NoAuthMethod
                    )
                })
                .map(|reason| incomplete_text(reason).render(lang))
                .collect(),
            errors: self
                .errors
                .iter()
                .map(|(field, text)| (*field, text))
                .chain(self.refresh_error.iter().map(|text| (EditorField::Form, text)))
                .map(|(field, text)| FieldError {
                    field,
                    message: text.render(lang),
                })
                .collect(),
            dirty: self.copy || form != &self.base_form || !keep(&self.password) || !keep(&self.proxy_password),
            saving: self.saving,
            options: EditorOptions {
                keys: self.key_choices(),
                keepalives: keepalive_choices(self.base.options.keepalive, form.keepalive, lang),
                encodings: encoding_choices(),
                ..self.options.choices.clone()
            },
            host_keys: self
                .host_keys
                .iter()
                .map(|key| HostKeyRow {
                    algorithm: key.algorithm().as_str().to_owned(),
                    fingerprint: fingerprint_of(key),
                })
                .collect(),
            deployments: self
                .deployments
                .iter()
                .map(|d| DeploymentRow {
                    id: d.id.to_string(),
                    key: d.key.to_string(),
                    key_name: self.options.key_names.get(&d.key).cloned().unwrap_or_else(|| d.fingerprint.clone()),
                    status: deployment_view_in(d, self.current(d), &self.options.keys, writes, lang),
                })
                .collect(),
            pages: [
                (EditorSection::Basic, "ui-editor-section-basic", 0),
                (EditorSection::Auth, "ui-editor-section-auth", form.auth.len()),
                (EditorSection::Network, "ui-editor-section-network", form.jump.len()),
                (EditorSection::Session, "ui-editor-section-session", 0),
                (EditorSection::Forwards, "ui-editor-section-forwards", 0),
                (EditorSection::HostKeys, "ui-editor-section-hostkeys", self.host_keys.len()),
                (EditorSection::Deployments, "ui-editor-section-deployments", self.deployments.len()),
                (EditorSection::Notes, "ui-editor-notes", 0),
            ]
            .map(|(section, title, count)| EditorPage {
                section,
                title: Text::new(title).render(lang),
                count: count as u32,
            })
            .into(),
            test: match &self.trial.outcome {
                Outcome::Idle => TestView::Idle,
                Outcome::Running(_) => TestView::Running,
                Outcome::Passed(texts) => {
                    let via = self.via(lang);
                    let [summary, text] = texts.each_ref().map(|text| text.render(lang) + &via);
                    TestView::Passed { summary, text }
                }
                Outcome::Failed(text) => TestView::Failed { text: text.render(lang) },
            },
            test_passes: self.trial.passes,
            test_rejection: self
                .trial
                .error
                .as_ref()
                .filter(|error| self.errors.contains(error))
                .map(|(field, _)| TestRejection {
                    run: self.trial.token,
                    field: *field,
                }),
        }
    }

    fn via(&self, lang: &str) -> String {
        let choices = &self.options.choices.jumps;
        let title = |id: &String| choices.iter().find(|jump| jump.id == *id).map_or(id, |jump| &jump.title).clone();
        match self.form.jump.iter().map(title).collect::<Vec<_>>().join(" → ") {
            jump if jump.is_empty() => String::new(),
            jump => format!(" · {}", Text::new("ui-editor-test-via").arg("jump", Arg::Str(jump)).render(lang)),
        }
    }

    fn key_choices(&self) -> Vec<Choice> {
        let keys: std::collections::HashMap<_, _> = self.options.keys.iter().map(|key| (key.id.to_string(), key)).collect();
        self.options
            .choices
            .keys
            .iter()
            .map(|choice| {
                let mut choice = choice.clone();
                let Some(key) = keys.get(&choice.id) else { return choice };
                let fp = &key.fingerprint;
                let short = match fp.strip_prefix("SHA256:") {
                    Some(hash) if hash.is_ascii() && hash.len() > 6 => format!("SHA256:{}…{}", &hash[..3], &hash[hash.len() - 3..]),
                    _ => fp.clone(),
                };
                choice.title.push_str(&format!(" · {short}"));
                choice
            })
            .collect()
    }
}
