//! Mirrors RokanKit/AiStore.swift. Catalog and history revisions are independent.
//! Keep decrypted fields only for the current detail ticket.
use super::*;
use crate::bridge::Pulse;
pub struct AiStore {
    pub(super) model: Arc<AiModel>,
    pub(super) state: AiSnapshot,
    pub(super) servers: ServersSnapshot,
    pub(super) catalog: AiCatalog,
    pub(super) history: calls::History,
    pub(super) question: Option<Arc<AiPrompt>>,
    pub(super) values: HashMap<String, String>,
}
pub fn new(core: Arc<rokan_app::app::App>, pulse: Entity<Pulse>, cx: &mut App) -> Entity<AiStore> {
    let model = core.ai();
    cx.new(|cx| {
        cx.observe(&pulse, |s: &mut AiStore, _, cx| s.sync(cx)).detach();
        AiStore {
            servers: model.servers(),
            model,
            state: Default::default(),
            catalog: Default::default(),
            history: Default::default(),
            question: None,
            values: Default::default(),
        }
    })
}
impl AiStore {
    pub(crate) fn secrets(&self) -> &[PlatformSecretRow] {
        &self.catalog.secrets
    }
    pub(super) fn sync(&mut self, cx: &mut Context<Self>) {
        let next = self.model.state();
        let server = self.model.servers();
        let prev = &self.servers;
        if prev.mcp_enabled != server.mcp_enabled
            || prev.mcp_port != server.mcp_port
            || prev.mcp_listening != server.mcp_listening
            || prev.mcp_address != server.mcp_address
            || prev.cli_enabled != server.cli_enabled
            || prev.socket_listening != server.socket_listening
            || prev.last_error != server.last_error
        {
            self.servers = server;
            cx.notify()
        }
        if next == self.state {
            return;
        }
        if self.state.detail != next.detail {
            self.values.clear()
        }
        if self.state.catalog_version != next.catalog_version {
            self.catalog = self.model.catalog()
        }
        if self.state.history_version != next.history_version && !self.history.update(&self.model, &self.state, &next) {
            let view = cx.entity();
            cx.defer(move |cx| view.update(cx, |s, cx| s.sync(cx)));
            return;
        }
        self.state = next;
        cx.notify()
    }
    pub(crate) fn hide(&mut self, cx: &mut Context<Self>) {
        self.model.conceal_secrets();
        if !self.values.is_empty() {
            self.values.clear();
            cx.notify()
        }
    }
}

#[cfg(test)]
impl AiStore {
    pub(crate) fn asking(&self) -> bool {
        self.question.is_some()
    }

    pub(crate) fn asks_about(&self, key: &str) -> bool {
        self.question.as_ref().is_some_and(|question| question.text().message.contains(key))
    }
}
