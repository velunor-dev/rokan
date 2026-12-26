//! What both clients show of plugins, as pure functions of an official or chosen package, what the host's agent
//! reports and the language: no state, clock or network. The state is `manage`'s.

pub mod confirm;
pub(crate) mod errors;
pub mod form;
pub mod list;
pub mod official;
pub use official::official;
pub mod page;
pub(crate) mod ports;
pub mod task;
pub(crate) mod text;

use rokan_core::collect::sites::Installer;
use rokan_plugin_core::manifest::{MANAGERS, Manifest};

use crate::i18n::{Arg, Text};

/// A sentence for people, and what the host or a tool said, as it said it. Both are cleaned.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginText {
    pub message: String,
    pub detail: Option<String>,
}

pub(crate) fn manager_name(manager: Installer) -> &'static str {
    match manager {
        Installer::Apt => "apt",
        Installer::Dnf => "dnf",
        Installer::Pacman => "pacman",
    }
}

pub(crate) fn say(id: &'static str, args: &[(&'static str, &str)], lang: &str) -> String {
    let text = args.iter().fold(Text::new(id), |text, (name, value)| text.arg(name, Arg::Str((*value).into())));
    text.render(lang)
}

fn managers(m: Option<&Manifest>, lang: &str) -> String {
    match m.map_or(MANAGERS.to_vec(), Manifest::managers)[..] {
        [a, b, c] => say("plugin-list-or-three", &[("a", a), ("b", b), ("c", c)], lang),
        [a, b] => say("plugin-list-or-two", &[("a", a), ("b", b)], lang),
        ref names => names.concat(),
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::official::Bundle;
    use rokan_core::collect::plugins::PluginSource;
    use rokan_plugin_core::package::{Entry, write};
    use serde_json::{Value, json};
    use std::sync::Arc;

    pub const LANGUAGES: [&str; 5] = ["en", "zh-Hans", "ja", "ko", "ru"];

    pub fn manifest(more: Value) -> Value {
        let mut m =
            json!({"api": 1, "id": "demo", "version": "1.0.0", "name": {"en": "Demo"}, "summary": {"en": "A demo"}, "author": "Someone", "agent": "0.1.0"});
        m.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        m
    }

    pub fn bundle(manifest: Value, files: &[(&str, &[u8])], origin: PluginSource) -> Arc<Bundle> {
        let files: Vec<Entry> = files
            .iter()
            .map(|(path, data)| Entry {
                path: (*path).into(),
                executable: false,
                data: data.to_vec(),
            })
            .collect();
        Bundle::read(write(manifest.to_string().as_bytes(), &files), origin).unwrap()
    }
}
