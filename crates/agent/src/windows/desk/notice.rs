//! The strip at the top of every monitor that says which key looks at the desktop or operates it, with a button to
//! stop it. No strip, nothing seen or done. A notice without an `app` is about the desktop itself.
//!
//! The strips belong to the thread of the tray's window, which gets everything as messages (tray.rs) and is told of a
//! press on the button with PRESSED. They never take the focus and stay out of pictures where Windows can do that, from
//! version 2004 on. Their title is the whole sentence and the button is a real one, for screen readers. While the
//! helper has the mouse do something where a strip is, that goes through it, since AI cannot see that there is one. At
//! all other times a person can press the button.
//!
//! They keep their windows when the sentence changes, so that a click on the button is not lost. A strip is never wider
//! than its monitor: the button keeps its place and the sentence is cut. The texts that are measured and drawn end with
//! a 0, which is not counted.
//!
//! Each strip's window keeps a pointer to its Strip, which lives until the window is destroyed. Only that thread uses
//! it, and the Cells hold no borrow while messages nest. Fonts and brushes are deleted after their last use.

use std::cell::{Cell, RefCell};
use std::io;
use std::ptr::{null, null_mut};
use std::rc::Rc;

use rokan_collect::desktop::{Monitor, Rect};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use super::windows::rect;
use crate::desk::geometry::crosses;
use crate::desk::rows::{cut, fitting};
use crate::windows::picture::monitors;
use crate::windows::text::Text;
use crate::windows::wide;

pub(in crate::windows) const PRESSED: u32 = WM_APP + 4;

const HEIGHT: i32 = 40;
const TOP: i32 = 12;
const CORNER: i32 = 8;
const LEFT: i32 = 16;
const RIGHT: i32 = 8;
const GAP: i32 = 8;
const ICON: i32 = 16;
const BUTTON: i32 = 24;
const BUTTON_CORNER: i32 = 6;
const LETTERS: i32 = 13;
const BUTTON_LETTERS: i32 = 12;
const NAME: usize = 40;
const BACK: COLORREF = 0x29_2727;
const PLAIN: COLORREF = 0xdc_dada;
const STRONG: COLORREF = 0xf4_f3f3;
const QUIET: COLORREF = 0xb8_b4b4;
const CONTROL: COLORREF = 0x36_3434;
const PUSHED: COLORREF = 0x43_4040;

pub(in crate::windows) type Way = ((i32, i32), (i32, i32));

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::windows) enum Kind {
    Viewing,
    Using,
    Paused,
    Stopped,
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::windows) struct Notice {
    pub kind: Kind,
    pub key: String,
    pub app: Option<String>,
}

impl Notice {
    pub(in crate::windows) const STOPPED: Self = Self {
        kind: Kind::Stopped,
        key: String::new(),
        app: None,
    };

    fn parts(&self, text: &Text) -> Vec<(String, bool)> {
        let sentence = match self.kind {
            Kind::Viewing => text.viewing,
            Kind::Using if self.app.is_none() => text.using_desktop,
            Kind::Using => text.using,
            Kind::Paused => text.paused,
            Kind::Stopped => text.stopped,
        };
        let Some((before, after)) = sentence.split_once("{key}") else {
            return vec![(sentence.into(), false)];
        };
        let after = after.replace("{app}", &cut(self.app.as_deref().unwrap_or_default(), NAME));
        let parts = [(before.into(), false), (cut(&self.key, NAME), true), (after, false)];
        parts.into_iter().filter(|(part, _)| !part.is_empty()).collect()
    }

    fn button(&self, text: &Text) -> &'static str {
        if self.kind == Kind::Stopped { text.allow } else { text.stop_now }
    }

    fn glyph(&self) -> u16 {
        match self.kind {
            Kind::Viewing => 0xe890,
            Kind::Using => 0xe8b0,
            Kind::Paused => 0xe769,
            Kind::Stopped => 0xe711,
        }
    }
}

struct Strip {
    window: Cell<HWND>,
    button: Cell<HWND>,
    owner: HWND,
    scale: i32,
    text: &'static Text,
    notice: RefCell<Notice>,
    parts: RefCell<Vec<(String, bool)>>,
}

pub(in crate::windows) struct Board {
    text: &'static Text,
    notice: RefCell<Option<Notice>>,
    strips: RefCell<Vec<Rc<Strip>>>,
}

