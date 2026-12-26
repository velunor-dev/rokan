//! The use of the desktop by AI, in the helper. The thread of the pipe works on one request at a time. Two parts of the
//! work have a thread of their own: the watch over the person's window (focus.rs) and the start of a program (open.rs).
//! The notice and what tells of a person at the computer (`presence`) belong to the thread of the tray. No notice,
//! nothing seen or done.
//!
//! The thread of the tray also ends the process, when somebody stops AI for example. It then calls `let_go`: the work
//! stops at its next step and what it held is released. WORKING is held while a request is worked on. `Unwanted` says
//! that nobody waits for the answer any more.
//!
//! Never used here: keyboard and mouse hooks, AttachThreadInput, desktops of our own, code put into other programs and
//! functions looked up while running. Virus scanners take these for the marks of a Trojan horse.

mod act;
mod clipboard;
mod elements;
mod focus;
pub(super) mod input;
pub(super) mod notice;
mod open;
mod post;
pub(super) mod presence;
mod shot;
mod windows;

use std::io;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ::windows::Win32::UI::Accessibility::{UIA_E_ELEMENTNOTAVAILABLE, UIA_E_ELEMENTNOTENABLED, UIA_E_TIMEOUT};
use rokan_collect::REPLY_LIMIT;
use rokan_collect::desktop::{Action, Area, DesktopUse, Method, Outcome, Picture, Reason, Rect, Status, UseReply, Windows};
use serde::{Deserialize, Serialize};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, LSFW_UNLOCK, LockSetForegroundWindow};

use super::desktop::lock_within;
use super::helper::input_is_here;
use super::picture::monitors;
use super::tray::Icon;
use crate::desk::memory::Memory;
use crate::desk::rows::contains;
use crate::wire::lock;
use elements::{Automation, Element};
use focus::Hands;
use notice::{Kind, Notice};
use windows::Top;

const LET_GO: Duration = Duration::from_secs(1);

static HALTED: AtomicBool = AtomicBool::new(false);
static WORKING: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize)]
pub(super) struct Ask<T> {
    pub real: bool,
    pub request: T,
}

type Unwanted<'a> = &'a dyn Fn() -> bool;

fn wanted(unwanted: Unwanted) -> Result<(), Fault> {
    if unwanted() { Err(Fault::BUSY) } else { Ok(()) }
}

pub(super) fn halted() -> bool {
    HALTED.load(Ordering::Acquire)
}

pub(super) fn let_go() {
    HALTED.store(true, Ordering::Release);
    let _work = lock_within(&WORKING, LET_GO, || false);
    let _ = input::cancel();
    unsafe { LockSetForegroundWindow(LSFW_UNLOCK) };
}

enum Fault {
    Refused(Box<Refusal>),
    Real,
    Unreachable,
    Word(&'static str),
}

struct Refusal {
    reason: Reason,
    app: Option<String>,
    seconds: Option<u32>,
    typed: Option<u32>,
    names: Vec<String>,
}

impl Fault {
    const BUSY: Self = Self::Word("busy");
    const INVALID: Self = Self::Word("invalid");
    const LARGE: Self = Self::Word("large");

    fn admin(top: &Top) -> Self {
        Self::refused(Reason::AdminWindow, |refusal| refusal.app = Some(top.app()))
    }

    fn person(seconds: u32) -> Self {
        Self::refused(Reason::PersonActive, |refusal| refusal.seconds = Some(seconds))
    }

    fn refused(reason: Reason, more: impl FnOnce(&mut Refusal)) -> Self {
        let mut refusal = Refusal {
            reason,
            app: None,
            seconds: None,
            typed: None,
            names: Vec::new(),
        };
        more(&mut refusal);
        Self::Refused(Box::new(refusal))
    }
}

impl From<Reason> for Fault {
    fn from(reason: Reason) -> Self {
        Self::refused(reason, |_| {})
    }
}

impl From<io::Error> for Fault {
    fn from(_: io::Error) -> Self {
        Self::BUSY
    }
}

impl From<::windows::core::Error> for Fault {
    fn from(error: ::windows::core::Error) -> Self {
        match error.code().0 as u32 {
            UIA_E_ELEMENTNOTAVAILABLE => Reason::StaleElement.into(),
            UIA_E_TIMEOUT => Reason::NotResponding.into(),
            UIA_E_ELEMENTNOTENABLED => Self::INVALID,
            _ => Self::BUSY,
        }
    }
}

struct Done {
    method: Option<Method>,
    app: Option<String>,
    role: Option<String>,
    result: Outcome,
}

impl Done {
    fn new(app: Option<String>, result: Outcome) -> Self {
        Self {
            method: None,
            app,
            role: None,
            result,
        }
    }
}

pub(super) struct Desk {
    icon: Icon,
    memory: Memory<Element>,
    automation: Option<Automation>,
    hands: Hands,
}

impl Desk {
    pub(super) fn new(icon: Icon) -> Self {
        Self {
            icon,
            memory: Memory::default(),
            automation: None,
            hands: Hands::new(icon),
        }
    }

    pub(super) fn answer(&mut self, ask: &Ask<DesktopUse>, unwanted: Unwanted) -> Vec<u8> {
        let _work = lock(&WORKING);
        let unwanted = || halted() || unwanted();
        let reply = match self.act(ask, &unwanted) {
            Ok(done) => UseReply::Done {
                method: done.method,
                app: done.app,
                role: done.role,
                result: done.result,
            },
            Err(Fault::Refused(refusal)) => UseReply::Refused {
                reason: refusal.reason,
                app: refusal.app,
                seconds: refusal.seconds,
                typed: refusal.typed,
                names: refusal.names,
            },
            Err(Fault::Real) => return b"needs real\n".into(),
            Err(Fault::Unreachable) => return b"unreachable\n".into(),
            Err(Fault::Word(word)) => return format!("error {word}\n").into(),
        };
        let reply = serde_json::to_vec(&reply).unwrap_or_default();
        if reply.len() > REPLY_LIMIT {
            return b"error large\n".into();
        }
        [format!("used {}\n", reply.len()).as_bytes(), &reply].concat()
    }

