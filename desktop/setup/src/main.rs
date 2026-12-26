// Set the dynamic DLL search policy before doing any setup work. The linker
// restricts static imports separately because installers run from Downloads.
// Rokan has quit before an update starts and nobody sees an error of it, so
// Rokan is opened again whether the update worked or not, and setup.log says
// what happened. While another setup runs, that one decides about Rokan.
#![windows_subsystem = "windows"]

#[cfg(any(windows, test))]
mod files;
#[cfg(windows)]
mod install;
#[cfg(windows)]
#[path = "../../src/os/installation.rs"]
mod installation;
#[cfg(windows)]
#[path = "../../src/launch.rs"]
mod launch;
#[cfg(windows)]
mod text;
#[cfg(windows)]
mod uninstall;

#[cfg(windows)]
use anyhow::ensure;
#[cfg(windows)]
use install::*;
#[cfg(any(windows, test))]
use {anyhow::Result, std::path::Path};

#[cfg(any(windows, test))]
fn check_version(installed: &str, package: &str) -> Result<()> {
    let parse = |v: &str| v.parse::<rokan_update::Version>().map_err(|_| anyhow::anyhow!("Invalid version: {v}"));
    if parse(installed)? > parse(package)? {
        #[cfg(windows)]
        anyhow::bail!(text::messages().newer);
        #[cfg(not(windows))]
        anyhow::bail!("downgrade");
    }
    Ok(())
}

#[cfg(any(windows, test))]
const FILES: &[(&str, &[u8], usize)] = include!(concat!(env!("OUT_DIR"), "/files.rs"));

#[cfg(any(windows, test))]
fn app_command(app: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(app);
    command.current_dir(app.parent().unwrap());
    #[cfg(feature = "e2e")]
    if std::env::var_os("ROKAN_UPDATE_TEST_RECORD").is_some() {
        command.args(["--mock", "welcome-empty"]);
    }
    command
}

#[cfg(windows)]
fn run(args: &[String]) -> Result<()> {
    ensure!(!FILES.is_empty(), "built without payload");
    if args == ["--uninstall"] {
        return uninstall::detach();
    }
    if let [update, wait, pid, rest @ ..] = args
        && update == launch::UPDATE
        && wait == launch::WAIT
        && (rest.is_empty() || rest == [launch::RELAUNCH])
    {
        return self::update(pid.parse()?, !rest.is_empty());
    }
    let _lock = SetupLock::current()?;
    match args {
        [flag, pid] if flag == "--remove" => {
            wait_pid(pid.parse()?, 30_000)?;
            uninstall::remove()
        }
        [] => {
            let layout = Layout::current()?;
            layout.check_install(windows_registry::CURRENT_USER, false)?;
            layout.quit()?;
            layout.install()?;
            layout.launch()
        }
        _ => anyhow::bail!("Invalid arguments"),
    }
}

