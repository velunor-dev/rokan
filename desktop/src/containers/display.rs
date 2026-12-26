//! Mirrors ContainerConsole.swift and ContainerSheets.swift.
use super::*;
pub fn log_time(s: &str) -> Option<&str> {
    let time = s.get(..8)?;
    (time
        .bytes()
        .enumerate()
        .all(|(i, b)| if i == 2 || i == 5 { b == b':' } else { b.is_ascii_digit() })
        && s.len() > 8
        && s[8..].chars().all(char::is_whitespace))
    .then_some(time)
}
pub fn complete(l: &PullLayer) -> bool {
    matches!(l.status.as_str(), "Already exists" | "Pull complete")
}
pub fn fraction(l: &PullLayer) -> f64 {
    if complete(l) || matches!(l.status.as_str(), "Extracting" | "Verifying Checksum" | "Download complete") {
        return 1.;
    }
    l.total
        .filter(|n| *n > 0)
        .map_or(0., |n| (l.current.unwrap_or_default() as f64 / n as f64).min(1.))
}
pub fn layer(l: &PullLayer) -> String {
    use rokan_app::format::bytes;
    let mut text = match l.status.as_str() {
        "Already exists" => t("ui-container-layer-exists"),
        "Pull complete" => t("ui-container-layer-done"),
        "Downloading" => t("ui-container-layer-download"),
        "Download complete" => t("ui-container-layer-downloaded"),
        "Waiting" | "Pulling fs layer" => t("ui-container-layer-wait"),
        "Extracting" => t("ui-container-layer-extract"),
        "Verifying Checksum" => t("ui-container-layer-verify"),
        _ => l.status.clone(),
    };
    if let Some(n) = l.total {
        text.push_str(" · ");
        if l.status == "Downloading"
            && let Some(c) = l.current
        {
            text.push_str(&bytes(c));
            text.push_str(" / ")
        }
        text.push_str(&bytes(n))
    }
    text
}
