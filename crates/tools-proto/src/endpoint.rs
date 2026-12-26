pub fn pipe_name(development: bool, sid: &str) -> String {
    let prefix = if development { "rokan-dev" } else { "rokan" };
    format!(r"\\.\pipe\{prefix}-tools-{sid}")
}

#[cfg(windows)]
pub fn pipe_path(development: bool) -> std::io::Result<std::path::PathBuf> {
    if let Some(path) = std::env::var_os("ROKAN_SOCKET") {
        return Ok(path.into());
    }
    Ok(pipe_name(development, &rokan_winsec::current_user()?.to_string_sid()?).into())
}

#[test]
fn pipe_names_split_development() {
    for (development, prefix) in [(false, "rokan"), (true, "rokan-dev")] {
        assert_eq!(pipe_name(development, "S-1-5-21"), format!(r"\\.\pipe\{prefix}-tools-S-1-5-21"));
    }
}
