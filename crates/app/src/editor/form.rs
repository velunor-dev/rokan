//! Convert between the connection form and its draft. Apply only edits to the loaded draft
//! because the form cannot round-trip everything, including non-UTF-8 agent paths.

use super::ops::Options;
use super::{AuthChoice, EditorField, ProxyInput, ProxyKindInput, State, Trial};
use crate::backend::{BResult, BackendError};
use crate::errors::error_text;
use crate::forwards::parse_port;
use crate::i18n::Text;
use rokan_core::connections::{
    AuthRef, ConnectionDraft, ConnectionError, ConnectionField, ConnectionOptions, ConnectionProfile, ProxyConfig, STARTUP_LIMIT, SecretChange, normalized_tags,
};
use rokan_core::import::Incomplete;
use rokan_core::keys::KeyError;
use rokan_core::ssh::{Endpoint, ManagerError, ProxyKind};
use std::mem;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

const DEFAULT_PORT: u16 = 22;

#[derive(Clone, PartialEq)]
pub(super) enum Name {
    Plain(String),
    Copy(Text),
}

#[derive(Clone, PartialEq)]
pub(super) struct Form {
    pub(super) name: Name,
    pub(super) host: String,
    pub(super) port: String,
    pub(super) user: String,
    pub(super) group: Option<String>,
    pub(super) notes: String,
    pub(super) tags: Vec<String>,
    pub(super) auth: Vec<AuthChoice>,
    pub(super) jump: Vec<String>,
    pub(super) proxy: Option<ProxyInput>,
    pub(super) keepalive: u16,
    pub(super) encoding: String,
    pub(super) startup: String,
    pub(super) forward_agent: bool,
    pub(super) shell_integration: bool,
    pub(super) keep: bool,
}

impl State {
    pub(super) fn closed(generation: u64) -> State {
        let base = empty_draft();
        let form = form_of(&base);
        State {
            generation,
            turn: Arc::new(AsyncMutex::new(())),
            open: false,
            id: None,
            version: None,
            base,
            base_form: form.clone(),
            form,
            copy: false,
            stored_password: false,
            stored_proxy_password: false,
            password: SecretChange::Keep,
            proxy_password: SecretChange::Keep,
            password_edits: 0,
            proxy_password_edits: 0,
            errors: Vec::new(),
            refresh_error: None,
            saving: false,
            options: Options::default(),
            deployments: Vec::new(),
            host_keys: Vec::new(),
            trial: Trial::default(),
        }
    }

    pub(super) fn close(&mut self) {
        self.cancel_test();
        let trial = Trial {
            error: None,
            ..mem::take(&mut self.trial)
        };
        *self = State {
            trial,
            ..State::closed(self.generation + 1)
        };
    }