impl Board {
    pub(in crate::windows) fn new(text: &'static Text) -> Self {
        let class = WNDCLASSW {
            lpfnWndProc: Some(handle),
            hInstance: unsafe { GetModuleHandleW(null()) },
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            lpszClassName: w!("RokanNotice"),
            ..unsafe { std::mem::zeroed() }
        };
        unsafe { RegisterClassW(&class) };
        Self {
            text,
            notice: RefCell::new(None),
            strips: RefCell::new(Vec::new()),
        }
    }

    pub(in crate::windows) fn kind(&self) -> Option<Kind> {
        self.notice.borrow().as_ref().map(|notice| notice.kind)
    }

    pub(in crate::windows) fn names(&self, key: &str) -> Option<Notice> {
        self.notice.borrow().clone().filter(|notice| notice.key == key)
    }

    pub(in crate::windows) fn show(&self, owner: HWND, notice: Notice) -> bool {
        let same = self.notice.replace(Some(notice.clone())).as_ref() == Some(&notice);
        if self.strips.borrow().is_empty() {
            return self.build(owner);
        }
        let strips = self.strips.borrow().clone();
        for (strip, monitor) in strips.iter().zip(monitors().unwrap_or_default()) {
            if !same {
                strip.notice.replace(notice.clone());
                strip.fit(&monitor);
            }
            strip.raise();
        }
        strips.first().is_some_and(|strip| strip.visible())
    }

    pub(in crate::windows) fn build(&self, owner: HWND) -> bool {
        let before = self.strips.take();
        let Some(notice) = self.notice.borrow().clone() else { return false };
        for monitor in monitors().unwrap_or_default() {
            if let Ok(strip) = Strip::open(owner, &monitor, self.text, notice.clone()) {
                strip.raise();
                self.strips.borrow_mut().push(strip);
            }
        }
        drop_all(before);
        self.strips.borrow().first().is_some_and(|strip| strip.visible())
    }

    pub(in crate::windows) fn hide(&self) {
        self.notice.take();
        drop_all(self.strips.take());
    }

    pub(in crate::windows) fn pass(&self, way: Option<Way>) -> bool {
        let mut any = false;
        for strip in self.strips.borrow().clone() {
            let through = way.is_some_and(|(from, to)| crosses(strip.place(), from, to));
            let style = STYLE | if through { WS_EX_TRANSPARENT } else { 0 };
            unsafe { SetWindowLongPtrW(strip.window.get(), GWL_EXSTYLE, style as isize) };
            any |= through;
        }
        any
    }
}

fn drop_all(strips: Vec<Rc<Strip>>) {
    for strip in strips {
        unsafe { DestroyWindow(strip.window.get()) };
    }
}

const STYLE: u32 = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;

