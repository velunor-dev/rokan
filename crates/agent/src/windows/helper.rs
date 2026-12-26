//! The process in the user's session that shows the icon and takes the pictures. It answers one request after another
//! on a private pipe, which has to belong to the system account:
//!   <monitor> <known>                    the request, `known` may be empty
//!   picture <id> <width> <height> <a> <b>  followed by a bytes with the list of monitors in JSON and b with the JPEG
//!   same | locked | busy
//!   use <length>                         followed by the request in JSON (desk::Ask)
//!   used <length>                        followed by the reply in JSON
//!   needs real | unreachable | error <word>
//!   cancel                               nobody wants the reply to `use` any more. It still gets one
//! The work and the window have a thread each, because an open menu holds up the window's. It ends itself after five
//! minutes without a request and whenever the pipe ends. No icon, no picture. Once the window's thread is about to end
//! the process nothing is answered any more, so that the service learns from the exit code what happened.
//!
//! While Windows asks for administrator rights or the screen is locked another desktop has the input, and this process
//! may not open it.

use std::fmt::Write as _;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::thread::{self, sleep};
use std::time::Duration;

use rokan_collect::BODY_LIMIT;
use rokan_collect::desktop::DesktopUse;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows_sys::Win32::Security::WinLocalSystemSid;
use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, DESKTOP_READOBJECTS, OpenInputDesktop};
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

use super::desk::notice::Notice;
use super::desk::{Ask, Desk, halted, input};
use super::pipe::Stream;
use super::tray::{Icon, Tray};
use super::{picture, release};

const IDLE: Duration = Duration::from_secs(300);
const REPLY_WAIT: Duration = Duration::from_secs(5);
const ASK_LIMIT: usize = BODY_LIMIT + 64;

pub(super) fn run(pipe: &str, orders: &[&str]) -> io::Result<()> {
    let mut stream = Stream::connect(pipe)?;
    if !stream.owner()?.is(WinLocalSystemSid) {
        return Err(ErrorKind::PermissionDenied.into());
    }
    stream.set_read_timeout(Some(IDLE))?;
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if orders.contains(&"recover") {
        input::recover();
    }
    if orders.contains(&"unlock") {
        input::unlock();
    }
    let tray = Tray::open(orders.contains(&"first"))?;
    let icon = tray.icon();
    if orders.contains(&"stopped") {
        icon.notice(&Notice::STOPPED);
    }
    thread::Builder::new().spawn(move || {
        let _ = serve(stream, icon);
        icon.close();
    })?;
    tray.run()
}

fn serve(stream: Stream, icon: Icon) -> io::Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
    let mut writer = stream.try_clone()?;
    writer.set_write_timeout(Some(REPLY_WAIT))?;
    let mut reader = BufReader::new(stream);
    let mut desk = Desk::new(icon);
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let line = line.trim_end_matches('\n');
        if line == "cancel" {
            continue;
        }
        let answer = match line.split_once(' ').ok_or(ErrorKind::InvalidData)? {
            ("use", length) => {
                let length = length.parse().ok().filter(|&length| length <= ASK_LIMIT).ok_or(ErrorKind::InvalidData)?;
                let mut ask = vec![0; length];
                reader.read_exact(&mut ask)?;
                let ask: Ask<DesktopUse> = serde_json::from_slice(&ask)?;
                desk.answer(&ask, &|| !reader.buffer().is_empty() || reader.get_ref().waiting())
            }
            (monitor, known) => reply(monitor.parse().map_err(|_| ErrorKind::InvalidData)?, known, icon),
        };
        if halted() {
            sleep(Duration::MAX);
        }
        writer.write_all(&answer)?;
        release();
    }
}

fn reply(monitor: u32, known: &str, icon: Icon) -> Vec<u8> {
    if !icon.shown() {
        return b"busy\n".into();
    }
    if !input_is_here() {
        return b"locked\n".into();
    }
    match picture::take(monitor, known) {
        Ok(Some(shot)) => {
            let mut head = format!("picture {} {} {}", shot.id, shot.width, shot.height);
            let _ = writeln!(head, " {} {}", shot.monitors.len(), shot.jpeg.len());
            [head.as_bytes(), &shot.monitors, &shot.jpeg].concat()
        }
        Ok(None) => b"same\n".into(),
        Err(_) => b"busy\n".into(),
    }
}

pub(super) fn input_is_here() -> bool {
    let desktop = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
    !desktop.is_null() && unsafe { CloseDesktop(desktop) } != 0
}