    pub(super) fn draft(&self, lang: &str) -> (ConnectionDraft, Vec<(EditorField, Text)>) {
        let (form, loaded) = (&self.form, &self.base_form);
        let mut d = self.base.clone();
        let mut errors = Vec::new();
        let not_found = || error_text(&BackendError::Connection(ConnectionError::NotFound));
        if form.host != loaded.host {
            d.host = Endpoint::parse_host(&form.host).unwrap_or_else(|_| form.host.clone());
        }
        if d.host.is_empty() {
            errors.push((EditorField::Host, Text::new("editor-host-missing")));
        }
        d.name = form.name.render(lang);
        if d.name.trim().is_empty() {
            d.name = d.host.clone();
        }
        if form.port != loaded.port {
            d.port = parse_port(&form.port).unwrap_or_else(|| {
                errors.push((EditorField::Port, Text::new("editor-port-invalid")));
                0
            });
        }
        if form.user != loaded.user {
            d.user = form.user.clone();
        }
        if form.notes != loaded.notes {
            d.notes = form.notes.clone();
        }
        if form.group != loaded.group {
            match form.group.as_deref().map(Uuid::parse_str).transpose() {
                Ok(group) => d.group = group,
                Err(_) => errors.push((EditorField::Group, not_found())),
            }
        }
        if form.auth != loaded.auth {
            match form.auth.iter().map(auth_ref).collect() {
                Some(auth) => d.auth = auth,
                None => errors.push((EditorField::Auth, error_text(&BackendError::Key(KeyError::NotFound)))),
            }
        }
        if form.jump != loaded.jump {
            match form.jump.iter().map(|id| Uuid::parse_str(id).ok()).collect() {
                Some(jump) => d.jump = jump,
                None => errors.push((EditorField::Jump, not_found())),
            }
        }
        if form.proxy != loaded.proxy {
            d.proxy = form.proxy.as_ref().map(|input| proxy_config(input, &mut errors));
        }
        if form.tags != loaded.tags {
            d.tags = form.tags.clone();
        }
        if normalized_tags(d.tags.clone()).is_err() {
            errors.push((EditorField::Tags, Text::new("editor-tags-invalid")));
        }
        if form.keepalive != loaded.keepalive {
            d.options.keepalive = form.keepalive;
        }
        if form.encoding != loaded.encoding {
            d.options.encoding = form.encoding.clone();
        }
        if form.startup != loaded.startup {
            d.options.startup = form.startup.clone();
        }
        if d.options.startup.chars().count() > STARTUP_LIMIT || d.options.startup.contains(char::is_control) {
            errors.push((EditorField::Startup, Text::new("editor-startup-invalid")));
        }
        if form.forward_agent != loaded.forward_agent {
            d.options.forward_agent = form.forward_agent;
        }
        if form.shell_integration != loaded.shell_integration {
            d.options.shell_integration = form.shell_integration;
        }
        if form.keep != loaded.keep {
            d.options.keep = form.keep;
        }
        let base = &self.base;
        d.incomplete.retain(|reason| {
            use EditorField as Field;
            let (field, fixed) = match reason {
                Incomplete::MissingUser | Incomplete::NoAuthMethod => return false,
                Incomplete::JumpNotImported { .. } | Incomplete::NestedJump { .. } => (Field::Jump, d.jump != base.jump && !d.jump.is_empty()),
                Incomplete::ProxyUnsupported => (Field::Proxy, d.proxy != base.proxy && d.proxy.is_some()),
                Incomplete::KeyAuthUnsupported | Incomplete::KeyNotFound { .. } | Incomplete::KeyUnusable { .. } => (Field::Auth, d.auth != base.auth),
                Incomplete::UnsupportedOption { option, .. }
                | Incomplete::UnknownOption { option, .. }
                | Incomplete::UnresolvedToken { option, .. }
                | Incomplete::InvalidValue { field: option }
                | Incomplete::UnknownField { field: option } => match option.to_ascii_lowercase().as_str() {
                    "host" | "hostname" | "address" => (Field::Host, !d.host.eq_ignore_ascii_case(&base.host)),
                    "port" => (Field::Port, d.port != base.port),
                    "proxy" | "proxycommand" => (Field::Proxy, d.proxy != base.proxy && d.proxy.is_some()),
                    "jump" | "proxyjump" => (Field::Jump, d.jump != base.jump && !d.jump.is_empty()),
                    "user" => (Field::User, d.user != base.user),
                    "auth"
                    | "identityfile"
                    | "identityagent"
                    | "identitiesonly"
                    | "pubkeyauthentication"
                    | "passwordauthentication"
                    | "preferredauthentications" => (Field::Auth, d.auth != base.auth),
                    "group" => (Field::Group, d.group != base.group),
                    "notes" => (Field::Notes, d.notes != base.notes),
                    "name" => (Field::Name, d.name != base.name),
                    _ => (Field::Form, false),
                },
                _ => (Field::Form, false),
            };
            if !fixed {
                errors.push((field, crate::errors::incomplete_text(reason)));
            }
            !fixed
        });
        if d.user.is_empty() {
            errors.push((EditorField::User, Text::new("incomplete-missing-user")));
        }
        if d.auth.is_empty() {
            errors.push((EditorField::Auth, Text::new("incomplete-no-auth-method")));
        }
        (d, errors)
    }
}

impl Name {
    pub(super) fn render(&self, lang: &str) -> String {
        match self {
            Name::Plain(name) => name.clone(),
            Name::Copy(text) => text.render(lang),
        }
    }
}

pub(super) fn rebase(loaded: &Form, edited: &Form, fresh: Form) -> Form {
    fn pick<T: Clone + PartialEq>(loaded: &T, edited: &T, fresh: T) -> T {
        if edited != loaded { edited.clone() } else { fresh }
    }
    Form {
        name: pick(&loaded.name, &edited.name, fresh.name),
        host: pick(&loaded.host, &edited.host, fresh.host),
        port: pick(&loaded.port, &edited.port, fresh.port),
        user: pick(&loaded.user, &edited.user, fresh.user),
        group: pick(&loaded.group, &edited.group, fresh.group),
        notes: pick(&loaded.notes, &edited.notes, fresh.notes),
        tags: pick(&loaded.tags, &edited.tags, fresh.tags),
        auth: pick(&loaded.auth, &edited.auth, fresh.auth),
        jump: pick(&loaded.jump, &edited.jump, fresh.jump),
        proxy: pick(&loaded.proxy, &edited.proxy, fresh.proxy),
        keepalive: pick(&loaded.keepalive, &edited.keepalive, fresh.keepalive),
        encoding: pick(&loaded.encoding, &edited.encoding, fresh.encoding),
        startup: pick(&loaded.startup, &edited.startup, fresh.startup),
        forward_agent: pick(&loaded.forward_agent, &edited.forward_agent, fresh.forward_agent),
        shell_integration: pick(&loaded.shell_integration, &edited.shell_integration, fresh.shell_integration),
        keep: pick(&loaded.keep, &edited.keep, fresh.keep),
    }
}

pub(crate) fn empty_draft() -> ConnectionDraft {
    ConnectionDraft {
        name: String::new(),
        host: String::new(),
        port: DEFAULT_PORT,
        user: String::new(),
        auth: Vec::new(),
        jump: Vec::new(),
        proxy: None,
        known_hosts: None,
        group: None,
        notes: String::new(),
        incomplete: Vec::new(),
        tags: Vec::new(),
        favorite: false,
        options: ConnectionOptions::default(),
    }
}