#[cfg(windows)]
fn update(pid: u32, relaunch: bool) -> Result<()> {
    let _lock = SetupLock::current().inspect_err(|error| log_update(error))?;
    let layout = Layout::current()?;
    let result = wait_pid(pid, 30_000)
        .and_then(|()| layout.check_install(windows_registry::CURRENT_USER, true))
        .and_then(|()| layout.install());
    log_update(&result);
    result.and(if relaunch { layout.launch() } else { Ok(()) })
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    use windows::{
        Win32::{
            System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories},
            UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW},
        },
        core::HSTRING,
    };
    let policy = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = policy.map_err(anyhow::Error::from).and_then(|_| run(&args));
    if let Err(e) = &result
        && !args.first().is_some_and(|arg| arg == launch::UPDATE)
    {
        unsafe { MessageBoxW(None, &HSTRING::from(format!("{e:#}")), &HSTRING::from(text::messages().failed), MB_ICONERROR) };
    }
    if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("windows only");
    std::process::ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::extract;
    use std::fs;

    #[test]
    fn setup_mock_requires_e2e_feature() {
        if std::env::var_os("ROKAN_UPDATE_TEST_RECORD").is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tests::setup_mock_requires_e2e_feature"])
                .env("ROKAN_UPDATE_TEST_RECORD", "fixture")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let command = app_command(Path::new("rokan-desktop.exe"));
        let args: Vec<_> = command.get_args().collect();
        if cfg!(feature = "e2e") {
            assert_eq!(args, ["--mock", "welcome-empty"]);
        } else {
            assert!(args.is_empty());
        }
    }

    #[test]
    fn refuses_downgrade() {
        for (installed, allowed) in [("0.0.9", true), ("0.0.10", true), ("0.0.11", false), ("invalid", false)] {
            assert_eq!(check_version(installed, "0.0.10").is_ok(), allowed);
        }
    }

    #[test]
    fn payload_roundtrip() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        if let Some(payload) = option_env!("ROKAN_SETUP_PAYLOAD") {
            assert_eq!(FILES.len(), 8);
            fs::create_dir(dir.path().join("agents"))?;
            for &(name, packed, size) in FILES {
                let output = dir.path().join(name);
                extract(&output, packed, size)?.persist(&output)?;
                assert_eq!(fs::read(output)?, fs::read(Path::new(payload).join(name))?);
            }
        } else {
            assert!(FILES.is_empty());
        }
        let exe = dir.path().join("test.exe");
        let raw = b"test\0payload";
        let packed = files::tests::pack(raw);
        extract(&exe, &packed, raw.len())?.persist(&exe)?;
        assert_eq!(fs::read(&exe)?, raw);
        assert!(extract(&exe, &packed, raw.len() - 1).is_err());
        assert!(extract(&exe, &packed[1..], raw.len()).is_err());
        assert_eq!(fs::read(&exe)?, raw);
        Ok(())
    }

    #[cfg(windows)]
    pub(crate) mod windows_tests {
        use super::*;
        use crate::installation::{COMMAND, PROTOCOL};
        use anyhow::Result;
        use std::{os::windows::fs::OpenOptionsExt, process::Command};
        use windows_registry::{CURRENT_USER, Key};

        pub(crate) fn fixture(test: impl FnOnce(&Key, &Layout) -> Result<()>) -> Result<()> {
            let dir = tempfile::tempdir()?;
            let path = format!(r"Software\{}", dir.path().file_name().unwrap().to_string_lossy());
            let root = CURRENT_USER.create(&path)?;
            let result = test(&root, &Layout::new(dir.path(), dir.path()));
            drop(root);
            CURRENT_USER.remove_tree(path)?;
            result
        }

        #[test]
        fn install_plan_targets_only_allowed_locations() -> Result<()> {
            fixture(|root, layout| {
                let base = layout.link.parent().unwrap();
                assert_eq!(layout.dir, base.join(r"Programs\Rokan"));
                assert_eq!(layout.link, base.join("Rokan.lnk"));
                layout.register(root, 1024)?;
                let key = root.open(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Rokan")?;
                assert_eq!(key.get_string("InstallLocation")?, layout.dir.to_string_lossy());
                assert_eq!(
                    key.get_string("UninstallString")?,
                    format!(r#""{}\setup.exe" --uninstall"#, layout.dir.display())
                );
                assert_eq!(key.get_u32("EstimatedSize")?, 1);
                assert_eq!(
                    root.open(r"Software\Classes\rokan\shell\open\command")?.get_string("")?,
                    format!(r#""{}\rokan-desktop.exe" "%1""#, layout.dir.display())
                );
                assert!(root.open(r"Software\Microsoft\Windows\CurrentVersion\Run").is_err());
                Ok(())
            })
        }

        #[test]
        fn uninstall_removes_only_own_protocol_command() -> Result<()> {
            fixture(|root, layout| {
                let other = r#""C:\Other\rokan-desktop.exe" "%1""#;
                for ours in [false, true] {
                    layout.register(root, 1)?;
                    if !ours {
                        root.create(PROTOCOL)?.create(COMMAND)?.set_string("", other)?;
                    }
                    let run = root.create(r"Software\Microsoft\Windows\CurrentVersion\Run")?;
                    run.set_string("Rokan", "startup")?;
                    run.set_string("Other", "keep")?;
                    layout.unregister(root)?;
                    assert!(run.get_string("Rokan").is_err());
                    assert_eq!(run.get_string("Other")?, "keep");
                    if ours {
                        assert!(root.open(PROTOCOL).is_err());
                    } else {
                        assert_eq!(root.open(PROTOCOL)?.open(COMMAND)?.get_string("")?, other);
                    }
                }
                Ok(())
            })
        }

        #[test]
        fn registration_error_preserves_previous_entry_and_shortcut() -> Result<()> {
            fixture(|root, layout| {
                let key = root.create(UNINSTALL)?;
                key.set_string("DisplayName", "previous")?;
                key.set_string("DisplayVersion", "0.0.1")?;
                fs::write(&layout.link, "old")?;
                let result = files::change(&layout.dir, &[], Some(b"new"), |changes, _| {
                    let link = tempfile::NamedTempFile::new_in(layout.link.parent().unwrap())?.into_temp_path();
                    changes.swap(&layout.link, Some(link), None)?;
                    layout.register(root, u64::MAX)
                });
                assert!(result.is_err());
                assert_eq!(key.get_string("DisplayName")?, "previous");
                assert_eq!(key.get_string("DisplayVersion")?, "0.0.1");
                assert_eq!(fs::read(&layout.link)?, b"old");
                assert!(!layout.dir.join("setup.exe").exists());
                Ok(())
            })
        }

        fn competing_setup_exits(name: &str) {
            std::thread::scope(|scope| {
                scope.spawn(|| assert!(SetupLock::acquire(name).is_err())).join().unwrap();
            });
        }

        #[test]
        fn second_setup_waits_or_exits() -> Result<()> {
            let name = format!("Rokan.Test.{}", std::process::id());
            let guard = SetupLock::acquire(&name)?;
            competing_setup_exits(&name);
            drop(guard);
            SetupLock::acquire(&name)?;
            Ok(())
        }

        #[test]
        fn uninstall_while_ready_cannot_reinstall_after_quit() -> Result<()> {
            fixture(|root, layout| {
                files::change(&layout.dir, &[], Some(b"installed"), |_, size| layout.register(root, size))?;
                layout.check_install(root, true)?;
                let name = format!("Rokan.Test.Uninstall.{}", std::process::id());
                let uninstall = SetupLock::acquire(&name)?;
                competing_setup_exits(&name);
                files::change(&layout.dir, &[], None, |_, _| layout.unregister(root))?;
                drop(uninstall);
                let _late_update = SetupLock::acquire(&name)?;
                assert!(layout.check_install(root, true).is_err());
                assert!(!layout.dir.exists());
                Ok(())
            })
        }

        #[test]
        fn update_waits_for_pid_then_replaces_locked_exe_via_old() -> Result<()> {
            let dir = tempfile::tempdir()?;
            let exe = dir.path().join("setup.exe");
            fs::write(&exe, "old")?;
            let lock = fs::OpenOptions::new().read(true).share_mode(1 | 4).open(&exe)?;
            let mut child = Command::new(std::env::current_exe()?).args(["--exact", "no-tests"]).spawn()?;
            assert!(wait_pid(std::process::id(), 0).is_err());
            wait_pid(child.id(), 30000)?;
            assert!(child.try_wait()?.unwrap().success());
            files::change(dir.path(), &[], Some(b"new"), |_, _| Ok(()))?;
            drop(lock);
            assert_eq!(fs::read(&exe)?, b"new");
            assert_eq!(fs::read(exe.with_extension("exe.old"))?, b"old");
            files::change(dir.path(), &[], Some(b"repair"), |_, _| Ok(()))?;
            assert!(!exe.with_extension("exe.old").exists());
            Ok(())
        }
    }
}
