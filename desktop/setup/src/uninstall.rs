// Reboot deletion can be denied for an unelevated user. In that case a
// hidden System32 PowerShell waits for the copy and removes only that file.
// Neither the install path nor the cleanup target comes from command arguments.
use crate::install::{APP, Layout, UNINSTALL};
use crate::installation::{COMMAND, PROTOCOL, RUN, folder, optional, protocol_command, remove_run};
use anyhow::Result;
use std::{env, fs, os::windows::process::CommandExt, process::Command};
use windows::{
    Win32::{
        Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW},
        System::Threading::CREATE_NO_WINDOW,
        UI::Shell::FOLDERID_System,
    },
    core::HSTRING,
};
use windows_registry::{CURRENT_USER, Key};

pub fn detach() -> Result<()> {
    let mut copy = tempfile::Builder::new().prefix("rokan-").suffix(".exe").tempfile()?;
    std::io::copy(&mut fs::File::open(env::current_exe()?)?, &mut copy)?;
    let path = copy.into_temp_path();
    let child = Command::new(&path)
        .arg("--remove")
        .arg(std::process::id().to_string())
        .current_dir(env::temp_dir())
        .spawn()?;
    if unsafe { MoveFileExW(&HSTRING::from(&*path), None, MOVEFILE_DELAY_UNTIL_REBOOT) }.is_err() {
        let shell = folder(&FOLDERID_System)?.join(r"WindowsPowerShell\v1.0\powershell.exe");
        Command::new(shell)
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(format!(
                "Wait-Process -Id {} -ErrorAction SilentlyContinue; Remove-Item -LiteralPath $env:ROKAN_TEMP_SETUP",
                child.id()
            ))
            .env("ROKAN_TEMP_SETUP", &path)
            .current_dir(env::temp_dir())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()?;
    }
    Ok(())
}

pub fn remove() -> Result<()> {
    let layout = Layout::current()?;
    layout.check_location(CURRENT_USER)?;
    layout.quit()?;
    crate::files::change(&layout.dir, crate::FILES, None, |changes, _| {
        changes.swap(&layout.link, None, None)?;
        rokan_winsec::user_path::remove(&layout.dir)?;
        layout.unregister(CURRENT_USER)
    })
}

impl Layout {
    pub fn unregister(&self, root: &Key) -> Result<()> {
        let command = optional(root.open(PROTOCOL).and_then(|k| k.open(COMMAND)).and_then(|k| k.get_string("")))?;
        if command.is_some_and(|s| s.eq_ignore_ascii_case(&protocol_command(&self.dir.join(APP)).to_string_lossy())) {
            root.remove_tree(PROTOCOL)?;
        }
        remove_run(root, RUN)?;
        root.remove_tree(UNINSTALL)?;
        Ok(())
    }
}
