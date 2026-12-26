#[cfg(windows)]
mod registry;
#[cfg(windows)]
pub use registry::*;

fn same_dir(entry: &str, dir: &str) -> bool {
    let entry = entry.trim_end_matches('\\');
    let dir = dir.trim_end_matches('\\');
    entry.eq_ignore_ascii_case(dir) || (!(entry.is_ascii() && dir.is_ascii()) && entry.to_lowercase() == dir.to_lowercase())
}

pub fn path_with(current: &str, dir: &str) -> Option<String> {
    if current.split(';').any(|entry| same_dir(entry, dir)) {
        None
    } else if current.is_empty() {
        Some(dir.to_owned())
    } else {
        Some(format!("{current};{dir}"))
    }
}

pub fn path_without(current: &str, dir: &str) -> Option<String> {
    let mut removed = false;
    let entries = current
        .split(';')
        .filter(|entry| {
            let matched = same_dir(entry, dir);
            removed |= matched;
            !matched
        })
        .collect::<Vec<_>>();
    removed.then(|| entries.join(";"))
}
