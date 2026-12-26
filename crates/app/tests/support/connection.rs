use rokan_core::connections::{AuthRef, ConnectionDraft, SecretChange};

pub fn draft(name: &str, host: &str, port: u16, auth: Vec<AuthRef>) -> ConnectionDraft {
    ConnectionDraft {
        name: name.into(),
        host: host.into(),
        port,
        user: "u".into(),
        auth,
        jump: vec![],
        proxy: None,
        known_hosts: None,
        group: None,
        notes: String::new(),
        incomplete: vec![],
        tags: vec![],
        favorite: false,
        options: Default::default(),
    }
}

pub fn secret(value: &str) -> SecretChange {
    SecretChange::Set(String::from(value).into())
}
