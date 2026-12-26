// Resolve per-user locations through the shell, including redirected Start menus.
// Only wait on the exact installed image. The forwarding --quit process exits
// immediately, while the original may still be showing a confirmation dialog.
// An app quitting for maintenance may launch a pending update. It must not
// queue behind an uninstall, even across sessions of the same Windows user.
use crate::installation::{AUMID, COMMAND, PROTOCOL, folder, install_dir, local_data, optional, register_protocol};
use crate::{FILES, check_version, text};
use anyhow::{Result, ensure};
use std::{
    env,
    fmt::Debug,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
use windows::{
    Win32::{
        Foundation::{ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile,
                StructuredStorage::{PROPVARIANT, PVCHF_DEFAULT, PropVariantChangeType},
            },
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            Threading::{
                CreateMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
                ReleaseMutex, WaitForSingleObject,
            },
            Variant::VT_LPWSTR,
        },
        UI::Shell::{FOLDERID_Programs, IShellLinkW, PropertiesSystem::IPropertyStore, ShellLink},
    },
    core::{HSTRING, Interface, Owned, PWSTR},
};
use windows_registry::{CURRENT_USER, Key, Transaction};

pub const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Rokan";
pub const APP: &str = "rokan-desktop.exe";
const VERSION: &str = env!("ROKAN_VERSION");

pub struct SetupLock(Owned<HANDLE>);

impl SetupLock {
    pub fn current() -> Result<Self> {
        let sid = rokan_winsec::current_user()?.to_string_sid()?;
        Self::acquire(&format!(r"Global\Rokan.Setup.{sid}"))
    }

    pub fn acquire(name: &str) -> Result<Self> {
        unsafe {
            let mutex = Owned::new(CreateMutexW(None, false, &HSTRING::from(name))?);
            ensure!(matches!(WaitForSingleObject(*mutex, 0), WAIT_OBJECT_0 | WAIT_ABANDONED), text::messages().busy);
            Ok(Self(mutex))
        }
    }
}

impl Drop for SetupLock {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(*self.0);
        }
    }
}

pub struct Layout {
    pub dir: PathBuf,
    pub link: PathBuf,
}

pub fn log_update(result: &dyn Debug) {
    let _ = (|| -> Result<()> {
        let dir = local_data()?.join(r"Rokan\updates");
        fs::create_dir_all(&dir)?;
        let mut file = fs::OpenOptions::new().create(true).append(true).open(dir.join("setup.log"))?;
        writeln!(file, "{VERSION} {result:?}")?;
        Ok(())
    })();
}

pub fn wait_pid(pid: u32, timeout: u32) -> Result<()> {
    ensure!(pid != 0, "Invalid PID");
    unsafe {
        let process = match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            Ok(handle) => Owned::new(handle),
            Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        ensure!(WaitForSingleObject(*process, timeout) == WAIT_OBJECT_0, "Failed waiting for PID {pid}");
    }
    Ok(())
}

impl Layout {
    pub fn current() -> Result<Self> {
        Ok(Self::new(&local_data()?, &folder(&FOLDERID_Programs)?))
    }

    pub fn new(local: &Path, programs: &Path) -> Self {
        Self {
            dir: install_dir(local),
            link: programs.join("Rokan.lnk"),
        }
    }

