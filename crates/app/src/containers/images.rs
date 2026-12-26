//! The local prune preview lists distinct dangling images without users and estimates decimal sizes.
//! Docker prunes all eligible images at execution time, without restricting the command to these IDs.

use super::{ContainerImage, State};

pub(super) fn display_quantity(raw: &str, lang: &str) -> String {
    if lang != "ru" {
        return raw.to_owned();
    }
    let mut value = crate::format::decimal(raw.to_owned(), lang);
    let digits = raw.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 3
        && let Ok(n) = raw[..digits].parse()
    {
        value.replace_range(..digits, &crate::format::count_in(n, lang));
    }
    value
}

pub(super) fn display_size(n: u64, lang: &str) -> String {
    let raw = if n.is_multiple_of(1_000_000) {
        format!("{} MB", n / 1_000_000)
    } else if n > 1_000_000 {
        format!("{:.2} MB", n as f64 / 1e6)
    } else {
        format!("{n} B")
    };
    display_quantity(&raw, lang)
}

impl State {
    pub(super) fn dangling(&self) -> impl Iterator<Item = &ContainerImage> {
        let mut seen = std::collections::HashSet::new();
        self.rows.images.iter().filter_map(move |row| {
            let image = &row.image;
            (image.dangling && row.disabled_reason.is_none() && seen.insert(&image.id)).then_some(image)
        })
    }
}