impl Strip {
    fn open(owner: HWND, monitor: &Monitor, text: &'static Text, notice: Notice) -> io::Result<Rc<Self>> {
        let strip = Rc::new(Self {
            window: Cell::new(null_mut()),
            button: Cell::new(null_mut()),
            owner,
            scale: monitor.scale as i32,
            text,
            notice: RefCell::new(notice),
            parts: RefCell::default(),
        });
        unsafe {
            let module = GetModuleHandleW(null());
            let window = CreateWindowExW(
                STYLE,
                w!("RokanNotice"),
                null(),
                WS_POPUP | WS_CLIPCHILDREN,
                monitor.x,
                monitor.y,
                1,
                1,
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            if window.is_null() {
                return Err(io::Error::last_os_error());
            }
            strip.window.set(window);
            SetWindowLongPtrW(window, GWLP_USERDATA, Rc::into_raw(strip.clone()) as isize);
            SetLayeredWindowAttributes(window, 0, 255, LWA_ALPHA);
            SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
            let style = WS_CHILD | WS_VISIBLE | BS_OWNERDRAW as u32;
            strip
                .button
                .set(CreateWindowExW(0, w!("BUTTON"), null(), style, 0, 0, 1, 1, window, null_mut(), module, null()));
        }
        strip.fit(monitor);
        Ok(strip)
    }

    fn scaled(&self, length: i32) -> i32 {
        (length * self.scale + 50) / 100
    }

    fn place(&self) -> Rect {
        let mut place = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe { GetWindowRect(self.window.get(), &mut place) };
        rect(place)
    }

    fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.window.get()) != 0 }
    }

    fn raise(&self) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
        unsafe { SetWindowPos(self.window.get(), HWND_TOPMOST, 0, 0, 0, 0, flags) };
    }

    fn fit(&self, monitor: &Monitor) {
        let notice = self.notice.borrow().clone();
        let parts = notice.parts(self.text);
        let label = wide(notice.button(self.text));
        let sentence: String = parts.iter().map(|(part, _)| part.as_str()).collect();
        let px = |length| self.scaled(length);
        let window = self.window.get();
        unsafe {
            let context = GetDC(window);
            let width = |part: &str, strong| Font::text(px(LETTERS), strong).width(context, &wide(part));
            let button = Font::text(px(BUTTON_LETTERS), true).width(context, &label) + 2 * px(GAP);
            let around = px(LEFT) + px(ICON) + px(GAP) + 2 * px(GAP) + button + px(RIGHT);
            let parts = fitting(parts, monitor.width as i32 - around, width);
            let whole = around + parts.iter().map(|(part, strong)| width(part, *strong)).sum::<i32>();
            self.parts.replace(parts);
            ReleaseDC(window, context);
            let (x, y) = (monitor.x + (monitor.width as i32 - whole) / 2, monitor.y + px(TOP));
            SetWindowTextW(window, wide(&sentence).as_ptr());
            SetWindowTextW(self.button.get(), label.as_ptr());
            SetWindowPos(window, null_mut(), x, y, whole, px(HEIGHT), SWP_NOZORDER | SWP_NOACTIVATE);
            let place = (whole - px(RIGHT) - button, (px(HEIGHT) - px(BUTTON)) / 2);
            MoveWindow(self.button.get(), place.0, place.1, button, px(BUTTON), 1);
            let round = DWMWCP_ROUND;
            let size = size_of_val(&round) as u32;
            if DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&raw const round).cast(), size) != 0 {
                let corner = 2 * px(CORNER);
                SetWindowRgn(window, CreateRoundRectRgn(0, 0, whole + 1, px(HEIGHT) + 1, corner, corner), 1);
            }
            RedrawWindow(window, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
    }

    fn paint(&self) {
        let notice = self.notice.borrow().clone();
        let px = |length| self.scaled(length);
        unsafe {
            let mut paint: PAINTSTRUCT = std::mem::zeroed();
            let context = BeginPaint(self.window.get(), &mut paint);
            fill(context, &paint.rcPaint, BACK);
            SetBkMode(context, TRANSPARENT as i32);
            let icon = Font::new(w!("Segoe MDL2 Assets"), px(ICON), 400);
            icon.draw(context, px(LEFT), px(HEIGHT), QUIET, &[notice.glyph(), 0]);
            let mut x = px(LEFT) + px(ICON) + px(GAP);
            for (part, strong) in self.parts.borrow().clone() {
                let color = if strong { STRONG } else { PLAIN };
                x += Font::text(px(LETTERS), strong).draw(context, x, px(HEIGHT), color, &wide(&part));
            }
            EndPaint(self.window.get(), &paint);
        }
    }

    fn paint_button(&self, item: &DRAWITEMSTRUCT) {
        let (context, area) = (item.hDC, item.rcItem);
        let label = wide(self.notice.borrow().button(self.text));
        let corner = self.scaled(BUTTON_CORNER) * 2;
        unsafe {
            fill(context, &area, BACK);
            let brush = CreateSolidBrush(if item.itemState & ODS_SELECTED != 0 { PUSHED } else { CONTROL });
            let before = (SelectObject(context, brush), SelectObject(context, GetStockObject(NULL_PEN)));
            RoundRect(context, area.left, area.top, area.right + 1, area.bottom + 1, corner, corner);
            SelectObject(context, before.0);
            SelectObject(context, before.1);
            DeleteObject(brush);
            SetBkMode(context, TRANSPARENT as i32);
            Font::text(self.scaled(BUTTON_LETTERS), true).draw(context, self.scaled(GAP), area.bottom, STRONG, &label);
        }
    }
}

struct Font(HFONT);

