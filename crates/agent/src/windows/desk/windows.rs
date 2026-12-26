//! The windows of the desktop. A window's id has its handle and its process, because Windows uses handles again.
//!
//! Listed are the ones with a title that can be seen, the taskbars and the desktop, without the helper's own. The one
//! in front comes first, before those that stay on top of it. The place of a listed window leaves out the invisible
//! border Windows adds for dragging. A window belongs to an administrator when its process has more than medium
//! integrity, or does not let this one look. Input sent to it would be dropped silently. The frame around a store app
//! belongs to Windows, and the window in it to the app.
//!
//! A menu or a dropped list has no owner Windows would tell. It belongs to the window whose menu its thread shows, or
//! whose control has that thread's keyboard. One that cannot be told belongs to nobody.
//!
//! The lists are filled during the calls that get their address. Handles of windows are only passed back to Windows,
//! which checks them. The version block of a file outlives what is read from it.

use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::ptr::null_mut;

use rokan_collect::desktop::{Rect, Window, WindowState};
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows_sys::Win32::System::SystemServices::SECURITY_MANDATORY_MEDIUM_RID;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::Fault;
use crate::desk::rows::cut;
use crate::windows::pipe::owned;
use crate::windows::wide;

const NOWHERE: RECT = RECT {
    left: 0,
    top: 0,
    right: 0,
    bottom: 0,
};
const LIMIT: usize = 200;
const TITLE: usize = 200;
const TASKBARS: [&str; 2] = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"];
const FRAME: &str = "ApplicationFrameWindow";
const CORE: &str = "Windows.UI.Core.CoreWindow";

pub(super) struct Top {
    pub handle: HWND,
    pub process: u32,
    pub class: String,
}

impl Top {
    pub(super) fn new(handle: HWND) -> Self {
        Self {
            handle,
            process: process(handle),
            class: class(handle),
        }
    }

    pub(super) fn find(id: &str) -> Result<Self, Fault> {
        let found = id.split_once('-').and_then(|(handle, process)| {
            let handle = usize::from_str_radix(handle, 16).ok()? as HWND;
            let top = Self::new(handle);
            let there = unsafe { IsWindowVisible(handle) != 0 && GetAncestor(handle, GA_ROOT) == handle };
            (there && u32::from_str_radix(process, 16) == Ok(top.process)).then_some(top)
        });
        found.ok_or(rokan_collect::desktop::Reason::WindowGone.into())
    }

    pub(super) fn id(&self) -> String {
        format!("{:x}-{:x}", self.handle as usize, self.process)
    }

    pub(super) fn title(&self) -> String {
        if TASKBARS.contains(&self.class.as_str()) {
            return "Taskbar".into();
        }
        if self.handle == unsafe { GetShellWindow() } {
            return "Desktop".into();
        }
        let mut text = [0; 1024];
        let length = unsafe { InternalGetWindowText(self.handle, text.as_mut_ptr(), text.len() as i32) };
        String::from_utf16_lossy(&text[..length.max(0) as usize])
    }

    pub(super) fn place(&self) -> Rect {
        let mut frame = NOWHERE;
        let length = size_of::<RECT>() as u32;
        let known = unsafe { DwmGetWindowAttribute(self.handle, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&raw mut frame).cast(), length) };
        if known == 0 { rect(frame) } else { self.whole() }
    }

    pub(super) fn whole(&self) -> Rect {
        let mut whole = NOWHERE;
        unsafe { GetWindowRect(self.handle, &mut whole) };
        rect(whole)
    }

    pub(super) fn minimized(&self) -> bool {
        unsafe { IsIconic(self.handle) != 0 }
    }

    pub(super) fn hung(&self) -> bool {
        unsafe { IsHungAppWindow(self.handle) != 0 }
    }

    pub(super) fn admin(&self) -> bool {
        elevated(self.process)
    }

    fn program(&self) -> u32 {
        if self.class != FRAME {
            return self.process;
        }
        let inner = unsafe { FindWindowExW(self.handle, null_mut(), wide(CORE).as_ptr(), null_mut()) };
        if inner.is_null() { self.process } else { process(inner) }
    }

    pub(super) fn app(&self) -> String {
        let path = path(self.program()).unwrap_or_default();
        file_name(&path).to_lowercase()
    }

    pub(super) fn app_name(&self) -> String {
        let path = path(self.program()).unwrap_or_default();
        description(&path).unwrap_or_else(|| {
            let name = file_name(&path);
            name.strip_suffix(".exe").or(name.strip_suffix(".EXE")).unwrap_or(name).into()
        })
    }

    pub(super) fn shown(&self, front: HWND) -> Window {
        Window {
            id: self.id(),
            title: cut(&self.title(), TITLE),
            app: self.app(),
            place: self.place(),
            state: match (self.minimized(), unsafe { IsZoomed(self.handle) } != 0) {
                (true, _) => WindowState::Minimized,
                (_, true) => WindowState::Maximized,
                _ => WindowState::Normal,
            },
            front: self.handle == front,
            admin: self.admin(),
        }
    }
}