    fn act(&mut self, ask: &Ask<DesktopUse>, unwanted: Unwanted) -> Result<Done, Fault> {
        if !input_is_here() {
            return Err(Fault::Unreachable);
        }
        let request = &ask.request;
        if request.action == Action::Status {
            return Ok(Done::new(
                None,
                Outcome::Status(Status {
                    person_idle: presence::watched().idle(),
                    holder: None,
                    yours: false,
                    waiting: 0,
                }),
            ));
        }
        if request.action.operates() {
            return self.operate(ask, unwanted);
        }
        self.show(Notice {
            kind: Kind::Viewing,
            key: request.name.clone(),
            app: None,
        })?;
        self.look(&request.owner, &request.action, unwanted)
    }

    fn show(&self, notice: Notice) -> Result<(), Fault> {
        self.icon.shown();
        if self.icon.notice(&notice) {
            Ok(())
        } else {
            Err(Reason::HelperFailed.into())
        }
    }

    fn look(&mut self, owner: &str, action: &Action, unwanted: Unwanted) -> Result<Done, Fault> {
        match action {
            Action::Windows => Ok(Done::new(None, Outcome::Windows(self.windows(owner)?))),
            Action::Screenshot { area, max_side, elements } => match area {
                Area::Window { id } => self.picture(owner, id, *max_side, *elements, unwanted),
                area => {
                    let place = shot::place(area, &monitors().ok_or(Fault::BUSY)?).ok_or(Fault::INVALID)?;
                    let picture = shot::screen(place, *max_side)?;
                    self.windows(owner)?;
                    Ok(Done::new(None, Outcome::Picture(picture)))
                }
            },
            Action::Elements { window, web } => {
                let top = Top::find(window)?;
                let elements = self.read(owner, &top, *web, unwanted)?;
                Ok(Done::new(Some(top.app()), Outcome::Elements(elements)))
            }
            Action::Find { window, text, title } => {
                let found = self.find(window.as_deref(), text.as_deref(), title.as_deref(), unwanted)?;
                Ok(Done::new(
                    None,
                    Outcome::Found {
                        found: found == Some(true),
                        complete: found.is_some(),
                    },
                ))
            }
            _ => Err(Fault::INVALID),
        }
    }

    fn windows(&mut self, owner: &str) -> Result<Windows, Fault> {
        let front = unsafe { GetForegroundWindow() };
        let windows: Vec<_> = windows::listed().iter().map(|top| top.shown(front)).collect();
        let places = windows.iter().map(|window| (window.id.clone(), window.place));
        self.memory.of(owner).saw_all(places);
        Ok(Windows {
            windows,
            monitors: monitors().ok_or(Fault::BUSY)?,
        })
    }

    fn picture(&mut self, owner: &str, id: &str, side: u32, elements: bool, unwanted: Unwanted) -> Result<Done, Fault> {
        let top = Top::find(id)?;
        let elements = if elements { Some(self.read(owner, &top, false, unwanted)?) } else { None };
        let rows = elements.as_ref().map_or(&[][..], |elements| &elements.rows);
        let length = if rows.is_empty() {
            0
        } else {
            serde_json::to_vec(rows).map_or(0, |rows| rows.len())
        };
        let picture = shot::window(&top, side, rows, length)?;
        self.saw(owner, &top, picture.place);
        Ok(Done::new(Some(top.app()), Outcome::Picture(Picture { elements, ..picture })))
    }

    fn read(&mut self, owner: &str, top: &Top, web: bool, unwanted: Unwanted) -> Result<rokan_collect::desktop::Elements, Fault> {
        ready(top)?;
        let place = top.place();
        let (reading, elements, found) = self.automation()?.read(top, web, unwanted)?;
        self.memory.of(owner).read(reading, found);
        self.saw(owner, top, place);
        Ok(elements)
    }

    fn find(&mut self, window: Option<&str>, text: Option<&str>, title: Option<&str>, unwanted: Unwanted) -> Result<Option<bool>, Fault> {
        let top = window.map(Top::find);
        let title = title.map(str::to_lowercase);
        if let Some(title) = &title
            && !match &top {
                Some(top) => top.as_ref().is_ok_and(|top| contains(&top.title(), title)),
                None => windows::titled().iter().any(|top| contains(&top.title(), title)),
            }
        {
            return Ok(Some(false));
        }
        match (top, text) {
            (Some(Ok(top)), Some(text)) => {
                ready(&top)?;
                self.automation()?.has(&top, &text.to_lowercase(), unwanted)
            }
            (Some(top), _) => Ok(Some(top.is_ok())),
            (None, Some(_)) => Err(Fault::INVALID),
            (None, None) => title.map(|_| Some(true)).ok_or(Fault::INVALID),
        }
    }

    fn saw(&mut self, owner: &str, top: &Top, place: Rect) {
        self.memory.of(owner).saw(&top.id(), place);
    }

    fn automation(&mut self) -> Result<&Automation, Fault> {
        if self.automation.is_none() {
            self.automation = Some(Automation::open()?);
        }
        self.automation.as_ref().ok_or(Fault::BUSY)
    }
}

fn ready(top: &Top) -> Result<(), Fault> {
    if top.admin() {
        return Err(Fault::admin(top));
    }
    if top.minimized() {
        return Err(Reason::WindowMinimized.into());
    }
    if top.hung() {
        return Err(Reason::NotResponding.into());
    }
    Ok(())
}
