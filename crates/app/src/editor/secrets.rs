//! Passwords in the editor: pending changes, what a snapshot shows, and when a changed target
//! drops or clears one. A removal was decided on the version shown, so a newer version of the record drops it: that
//! version may hold a password saved elsewhere since.

use super::{EditorField, State};
use crate::i18n::Text;
use rokan_core::connections::{ConnectionDraft, ProxyConfig, SecretChange};
use zeroize::Zeroizing;

#[derive(PartialEq)]
pub(super) struct Target {
    pub(super) login: (String, u16, String),
    pub(super) proxy: Option<ProxyConfig>,
}

impl State {
    pub(super) fn target(&self, lang: &str) -> Target {
        let (d, _) = self.draft(lang);
        Target {
            login: (d.host, d.port, d.user),
            proxy: d.proxy,
        }
    }

    pub(super) fn cleared_on_save(&self, draft: &ConnectionDraft) -> (bool, bool) {
        let keep = |change: &SecretChange| matches!(change, SecretChange::Keep);
        let base = &self.base;
        let moved = (&draft.host, draft.port, &draft.user) != (&base.host, base.port, &base.user);
        (
            self.stored_password && keep(&self.password) && moved,
            self.stored_proxy_password && keep(&self.proxy_password) && draft.proxy != base.proxy,
        )
    }
}

fn reentry(field: EditorField) -> (EditorField, Text) {
    let id = if field == EditorField::Proxy {
        "editor-proxy-password-reentry"
    } else {
        "editor-password-reentry"
    };
    (field, Text::new(id))
}

fn removal_undone(field: EditorField) -> (EditorField, Text) {
    let id = if field == EditorField::Proxy {
        "editor-proxy-password-clear-undone"
    } else {
        "editor-password-clear-undone"
    };
    (field, Text::new(id))
}

pub(super) fn drop_change(change: &mut SecretChange, field: EditorField, moved: bool, newer: bool) -> Option<(EditorField, Text)> {
    let notice = match change {
        SecretChange::Set(_) if moved => reentry(field),
        SecretChange::Clear if newer => removal_undone(field),
        _ => return None,
    };
    *change = SecretChange::Keep;
    Some(notice)
}

pub(super) fn is_notice(error: &(EditorField, Text), field: EditorField) -> bool {
    *error == reentry(field) || *error == removal_undone(field)
}

pub(super) fn secret_change(value: Option<Zeroizing<String>>) -> Option<SecretChange> {
    value.map(|value| if value.is_empty() { SecretChange::Clear } else { SecretChange::Set(value) })
}

pub(super) fn copy(change: &SecretChange) -> SecretChange {
    match change {
        SecretChange::Keep => SecretChange::Keep,
        SecretChange::Clear => SecretChange::Clear,
        SecretChange::Set(value) => SecretChange::Set(value.clone()),
    }
}

pub(super) fn present(change: &SecretChange, stored: bool) -> bool {
    match change {
        SecretChange::Keep => stored,
        SecretChange::Clear => false,
        SecretChange::Set(_) => true,
    }
}