pub(crate) fn draft_of(p: &ConnectionProfile) -> ConnectionDraft {
    ConnectionDraft {
        name: p.name.clone(),
        host: p.host.clone(),
        port: p.port,
        user: p.user.clone(),
        auth: p.auth.clone(),
        jump: p.jump.clone(),
        proxy: p.proxy.clone(),
        known_hosts: p.known_hosts.clone(),
        group: p.group,
        notes: p.notes.clone(),
        incomplete: p.incomplete.clone(),
        tags: p.tags.clone(),
        favorite: p.favorite,
        options: p.options.clone(),
    }
}

pub(super) fn form_of(d: &ConnectionDraft) -> Form {
    Form {
        name: Name::Plain(d.name.clone()),
        host: d.host.clone(),
        port: d.port.to_string(),
        user: d.user.clone(),
        group: d.group.map(|group| group.to_string()),
        notes: d.notes.clone(),
        tags: d.tags.clone(),
        auth: d.auth.iter().map(auth_choice).collect(),
        jump: d.jump.iter().map(Uuid::to_string).collect(),
        proxy: d.proxy.as_ref().map(|proxy| ProxyInput {
            kind: match proxy.kind {
                ProxyKind::Socks5 => ProxyKindInput::Socks5,
                ProxyKind::Http => ProxyKindInput::Http,
            },
            host: proxy.host.clone(),
            port: proxy.port.to_string(),
            user: proxy.user.clone().unwrap_or_default(),
        }),
        keepalive: d.options.keepalive,
        encoding: d.options.encoding.clone(),
        startup: d.options.startup.clone(),
        forward_agent: d.options.forward_agent,
        shell_integration: d.options.shell_integration,
        keep: d.options.keep,
    }
}

fn auth_choice(auth: &AuthRef) -> AuthChoice {
    match auth {
        AuthRef::Password => AuthChoice::Password,
        AuthRef::Key(id) => AuthChoice::Key { id: id.to_string() },
        AuthRef::Agent => AuthChoice::Agent,
        AuthRef::AgentPath(path) => AuthChoice::AgentPath {
            path: path.display().to_string(),
        },
        AuthRef::KeyboardInteractive => AuthChoice::KeyboardInteractive,
    }
}

fn auth_ref(auth: &AuthChoice) -> Option<AuthRef> {
    Some(match auth {
        AuthChoice::Password => AuthRef::Password,
        AuthChoice::Key { id } => AuthRef::Key(Uuid::parse_str(id).ok()?),
        AuthChoice::Agent => AuthRef::Agent,
        AuthChoice::AgentPath { path } => AuthRef::AgentPath(path.into()),
        AuthChoice::KeyboardInteractive => AuthRef::KeyboardInteractive,
    })
}

fn proxy_config(input: &ProxyInput, errors: &mut Vec<(EditorField, Text)>) -> ProxyConfig {
    if input.host.is_empty() {
        errors.push((EditorField::Proxy, Text::new("editor-proxy-host-missing")));
    }
    ProxyConfig {
        kind: match input.kind {
            ProxyKindInput::Socks5 => ProxyKind::Socks5,
            ProxyKindInput::Http => ProxyKind::Http,
        },
        host: Endpoint::parse_host(&input.host).unwrap_or_else(|_| input.host.clone()),
        port: parse_port(&input.port).unwrap_or_else(|| {
            errors.push((EditorField::Proxy, Text::new("editor-proxy-port-invalid")));
            0
        }),
        user: (!input.user.is_empty()).then(|| input.user.clone()),
    }
}

pub(super) fn field_of(e: &BackendError) -> EditorField {
    let (BackendError::Connection(e) | BackendError::Manager(ManagerError::Profile(e))) = e else {
        return EditorField::Form;
    };
    match e {
        ConnectionError::Invalid(field) => match *field {
            ConnectionField::Host => EditorField::Host,
            ConnectionField::Port => EditorField::Port,
            ConnectionField::User => EditorField::User,
            ConnectionField::Auth => EditorField::Auth,
            ConnectionField::Jump => EditorField::Jump,
            ConnectionField::ProxyHost | ConnectionField::ProxyPort | ConnectionField::ProxyUser => EditorField::Proxy,
            ConnectionField::Tags => EditorField::Tags,
            ConnectionField::Group => EditorField::Group,
            ConnectionField::Keepalive => EditorField::Keepalive,
            ConnectionField::Encoding => EditorField::Encoding,
            ConnectionField::Startup => EditorField::Startup,
            _ => EditorField::Form,
        },
        ConnectionError::JumpCycle | ConnectionError::NestedJump => EditorField::Jump,
        _ => EditorField::Form,
    }
}

pub(crate) fn parse(id: &str) -> BResult<Uuid> {
    Uuid::parse_str(id).map_err(|_| BackendError::Connection(ConnectionError::NotFound))
}