impl Font {
    fn text(height: i32, strong: bool) -> Self {
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..unsafe { std::mem::zeroed() }
        };
        unsafe { SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, metrics.cbSize, (&raw mut metrics).cast(), 0) };
        Self::new(metrics.lfMessageFont.lfFaceName.as_ptr(), height, if strong { 600 } else { 400 })
    }

    fn new(face: *const u16, height: i32, weight: i32) -> Self {
        let (charset, precision, clip) = (DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32);
        Self(unsafe { CreateFontW(-height, 0, 0, 0, weight, 0, 0, 0, charset, precision, clip, CLEARTYPE_QUALITY as u32, 0, face) })
    }

    fn width(&self, context: HDC, text: &[u16]) -> i32 {
        self.size(context, text).cx
    }

    fn size(&self, context: HDC, text: &[u16]) -> SIZE {
        let mut size = SIZE { cx: 0, cy: 0 };
        unsafe {
            let before = SelectObject(context, self.0);
            GetTextExtentPoint32W(context, text.as_ptr(), text.len() as i32 - 1, &mut size);
            SelectObject(context, before);
        }
        size
    }

    fn draw(&self, context: HDC, x: i32, height: i32, color: COLORREF, text: &[u16]) -> i32 {
        let size = self.size(context, text);
        unsafe {
            let before = SelectObject(context, self.0);
            SetTextColor(context, color);
            TextOutW(context, x, (height - size.cy) / 2, text.as_ptr(), text.len() as i32 - 1);
            SelectObject(context, before);
        }
        size.cx
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.0) };
    }
}

fn fill(context: HDC, area: &RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(context, area, brush);
        DeleteObject(brush);
    }
}

unsafe extern "system" fn handle(window: HWND, message: u32, first: WPARAM, second: LPARAM) -> LRESULT {
    let kept = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const Strip;
    let Some(strip) = (unsafe { kept.as_ref() }) else {
        return unsafe { DefWindowProcW(window, message, first, second) };
    };
    match message {
        WM_PAINT => strip.paint(),
        WM_ERASEBKGND => return 1,
        WM_DRAWITEM => strip.paint_button(unsafe { &*(second as *const DRAWITEMSTRUCT) }),
        WM_COMMAND if (first >> 16) as u32 == BN_CLICKED => {
            let stopped = strip.notice.borrow().kind == Kind::Stopped;
            unsafe { PostMessageW(strip.owner, PRESSED, stopped.into(), 0) };
        }
        WM_DPICHANGED => {
            unsafe { PostMessageW(strip.owner, WM_DISPLAYCHANGE, 0, 0) };
        }
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_NCDESTROY => unsafe {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            drop(Rc::from_raw(kept));
        },
        _ => return unsafe { DefWindowProcW(window, message, first, second) },
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::text::text;

    #[test]
    fn notices_say_who_and_what() {
        let say = |kind, app: Option<&str>, language| {
            let notice = Notice {
                kind,
                key: "Claude {app}".into(),
                app: app.map(Into::into),
            };
            let text = text(language);
            let parts = notice.parts(text);
            let strong: Vec<&str> = parts.iter().filter(|(_, strong)| *strong).map(|(part, _)| part.as_str()).collect();
            assert_eq!(strong, if kind == Kind::Stopped { vec![] } else { vec!["Claude {app}"] });
            let sentence: String = parts.iter().map(|(part, _)| part.as_str()).collect();
            format!("{sentence} [{}]", notice.button(text))
        };
        for (kind, app, chinese, english) in [
            (
                Kind::Viewing,
                None,
                "Claude {app} 正在查看屏幕 [停止]",
                "Claude {app} is viewing the screen [Stop]",
            ),
            (
                Kind::Using,
                Some("Excel"),
                "Claude {app} 正在操作 Excel [停止]",
                "Claude {app} is using Excel [Stop]",
            ),
            (
                Kind::Using,
                None,
                "Claude {app} 正在操作此桌面 [停止]",
                "Claude {app} is using this desktop [Stop]",
            ),
            (
                Kind::Paused,
                None,
                "有人正在使用，已暂停 Claude {app} 的操作 [停止]",
                "Paused Claude {app} while someone is using this computer [Stop]",
            ),
            (
                Kind::Stopped,
                None,
                "已停止 AI 使用此桌面 [重新允许]",
                "AI can no longer use this desktop [Allow Again]",
            ),
        ] {
            assert_eq!(say(kind, app, 0x04), chinese);
            assert_eq!(say(kind, app, 0x09), english);
        }
        let long = Notice {
            kind: Kind::Viewing,
            key: "x".repeat(200),
            app: None,
        };
        assert_eq!(long.parts(text(0x09))[0].0.chars().count(), NAME + 1);
    }
}