pub(super) fn all() -> Vec<Top> {
    let mut handles: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(add), (&raw mut handles) as LPARAM) };
    let own = std::process::id();
    handles
        .into_iter()
        .filter(|&handle| unsafe { IsWindowVisible(handle) } != 0 && !cloaked(handle))
        .map(Top::new)
        .filter(|top| top.process != own)
        .collect()
}

pub(super) fn titled() -> Vec<Top> {
    all().into_iter().filter(|top| !top.title().trim().is_empty()).collect()
}

pub(super) fn listed() -> Vec<Top> {
    let front = unsafe { GetForegroundWindow() };
    let mut tops = titled();
    tops.sort_by_key(|top| top.handle != front);
    tops.truncate(LIMIT);
    tops
}

pub(super) fn popups(of: &Top) -> Vec<Top> {
    all()
        .into_iter()
        .filter(|top| top.process == of.process && top.handle != of.handle && top.title().is_empty())
        .filter(|top| part_of(top.handle, of))
        .collect()
}

pub(super) fn part_of(window: HWND, top: &Top) -> bool {
    let inside = |window| window == top.handle || owned_by(window, top.handle);
    inside(window)
        || opener(window).is_some_and(|opener| {
            let root = unsafe { GetAncestor(opener, GA_ROOT) };
            !root.is_null() && inside(root)
        })
}

fn opener(window: HWND) -> Option<HWND> {
    let menu = match class(window).as_str() {
        "#32768" => true,
        "ComboLBox" => false,
        _ => return None,
    };
    threads(window).map(|info| if menu { info.hwndMenuOwner } else { info.hwndFocus })
}

pub(super) fn threads(window: HWND) -> Option<GUITHREADINFO> {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    let told = unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(window, null_mut()), &mut info) };
    (told != 0).then_some(info)
}

pub(super) fn at((x, y): (i32, i32)) -> (HWND, HWND) {
    let window = unsafe { WindowFromPoint(POINT { x, y }) };
    (window, unsafe { GetAncestor(window, GA_ROOT) })
}

fn owned_by(mut window: HWND, owner: HWND) -> bool {
    while !window.is_null() {
        window = unsafe { GetWindow(window, GW_OWNER) };
        if window == owner {
            return true;
        }
    }
    false
}

unsafe extern "system" fn add(window: HWND, list: LPARAM) -> i32 {
    unsafe { (*(list as *mut Vec<HWND>)).push(window) };
    1
}

fn cloaked(window: HWND) -> bool {
    let mut cloaked = 0u32;
    let told = unsafe { DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), size_of::<u32>() as u32) };
    told == 0 && cloaked != 0
}

pub(super) fn process(window: HWND) -> u32 {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(window, &mut process) };
    process
}

pub(super) fn class(window: HWND) -> String {
    let mut text = [0; 257];
    let length = unsafe { GetClassNameW(window, text.as_mut_ptr(), text.len() as i32) };
    String::from_utf16_lossy(&text[..length.max(0) as usize])
}

pub(super) fn rect(area: RECT) -> Rect {
    Rect {
        x: area.left,
        y: area.top,
        width: area.right.saturating_sub(area.left).max(0) as u32,
        height: area.bottom.saturating_sub(area.top).max(0) as u32,
    }
}

pub(super) fn elevated(process: u32) -> bool {
    integrity(process).is_none_or(|level| level > SECURITY_MANDATORY_MEDIUM_RID as u32)
}

fn integrity(process: u32) -> Option<u32> {
    let process = look_at(process)?;
    let mut token = null_mut();
    let mut label = [0u64; 8];
    let mut length = 0;
    unsafe {
        if OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let token = owned(token).ok()?;
        let size = size_of_val(&label) as u32;
        if GetTokenInformation(token.as_raw_handle(), TokenIntegrityLevel, label.as_mut_ptr().cast(), size, &mut length) == 0 {
            return None;
        }
        let sid = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        Some(*GetSidSubAuthority(sid, u32::from(*GetSidSubAuthorityCount(sid)) - 1))
    }
}

fn look_at(process: u32) -> Option<OwnedHandle> {
    owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process) }).ok()
}

