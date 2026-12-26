//! Starts a program by its path, by its name in the Start menu or else by the one the Run box knows, behind the other
//! windows.
//!
//! It has a thread of its own. The shell wants one with a single-threaded apartment, and the call does not return while
//! Windows asks for administrator rights, which nobody may be there to answer. That thread then stays until somebody
//! does, and the caller is told. Whoever gave up waiting says so in `given_up`, and then nothing is started any more.
//!
//! The strings of the call outlive it. What the shell allocates for a name is freed after it was copied. Every object
//! of the shell is gone before `with_shell` closes the apartment.

use std::path::Path;
use std::ptr::null;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use rokan_collect::desktop::Reason;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows::core::w;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE;

use super::{Fault, Unwanted, wanted};
use crate::desk::choose::{command, program};
use crate::windows::helper::input_is_here;
use crate::windows::wide;

const LOOK: Duration = Duration::from_millis(100);

pub(super) fn start(name: &str, arguments: &str, end: Instant, unwanted: Unwanted) -> Result<(), Fault> {
    let given_up = Arc::new(AtomicBool::new(false));
    let result = start_within(name, arguments, end, &given_up, unwanted);
    given_up.store(true, Ordering::Release);
    result
}

fn start_within(name: &str, arguments: &str, end: Instant, given_up: &Arc<AtomicBool>, unwanted: Unwanted) -> Result<(), Fault> {
    let (name, arguments) = (name.to_owned(), arguments.to_owned());
    let (sender, receiver) = channel();
    let given_up = given_up.clone();
    thread::Builder::new().spawn(move || {
        let _ = sender.send(with_shell(|| find_and_run(&name, &arguments, &given_up)));
    })?;
    loop {
        match receiver.recv_timeout(LOOK) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Disconnected) => return Err(Fault::BUSY),
            Err(RecvTimeoutError::Timeout) if !input_is_here() => return Err(Reason::AdminPrompt.into()),
            Err(RecvTimeoutError::Timeout) if Instant::now() >= end => return Err(Reason::NotResponding.into()),
            Err(RecvTimeoutError::Timeout) => wanted(unwanted)?,
        }
    }
}

fn with_shell(work: impl FnOnce() -> Result<(), Fault>) -> Result<(), Fault> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.ok()?;
    let result = work();
    unsafe { CoUninitialize() };
    result
}

fn find_and_run(name: &str, arguments: &str, given_up: &AtomicBool) -> Result<(), Fault> {
    if name.contains(['\\', '/']) || name.to_ascii_lowercase().ends_with(".exe") {
        return run(name, arguments, given_up);
    }
    let (names, ids): (Vec<String>, Vec<String>) = programs()?.into_iter().unzip();
    match program(&names, name) {
        Ok(at) => run(&format!(r"shell:AppsFolder\{}", ids[at]), arguments, given_up),
        Err(names) if names.is_empty() => match command(name) {
            Some(command) => run(&command, arguments, given_up),
            None => Err(Reason::NotFound.into()),
        },
        Err(names) => {
            let names = names.into_iter().map(Into::into).collect();
            Err(Fault::refused(Reason::NotFound, |refusal| refusal.names = names))
        }
    }
}

fn run(file: &str, arguments: &str, given_up: &AtomicBool) -> Result<(), Fault> {
    let folder = Path::new(file).parent().filter(|folder| folder.is_absolute());
    let folder = folder.map(|folder| wide(&folder.to_string_lossy()));
    let (file, arguments) = (wide(file), wide(arguments));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: file.as_ptr(),
        lpParameters: arguments.as_ptr(),
        lpDirectory: folder.as_ref().map_or(null(), |folder| folder.as_ptr()),
        nShow: SW_SHOWNOACTIVATE,
        ..unsafe { std::mem::zeroed() }
    };
    if given_up.load(Ordering::Acquire) {
        return Err(Fault::BUSY);
    }
    if unsafe { ShellExecuteExW(&mut info) } != 0 {
        return Ok(());
    }
    Err(match unsafe { GetLastError() } {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_NO_ASSOCIATION => Reason::NotFound.into(),
        ERROR_CANCELLED | ERROR_ELEVATION_REQUIRED => Reason::AdminPrompt.into(),
        _ => Fault::BUSY,
    })
}

fn programs() -> windows::core::Result<Vec<(String, String)>> {
    let mut programs = Vec::new();
    unsafe {
        let folder: IShellItem = SHCreateItemFromParsingName(w!("shell:AppsFolder"), None::<&IBindCtx>)?;
        let items: IEnumShellItems = folder.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems)?;
        loop {
            let mut next = [None];
            items.Next(&mut next, None)?;
            let [Some(item)] = next else { return Ok(programs) };
            let text = |form: SIGDN| {
                let name = item.GetDisplayName(form)?;
                let text = name.to_string().unwrap_or_default();
                CoTaskMemFree(Some(name.0.cast()));
                windows::core::Result::Ok(text)
            };
            if let (Ok(name), Ok(id)) = (text(SIGDN_NORMALDISPLAY), text(SIGDN_PARENTRELATIVEPARSING)) {
                programs.push((name, id));
            }
        }
    }
}

#[cfg(test)]
#[test]
fn what_was_given_up_is_not_started() {
    let run = |given_up| run(r"C:\rokan-test\none.exe", "", &AtomicBool::new(given_up));
    assert!(matches!(run(true), Err(Fault::Word("busy"))));
    assert!(matches!(run(false), Err(Fault::Refused(refusal)) if refusal.reason == Reason::NotFound));
}