    fn running(&self) -> Result<Option<Owned<HANDLE>>> {
        let app = self.dir.join(APP);
        let expected = app.to_string_lossy();
        unsafe {
            let snapshot = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            Process32FirstW(*snapshot, &mut entry)?;
            let mut path = [0u16; 32768];
            loop {
                let mut len = path.len() as u32;
                if entry.szExeFile.iter().copied().take_while(|&c| c != 0).eq(APP.encode_utf16())
                    && let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, entry.th32ProcessID)
                {
                    let process = Owned::new(handle);
                    if QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len).is_ok()
                        && String::from_utf16_lossy(&path[..len as usize]).eq_ignore_ascii_case(&expected)
                    {
                        return Ok(Some(process));
                    }
                }
                if let Err(e) = Process32NextW(*snapshot, &mut entry) {
                    if e.code() == ERROR_NO_MORE_FILES.to_hresult() {
                        return Ok(None);
                    }
                    return Err(e.into());
                }
            }
        }
    }

    pub fn quit(&self) -> Result<()> {
        if let Some(process) = self.running()? {
            Command::new(self.dir.join(APP)).arg(crate::launch::QUIT).current_dir(&self.dir).spawn()?;
            ensure!(unsafe { WaitForSingleObject(*process, 60_000) } == WAIT_OBJECT_0, text::messages().quit);
        }
        Ok(())
    }

    pub fn check_location(&self, root: &Key) -> Result<()> {
        let installed = root.open(UNINSTALL)?.get_string("InstallLocation")?;
        ensure!(installed.eq_ignore_ascii_case(&self.dir.to_string_lossy()), "Invalid install location");
        Ok(())
    }

    pub fn check_install(&self, root: &Key, update: bool) -> Result<()> {
        if update {
            self.check_location(root)?;
            ensure!(self.dir.join("setup.exe").is_file(), "Missing installed setup");
            ensure!(self.running()?.is_none(), text::messages().quit);
        }
        if let Some(installed) = optional(root.open(UNINSTALL).and_then(|k| k.get_string("DisplayVersion")))? {
            check_version(&installed, VERSION)?;
        }
        Ok(())
    }

    pub fn install(&self) -> Result<()> {
        let setup = fs::read(env::current_exe()?)?;
        crate::files::change(&self.dir, FILES, Some(&setup), |changes, total| {
            let parent = self.link.parent().unwrap();
            fs::create_dir_all(parent)?;
            let link = tempfile::Builder::new().suffix(".lnk").tempfile_in(parent)?.into_temp_path();
            self.shortcut(&link)?;
            changes.swap(&self.link, Some(link), None)?;
            self.register(CURRENT_USER, total)
        })
    }

    pub fn launch(&self) -> Result<()> {
        crate::app_command(&self.dir.join(APP)).spawn()?;
        Ok(())
    }

    pub fn register(&self, root: &Key, size: u64) -> Result<()> {
        let tx = Transaction::new()?;
        let mut keys = root.options();
        keys.read().write().create().transaction(&tx);
        let key = keys.open(UNINSTALL)?;
        key.set_string("DisplayName", "Rokan")?;
        key.set_string("Publisher", "Rokan")?;
        key.set_string("DisplayIcon", self.dir.join(APP).to_string_lossy())?;
        key.set_string("InstallLocation", self.dir.to_string_lossy())?;
        key.set_string("UninstallString", format!(r#""{}" --uninstall"#, self.dir.join("setup.exe").display()))?;
        key.set_u32("EstimatedSize", size.div_ceil(1024).try_into()?)?;
        key.set_u32("NoModify", 1)?;
        key.set_u32("NoRepair", 1)?;
        let protocol = keys.open(PROTOCOL)?;
        let command = protocol.options().write().create().transaction(&tx).open(COMMAND)?;
        register_protocol(&protocol, &command, &self.dir.join(APP))?;
        key.set_string("DisplayVersion", VERSION)?;
        tx.commit()?;
        Ok(())
    }

    fn shortcut(&self, path: &Path) -> Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let result = (|| -> Result<()> {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.SetPath(&HSTRING::from(self.dir.join(APP).as_path()))?;
                link.SetWorkingDirectory(&HSTRING::from(self.dir.as_path()))?;
                let properties = link.cast::<IPropertyStore>()?;
                let mut id = PROPVARIANT::default();
                PropVariantChangeType(&mut id, &PROPVARIANT::from(AUMID), PVCHF_DEFAULT, VT_LPWSTR)?;
                properties.SetValue(&PKEY_AppUserModel_ID, &id)?;
                properties.Commit()?;
                link.cast::<IPersistFile>()?.Save(&HSTRING::from(path), true)?;
                Ok(())
            })();
            CoUninitialize();
            result
        }
    }
}