fn path(process: u32) -> Option<String> {
    let process = look_at(process)?;
    let mut text = vec![0; 32 << 10];
    let mut length = text.len() as u32;
    let told = unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), PROCESS_NAME_WIN32, text.as_mut_ptr(), &mut length) };
    (told != 0).then(|| String::from_utf16_lossy(&text[..length as usize]))
}

fn file_name(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

fn description(path: &str) -> Option<String> {
    let path = wide(path);
    let mut unused = 0;
    unsafe {
        let length = GetFileVersionInfoSizeW(path.as_ptr(), &mut unused);
        let mut block = vec![0u32; (length as usize).div_ceil(4)];
        if length == 0 || GetFileVersionInfoW(path.as_ptr(), 0, length, block.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let ask = |name: &str| {
            let (mut found, mut size) = (null_mut(), 0);
            let told = VerQueryValueW(block.as_ptr().cast(), wide(name).as_ptr(), &mut found, &mut size);
            (told != 0 && size != 0).then_some((found.cast_const().cast::<u16>(), size as usize))
        };
        let (language, size) = ask(r"\VarFileInfo\Translation")?;
        if size < 4 {
            return None;
        }
        let (language, page) = (*language, *language.add(1));
        let (text, length) = ask(&format!(r"\StringFileInfo\{language:04x}{page:04x}\FileDescription"))?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.into())
    }
}

#[cfg(test)]
mod tests {
    use std::ptr::null;
    use std::sync::mpsc::channel;
    use std::thread;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::UI::Controls::{COMBOBOXINFO, GetComboBoxInfo};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows_sys::core::w;

    use super::*;

    fn window(class: *const u16, style: u32, parent: HWND) -> HWND {
        let window = unsafe { CreateWindowExW(0, class, null(), style, 0, 0, 200, 200, parent, null_mut(), null_mut(), null()) };
        assert!(!window.is_null());
        window
    }

    #[test]
    fn a_dropped_list_belongs_to_its_window() {
        let [one, other] = [(); 2].map(|()| {
            let top = window(w!("STATIC"), WS_POPUP | WS_VISIBLE, null_mut());
            let list = window(w!("COMBOBOX"), WS_CHILD | WS_VISIBLE | CBS_DROPDOWNLIST as u32, top);
            (Top::new(top), list)
        });
        let mut info = COMBOBOXINFO {
            cbSize: size_of::<COMBOBOXINFO>() as u32,
            ..unsafe { std::mem::zeroed() }
        };
        unsafe {
            assert_ne!(GetComboBoxInfo(other.1, &mut info), 0);
            SetFocus(other.1);
            SendMessageW(other.1, CB_SHOWDROPDOWN, 1, 0);
        }
        assert_eq!(class(info.hwndList), "ComboLBox");
        assert!(part_of(info.hwndList, &other.0));
        assert!(!part_of(info.hwndList, &one.0));
        unsafe {
            SetFocus(null_mut());
            assert!(!part_of(info.hwndList, &other.0));
            DestroyWindow(one.0.handle);
            DestroyWindow(other.0.handle);
        }
    }

    #[test]
    #[ignore = "a menu opens only in the session of somebody signed in, not over SSH"]
    fn an_open_menu_belongs_to_its_window() {
        let (sender, receiver) = channel();
        let shows = thread::spawn(move || {
            let [one, other] = [(); 2].map(|()| window(w!("STATIC"), WS_POPUP | WS_VISIBLE, null_mut()));
            sender.send((one as usize, other as usize)).unwrap();
            unsafe {
                let menu = CreatePopupMenu();
                AppendMenuW(menu, MF_STRING, 1, w!("test"));
                TrackPopupMenu(menu, TPM_LEFTALIGN, 0, 0, 0, other, null());
                DestroyMenu(menu);
                DestroyWindow(one);
                DestroyWindow(other);
            }
        });
        let (one, other) = receiver.recv().unwrap();
        let (one, other) = (Top::new(one as HWND), Top::new(other as HWND));
        let end = Instant::now() + Duration::from_secs(5);
        let mut menu: HWND = null_mut();
        while menu.is_null() && Instant::now() < end {
            thread::sleep(Duration::from_millis(20));
            let mut next = null_mut();
            loop {
                next = unsafe { FindWindowExW(null_mut(), next, w!("#32768"), null()) };
                if next.is_null() || process(next) == std::process::id() && unsafe { IsWindowVisible(next) } != 0 {
                    break;
                }
            }
            menu = next;
        }
        let told = (part_of(menu, &other), part_of(menu, &one));
        while !shows.is_finished() {
            unsafe { PostMessageW(other.handle, WM_CANCELMODE, 0, 0) };
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!menu.is_null());
        assert_eq!(told, (true, false));
    }
}
