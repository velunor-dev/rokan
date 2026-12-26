//! The service's side of the desktop: who gets a picture or may use it, the helper that does the work, and the settings.
//!
//! One request is worked on at a time. The others wait for a moment, and one whose client has left by then does
//! nothing. The session is looked up again after the desktop was looked at, so that what a screen showed that was
//! locked or passed on meanwhile is not sent. USE_WAIT is for all answers to one request. A place in line lasts longer
//! than USE_TURN and the half second until the client asks again. When nobody wants an answer any more the helper is
//! told once to stop, and its answer is still waited for. Turning AI off ends every turn and stops what is under way in
//! the same way (`Until`).
//!
//! A helper is only known by the process id Windows gave when it was started. What it answers is not trusted: sizes,
//! numbers and the id have limits, and one that breaks them is ended. A thread waits for the end of each helper and
//! draws the consequence from its exit code before anyone learns of the end: 0 is a regular end, 10 is a user who
//! stopped the preview, 11 one who stopped AI, 12 one who allowed it again, and after anything else the next helper of
//! that session has to wait, longer each time. Helpers this service wants gone lose their pipe, which ends them with
//! their icon, and are ended if they stay. LEAVE_WAIT is more than a helper takes to let go of the keys.
//!
//! What AI does (`act`) passes the settings, then the queue (desk/turn.rs), then the helper. The helper says that it
//! needs the mouse before it does anything, so an operation can wait for that and be sent again. Once an operation is
//! sent with the mouse, or did not need it, it is never repeated, since part of it may be done. When a helper is lost
//! in the middle of one, the next one starts at once to undo what the lost one left: keys and buttons that are down when
//! it had the mouse (`recover`), or else only the lock on the window in front (`unlock`), since a key that is down is a
//! person's then. The queue and the reservations are here because helpers come and go. A restart of the service forgets
//! them.
//!
//! A helper that ended with 11 is followed by one that shows the stop and offers to allow it again (`stopped`).
//!
//! desktop.json holds the settings and the logon that was notified last. What could not be written is tried again with
//! every sample and when the service stops, since a stop has to outlast this process. Until then the file is empty when
//! the change was one that ends something. An empty file permits nothing and takes no more room on the disk. A change
//! that ends something takes effect even when it could not be saved, and one that would show or permit more does not. A
//! file that cannot be read turns the preview and the use by AI off, because it may have said so. Pictures, `known`,
//! `user`, `monitors` and all of `desktop.use` stay in memory and out of the log.
//!
//! The pipe has the service's name in it but not in front, where the helper would take it for the name of another agent.
//!
//! `unavailable` means Server Core, which has no desktop, and nothing else. A helper that cannot open the desktop that
//! has the input says so (`Unreachable`).

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use base64::prelude::{BASE64_STANDARD, Engine as _};
use rokan_collect::REPLY_LIMIT;
use rokan_collect::desktop::{Action, DesktopSettings, DesktopUse, Monitor, NoPicture, Outcome, PictureReply, Reason, Status, UseReply};
use rokan_winsec::Sid;
use serde::{Deserialize, Serialize};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, TerminateProcess, WaitForSingleObject};
use windows_sys::core::w;

use super::desk::Ask;
use super::install::{random, rename};
use super::pipe::{Event, Listener, Stream};
use super::session::{self, Session};
use super::{AI_ALLOWED, AI_STOPPED, Layout, STOPPED, picture};
use crate::desk::turn::{Now, Turn, Turns, Who};
use crate::wire::lock;
use crate::{log, now, remaining};

const START_WAIT: Duration = Duration::from_secs(5);
const ANSWER_WAIT: Duration = Duration::from_secs(5);
const USE_WAIT: Duration = Duration::from_secs(15);
const LEAVE_WAIT: Duration = Duration::from_secs(3);
const END_WAIT: Duration = Duration::from_secs(1);
const PICTURE_TURN: Duration = Duration::from_secs(5);
const USE_TURN: Duration = Duration::from_secs(2);
const TURN_LOOK: Duration = Duration::from_millis(20);
const CLIENT_LOOK: Duration = Duration::from_millis(200);
const PAUSES: [Duration; 3] = [Duration::from_secs(10), Duration::from_secs(60), Duration::from_secs(300)];
const PROVEN: Duration = Duration::from_secs(600);
const FAILED: u32 = 1;
const HEAD_LIMIT: u64 = 96;
const PICTURE_LIMIT: usize = 1 << 20;
const LIST_LIMIT: usize = 4 << 10;
const SIDE_LIMIT: u32 = 8192;
const MONITOR_LIMIT: u32 = 32_768;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Stored {
    preview: bool,
    stopped_at: Option<u64>,
    notified: Option<i64>,
    #[serde(default)]
    ai: bool,
    #[serde(default)]
    ai_stopped_at: Option<u64>,
}

const DEFAULT: Stored = Stored {
    preview: true,
    stopped_at: None,
    notified: None,
    ai: false,
    ai_stopped_at: None,
};

struct State {
    file: PathBuf,
    stored: Stored,
    saved: bool,
    logon: i64,
    failures: usize,
    pause: Option<Instant>,
    untold: bool,
}

impl State {
    fn open(file: PathBuf) -> Self {
        let read = match fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).map_err(io::Error::from),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(DEFAULT),
            Err(error) => Err(error),
        };
        let stored = read.unwrap_or_else(|error| {
            log(format_args!("rokan-agent: the desktop settings: {error}"));
            Stored { preview: false, ..DEFAULT }
        });
        Self {
            file,
            stored,
            saved: true,
            logon: 0,
            failures: 0,
            pause: None,
            untold: false,
        }
    }

    fn refusal(&self) -> Option<NoPicture> {
        if self.stored.stopped_at.is_some() {
            Some(NoPicture::Stopped)
        } else {
            (!self.stored.preview).then_some(NoPicture::Off)
        }
    }

    fn denial(&self) -> Option<Reason> {
        if self.stored.ai {
            self.stored.ai_stopped_at.map(|_| Reason::DesktopStopped)
        } else {
            Some(Reason::DesktopOff)
        }
    }

    fn save(&mut self) -> io::Result<()> {
        self.saved = false;
        let new = self.file.with_extension("new");
        let mut file = File::create(&new)?;
        file.write_all(&serde_json::to_vec(&self.stored)?)?;
        file.sync_all()?;
        drop(file);
        rename(&new, &self.file).map_err(|fault| io::Error::other(fault.word()))?;
        self.saved = true;
        Ok(())
    }

    fn change(&mut self, stored: Stored, more: bool) -> Result<DesktopSettings, &'static str> {
        let before = (self.stored, self.saved);
        self.stored = stored;
        if let Err(error) = self.save() {
            log(format_args!("rokan-agent: the desktop settings: {error}"));
            if more {
                (self.stored, self.saved) = before;
            } else {
                self.withhold();
            }
            return Err("busy");
        }
        Ok(self.settings())
    }

    fn set(&mut self, preview: bool) -> Result<DesktopSettings, &'static str> {
        let stopped_at = self.stored.stopped_at.filter(|_| !preview);
        self.change(
            Stored {
                preview,
                stopped_at,
                ..self.stored
            },
            preview,
        )
    }

    fn allow(&mut self, ai: bool) -> Result<DesktopSettings, &'static str> {
        let ai_stopped_at = self.stored.ai_stopped_at.filter(|_| !ai);
        self.change(
            Stored {
                ai,
                ai_stopped_at,
                ..self.stored
            },
            ai,
        )
    }

    fn withhold(&self) {
        if let Err(error) = File::create(&self.file) {
            log(format_args!("rokan-agent: the desktop settings still permit what was ended: {error}"));
        }
    }

    fn save_again(&mut self) {
        if !self.saved && self.save().is_ok() {
            log(format_args!("rokan-agent: the desktop settings are saved now"));
        }
    }

    fn settings(&self) -> DesktopSettings {
        DesktopSettings {
            preview: self.stored.preview,
            stopped_at: self.stored.stopped_at,
            ai: self.stored.ai,
            ai_stopped_at: self.stored.ai_stopped_at,
        }
    }

    fn may_start(&self, logon: i64, now: Instant) -> bool {
        self.logon != logon || self.pause.is_none_or(|end| now >= end)
    }

    fn notified(&mut self, logon: i64) {
        if self.stored.notified != Some(logon) {
            self.stored.notified = Some(logon);
            if let Err(error) = self.save() {
                log(format_args!("rokan-agent: the desktop settings: {error}"));
            }
        }
    }

    fn ended(&mut self, logon: i64, lived: Duration, code: u32, now: Instant, time: u64) {
        if self.logon != logon || lived >= PROVEN {
            self.failures = 0;
            self.pause = None;
        }
        self.logon = logon;
        match code as i32 {
            0 => {}
            STOPPED => {
                self.stored.stopped_at = Some(time);
                if let Err(error) = self.save() {
                    log(format_args!("rokan-agent: the stopped preview is not saved: {error}"));
                    self.withhold();
                }
            }
            AI_STOPPED => {
                self.stored.ai_stopped_at = Some(time);
                self.untold = true;
                if let Err(error) = self.save() {
                    log(format_args!("rokan-agent: that AI was stopped is not saved: {error}"));
                    self.withhold();
                }
            }
            AI_ALLOWED => {
                let stored = Stored {
                    ai_stopped_at: None,
                    ..self.stored
                };
                let _ = self.change(stored, true);
            }
            _ => {
                self.pause = Some(now + PAUSES[self.failures.min(PAUSES.len() - 1)]);
                self.failures += 1;
                log(format_args!("rokan-agent: the desktop helper ended with {code:#x}"));
            }
        }
    }
}

trait Place: Send + Sync {
    fn find(&self, caller: &Sid) -> Result<Session, NoPicture>;
    fn start(&self, session: &Session, words: &str) -> io::Result<(Listener, OwnedHandle, u32)>;
    fn asks_for_approval(&self, session: &Session) -> bool;
}

struct System {
    name: String,
    stop: Arc<Event>,
}

impl Place for System {
    fn find(&self, caller: &Sid) -> Result<Session, NoPicture> {
        session::find(caller)
    }

    fn start(&self, session: &Session, words: &str) -> io::Result<(Listener, OwnedHandle, u32)> {
        let name = format!("desktop-{}-{}", self.name, random()?);
        let descriptor = format!("O:SYD:P(A;;GA;;;SY)(A;;0x12019b;;;{})", session.account()?.to_string_sid()?);
        let listener = Listener::with_descriptor(&name, &descriptor, 1, &self.stop)?;
        let (process, id) = session.start(&std::env::current_exe()?, &format!("desktop {name}{words}"))?;
        Ok((listener, process, id))
    }

    fn asks_for_approval(&self, session: &Session) -> bool {
        session.runs("consent.exe")
    }
}

pub(super) struct Desktop(Arc<Shared>);

struct Shared {
    available: bool,
    state: Mutex<State>,
    helper: Mutex<Option<Helper>>,
    turns: Mutex<Turns>,
    place: Box<dyn Place>,
    stop: Arc<Event>,
}

impl Desktop {
    pub(super) fn open(layout: &Layout, stop: &Arc<Event>) -> Self {
        let place = System {
            name: layout.name.clone(),
            stop: stop.clone(),
        };
        Self::with_place(layout.data.join("desktop.json"), !server_core(), Box::new(place), stop)
    }

    fn with_place(file: PathBuf, available: bool, place: Box<dyn Place>, stop: &Arc<Event>) -> Self {
        Self(Arc::new(Shared {
            available,
            state: Mutex::new(State::open(file)),
            helper: Mutex::new(None),
            turns: Mutex::default(),
            place,
            stop: stop.clone(),
        }))
    }

    pub(super) fn settings(&self) -> Result<DesktopSettings, &'static str> {
        self.0.available.then(|| lock(&self.0.state).settings()).ok_or("unavailable")
    }

    pub(super) fn set(&self, preview: bool) -> Result<DesktopSettings, &'static str> {
        if !self.0.available {
            return Err("unavailable");
        }
        let settings = lock(&self.0.state).set(preview);
        if !preview {
            self.end();
        }
        settings
    }

    pub(super) fn allow(&self, on: bool) -> Result<DesktopSettings, &'static str> {
        if !self.0.available {
            return Err("unavailable");
        }
        let settings = lock(&self.0.state).allow(on);
        if !on {
            self.0.end_turns();
        }
        settings
    }

    pub(super) fn save_again(&self) {
        lock(&self.0.state).save_again();
    }

    pub(super) fn end(&self) {
        if let Some(mut current) = lock_within(&self.0.helper, PICTURE_TURN, || false)
            && let Some(helper) = current.take()
        {
            helper.dismiss();
        }
    }

    pub(super) fn closed(&self, line: u64) {
        lock(&self.0.turns).closed(line);
    }

    pub(super) fn picture(&self, client: &Stream, caller: &Sid, monitor: u32, known: &str) -> Result<PictureReply, &'static str> {
        let shared = &self.0;
        if !shared.available {
            return Err("unavailable");
        }
        let known = if is_id(known) { known } else { "" };
        let mut current = lock_within(&shared.helper, PICTURE_TURN, || client.closed()).ok_or("busy")?;
        for _ in 0..2 {
            if client.closed() || shared.stop.is_set() {
                return Err("busy");
            }
            let session = match shared.session(caller) {
                Ok(session) => session,
                Err(reason) => return Ok(PictureReply::None { reason }),
            };
            let helper = shared.helper(&mut current, &session).ok_or("busy")?;
            match helper.ask(monitor, known) {
                Ok(answer) => return shared.reply(answer, &session, caller),
                Err(error) => {
                    let Some(helper) = current.take() else { return Err("busy") };
                    match error.kind() {
                        ErrorKind::TimedOut => {
                            helper.kill();
                            return Err("timeout");
                        }
                        ErrorKind::InvalidData => {
                            log(format_args!("rokan-agent: the desktop helper gave an invalid reply"));
                            helper.kill();
                            return Err("busy");
                        }
                        _ => helper.dismiss(),
                    };
                }
            }
        }
        match lock(&shared.state).refusal() {
            Some(reason) => Ok(PictureReply::None { reason }),
            None => Err("busy"),
        }
    }

    pub(super) fn act(&self, client: &Stream, line: u64, caller: &Sid, request: &DesktopUse) -> Result<UseReply, &'static str> {
        let shared = &self.0;
        if !shared.available {
            return Err("unavailable");
        }
        if let Some(reason) = lock(&shared.state).denial() {
            return Ok(refused(reason));
        }
        let who = Who {
            owner: request.owner.clone(),
            name: request.name.clone(),
        };
        match &request.action {
            Action::Release => {
                lock(&shared.turns).release(&who.owner);
                return Ok(done(Outcome::Nothing));
            }
            Action::Reserve { minutes, purpose } => {
                let turn = lock(&shared.turns).reserve(moment(), &who, *minutes, purpose.clone(), line);
                return Ok(waiting(turn).unwrap_or(done(Outcome::Nothing)));
            }
            _ => {}
        }
        let operates = request.action.operates() && request.action != Action::Status;
        lock(&shared.turns).seen(moment(), &who.owner);
        let reply = shared.work(client, caller, request, &who, operates);
        let mut turns = lock(&shared.turns);
        match &reply {
            Ok(UseReply::Waiting { .. }) => {}
            _ if operates => turns.used(moment(), &who),
            _ => turns.seen(moment(), &who.owner),
        }
        match reply {
            Ok(UseReply::Done {
                result: Outcome::Status(Status { person_idle, .. }),
                ..
            }) => Ok(done(Outcome::Status(Status {
                person_idle,
                ..turns.status(moment(), &who.owner)
            }))),
            reply => reply,
        }
    }
}

impl Shared {
    fn end_turns(&self) {
        *lock(&self.turns) = Turns::default();
    }

    fn session(&self, caller: &Sid) -> Result<Session, NoPicture> {
        match lock(&self.state).refusal() {
            Some(reason) => Err(reason),
            None => self.place.find(caller),
        }
    }

    fn reply(&self, answer: Answer, session: &Session, caller: &Sid) -> Result<PictureReply, &'static str> {
        match self.session(caller) {
            Ok(again) if again.is(session) => {}
            Ok(_) => return Err("busy"),
            Err(reason) => return Ok(PictureReply::None { reason }),
        }
        Ok(match answer {
            Answer::Picture {
                id,
                width,
                height,
                monitors,
                jpeg,
            } => {
                lock(&self.state).notified(session.logon);
                PictureReply::Picture {
                    id,
                    width,
                    height,
                    jpeg: BASE64_STANDARD.encode(jpeg),
                    user: session.user.clone(),
                    monitors,
                }
            }
            Answer::Same => PictureReply::Same,
            Answer::Locked => PictureReply::None { reason: NoPicture::Locked },
            Answer::Busy => return Err("busy"),
        })
    }

    fn permitted(&self, caller: &Sid) -> Result<Session, Reason> {
        match lock(&self.state).denial() {
            Some(reason) => Err(reason),
            None => self.place.find(caller).map_err(reason),
        }
    }

    fn turn(&self, who: &Who, real: bool) -> Option<UseReply> {
        waiting(lock(&self.turns).enter(moment(), who, real))
    }

    fn work(self: &Arc<Self>, client: &Stream, caller: &Sid, request: &DesktopUse, who: &Who, operates: bool) -> Result<UseReply, &'static str> {
        let turn = || operates.then(|| self.turn(who, false)).flatten();
        if let Some(wait) = turn() {
            return Ok(wait);
        }
        let Some(mut current) = lock_within(&self.helper, USE_TURN, || client.closed()) else {
            return Ok(turn().unwrap_or(UseReply::Waiting { ahead: 0, holder: None }));
        };
        let (mut real, mut again, mut end) = (false, true, None);
        loop {
            if client.closed() || self.stop.is_set() {
                return Err("busy");
            }
            let session = match self.permitted(caller) {
                Ok(session) => session,
                Err(reason) => return Ok(refused(reason)),
            };
            let Some(helper) = self.helper(&mut current, &session) else {
                return Ok(refused(Reason::HelperFailed));
            };
            if client.closed() || self.stop.is_set() {
                return Err("busy");
            }
            match self.permitted(caller) {
                Ok(now) if now.is(&session) => {}
                Ok(_) => return Err("busy"),
                Err(reason) => return Ok(refused(reason)),
            }
            let mut sent = false;
            let end = *end.get_or_insert_with(|| Instant::now() + USE_WAIT);
            let answer = helper.send(request, real).and_then(|()| {
                sent = true;
                helper.receive(end, &|| client.closed() || lock(&self.state).denial().is_some())
            });
            let error = match answer {
                Ok(Used::Real) if operates && !real => match self.turn(who, true) {
                    Some(wait) => return Ok(wait),
                    None => {
                        real = true;
                        continue;
                    }
                },
                Ok(Used::Reply(reply)) if operates => return Ok(*reply),
                Ok(Used::Reply(reply)) => {
                    return match self.permitted(caller) {
                        Ok(now) if now.is(&session) => {
                            lock(&self.state).notified(session.logon);
                            Ok(*reply)
                        }
                        Ok(_) => Err("busy"),
                        Err(reason) => Ok(refused(reason)),
                    };
                }
                Ok(Used::Unreachable) => return Ok(refused(self.unreachable(&session, caller))),
                Ok(Used::Error(word)) => return self.permitted(caller).map_or_else(|reason| Ok(refused(reason)), |_| Err(word)),
                Ok(Used::Real) => ErrorKind::InvalidData.into(),
                Err(error) => error,
            };
            let Some(helper) = current.take() else { return Err("busy") };
            let regular = match error.kind() {
                ErrorKind::TimedOut | ErrorKind::InvalidData => {
                    log(format_args!("rokan-agent: the desktop helper: {}", error.kind()));
                    helper.kill();
                    false
                }
                _ => helper.dismiss(),
            };
            if self.stop.is_set() {
                return Err("busy");
            }
            if operates && sent && !regular {
                *current = self.start(&session, Some(if real { " recover" } else { " unlock" })).ok();
            }
            if let Err(reason) = self.permitted(caller) {
                return Ok(refused(reason));
            }
            if operates && sent || error.kind() == ErrorKind::TimedOut {
                return Err("timeout");
            }
            if !again {
                return Ok(refused(Reason::HelperFailed));
            }
            again = false;
        }
    }

    fn unreachable(&self, session: &Session, caller: &Sid) -> Reason {
        if self.place.asks_for_approval(session) {
            return Reason::AdminPrompt;
        }
        self.permitted(caller).err().unwrap_or(Reason::DesktopUnreachable)
    }

    fn helper<'a>(self: &Arc<Self>, current: &'a mut Option<Helper>, session: &Session) -> Option<&'a mut Helper> {
        if let Some(old) = current.take_if(|helper| !helper.serves(session)) {
            old.dismiss();
        }
        if current.is_none() {
            *current = Some(self.start(session, None).ok()?);
        }
        current.as_mut()
    }

    fn start(self: &Arc<Self>, session: &Session, undo: Option<&str>) -> io::Result<Helper> {
        let mut words = String::new();
        let untold;
        {
            let state = lock(&self.state);
            if undo.is_none() && !state.may_start(session.logon, Instant::now()) {
                return Err(ErrorKind::ResourceBusy.into());
            }
            if state.stored.notified != Some(session.logon) {
                words += " first";
            }
            words += undo.unwrap_or_default();
            untold = state.untold;
            if untold {
                words += " stopped";
            }
        }
        let helper = Helper::start(self, session, &words).inspect_err(|error| {
            log(format_args!("rokan-agent: the desktop helper: {error}"));
        })?;
        if untold {
            lock(&self.state).untold = false;
        }
        Ok(helper)
    }

    fn tell(self: &Arc<Self>, caller: &Sid) {
        let mut current = lock(&self.helper);
        let untold = lock(&self.state).untold;
        if untold
            && !self.stop.is_set()
            && let Ok(session) = self.place.find(caller)
        {
            self.helper(&mut current, &session);
        }
    }
}

fn moment() -> Now {
    Now {
        at: Instant::now(),
        unix: now(),
    }
}

fn done(result: Outcome) -> UseReply {
    UseReply::Done {
        method: None,
        app: None,
        role: None,
        result,
    }
}

fn refused(reason: Reason) -> UseReply {
    UseReply::Refused {
        reason,
        app: None,
        seconds: None,
        typed: None,
        names: Vec::new(),
    }
}

fn waiting(turn: Turn) -> Option<UseReply> {
    match turn {
        Turn::Go => None,
        Turn::Wait { ahead, holder } => Some(UseReply::Waiting { ahead, holder }),
    }
}

fn reason(reason: NoPicture) -> Reason {
    match reason {
        NoPicture::Locked => Reason::ScreenLocked,
        NoPicture::NoUser => Reason::NoUser,
        NoPicture::OtherUser => Reason::OtherUser,
        NoPicture::Off => Reason::DesktopOff,
        NoPicture::Stopped => Reason::DesktopStopped,
    }
}

pub(super) fn lock_within<T>(mutex: &Mutex<T>, limit: Duration, gone: impl Fn() -> bool) -> Option<MutexGuard<'_, T>> {
    let deadline = Instant::now() + limit;
    loop {
        match mutex.try_lock() {
            Ok(guard) => return Some(guard),
            Err(TryLockError::Poisoned(error)) => return Some(error.into_inner()),
            Err(TryLockError::WouldBlock) if remaining(deadline).is_none() || gone() => return None,
            Err(TryLockError::WouldBlock) => thread::sleep(TURN_LOOK),
        }
    }
}

struct Helper {
    session: u32,
    logon: i64,
    stream: Stream,
    process: Process,
}

struct Process {
    handle: OwnedHandle,
    ended: Arc<Event>,
    code: Arc<AtomicU32>,
}

impl Process {
    fn watch(handle: OwnedHandle, session: &Session, shared: &Arc<Shared>) -> io::Result<Self> {
        let process = Self {
            handle: handle.try_clone()?,
            ended: Arc::new(Event::new()?),
            code: Arc::new(AtomicU32::new(FAILED)),
        };
        let (ended, told) = (process.ended.clone(), process.code.clone());
        let (shared, started) = (shared.clone(), Instant::now());
        let (logon, account) = (session.logon, session.account()?);
        let watched = thread::Builder::new().spawn(move || {
            let mut code = FAILED;
            unsafe {
                WaitForSingleObject(handle.as_raw_handle(), INFINITE);
                GetExitCodeProcess(handle.as_raw_handle(), &mut code);
            }
            lock(&shared.state).ended(logon, started.elapsed(), code, Instant::now(), now());
            if code as i32 == AI_STOPPED {
                shared.end_turns();
            }
            told.store(code, Ordering::Release);
            ended.set();
            if code as i32 == AI_STOPPED {
                shared.tell(&account);
            }
        });
        if let Err(error) = watched {
            unsafe { TerminateProcess(process.handle.as_raw_handle(), FAILED) };
            return Err(error);
        }
        Ok(process)
    }

    fn kill(&self, code: u32) {
        unsafe { TerminateProcess(self.handle.as_raw_handle(), code) };
        self.ended.wait(END_WAIT);
    }
}

impl Helper {
    fn start(shared: &Arc<Shared>, session: &Session, words: &str) -> io::Result<Self> {
        let (listener, handle, id) = shared.place.start(session, words).inspect_err(|_| {
            lock(&shared.state).ended(session.logon, Duration::ZERO, FAILED, Instant::now(), now());
        })?;
        let process = Process::watch(handle, session, shared)?;
        let accepted = listener.accept_one(START_WAIT).and_then(|stream| match stream.client_process()? {
            client if client == id => Ok(stream),
            _ => Err(io::Error::other("another process took its pipe")),
        });
        match accepted {
            Ok(stream) => Ok(Self {
                session: session.id,
                logon: session.logon,
                stream,
                process,
            }),
            Err(error) => {
                process.kill(FAILED);
                Err(error)
            }
        }
    }

    fn serves(&self, session: &Session) -> bool {
        (self.session, self.logon) == (session.id, session.logon) && !self.process.ended.is_set()
    }

    fn ask(&mut self, monitor: u32, known: &str) -> io::Result<Answer> {
        let deadline = Instant::now() + ANSWER_WAIT;
        self.stream.set_write_timeout(Some(ANSWER_WAIT))?;
        self.stream.write_all(format!("{monitor} {known}\n").as_bytes())?;
        read_answer(Until {
            stream: &mut self.stream,
            deadline,
            unwanted: None,
        })
    }

    fn send(&mut self, request: &DesktopUse, real: bool) -> io::Result<()> {
        let ask = serde_json::to_vec(&Ask { real, request })?;
        self.stream.set_write_timeout(Some(ANSWER_WAIT))?;
        self.stream.write_all(&[format!("use {}\n", ask.len()).as_bytes(), &ask].concat())
    }

    fn receive(&mut self, deadline: Instant, unwanted: &dyn Fn() -> bool) -> io::Result<Used> {
        read_used(Until {
            stream: &mut self.stream,
            deadline,
            unwanted: Some(unwanted),
        })
    }

    fn kill(self) {
        self.process.kill(FAILED);
    }

    fn dismiss(self) -> bool {
        drop(self.stream);
        if !self.process.ended.wait(LEAVE_WAIT) {
            self.process.kill(0);
            return false;
        }
        matches!(self.process.code.load(Ordering::Acquire) as i32, 0 | STOPPED | AI_STOPPED | AI_ALLOWED)
    }
}

struct Until<'a> {
    stream: &'a mut Stream,
    deadline: Instant,
    unwanted: Option<&'a dyn Fn() -> bool>,
}

impl Read for Until<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            let left = remaining(self.deadline).ok_or(ErrorKind::TimedOut)?;
            let look = if self.unwanted.is_some() { left.min(CLIENT_LOOK) } else { left };
            self.stream.set_read_timeout(Some(look))?;
            match self.stream.read(buffer) {
                Err(error) if error.kind() == ErrorKind::TimedOut => {
                    if self.unwanted.take_if(|unwanted| unwanted()).is_some() {
                        self.stream.write_all(b"cancel\n")?;
                    }
                }
                result => return result,
            }
        }
    }
}

enum Used {
    Reply(Box<UseReply>),
    Real,
    Unreachable,
    Error(&'static str),
}

fn read_used(stream: impl Read) -> io::Result<Used> {
    let mut reader = BufReader::new(stream);
    let head = read_head(&mut reader)?;
    let words: Vec<&str> = head.split(' ').collect();
    let length = match words[..] {
        ["needs", "real"] => return Ok(Used::Real),
        ["unreachable"] => return Ok(Used::Unreachable),
        ["error", "invalid"] => return Ok(Used::Error("invalid")),
        ["error", "large"] => return Ok(Used::Error("large")),
        ["error", "busy"] => return Ok(Used::Error("busy")),
        ["used", length] => length.parse().ok().filter(|&length| length <= REPLY_LIMIT),
        _ => None,
    };
    let mut body = vec![0; length.ok_or(ErrorKind::InvalidData)?];
    reader.read_exact(&mut body)?;
    let reply: UseReply = serde_json::from_slice(&body).map_err(|_| ErrorKind::InvalidData)?;
    let ours = match &reply {
        UseReply::Done {
            result: Outcome::Picture(picture),
            ..
        } => matches!(picture.mime.as_str(), "image/png" | "image/jpeg"),
        UseReply::Waiting { .. } => false,
        _ => true,
    };
    if !ours {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(Used::Reply(Box::new(reply)))
}

fn read_head(reader: &mut impl BufRead) -> io::Result<String> {
    let mut head = Vec::new();
    if reader.take(HEAD_LIMIT).read_until(b'\n', &mut head)? == 0 {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    let head = head.strip_suffix(b"\n").ok_or(ErrorKind::InvalidData)?;
    String::from_utf8(head.to_vec()).map_err(|_| ErrorKind::InvalidData.into())
}

#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Picture {
        id: String,
        width: u32,
        height: u32,
        monitors: Vec<Monitor>,
        jpeg: Vec<u8>,
    },
    Same,
    Locked,
    Busy,
}

fn read_answer(stream: impl Read) -> io::Result<Answer> {
    let mut reader = BufReader::new(stream);
    let head = read_head(&mut reader)?;
    let words: Vec<&str> = head.split(' ').collect();
    let (id, numbers) = match words[..] {
        ["same"] => return Ok(Answer::Same),
        ["locked"] => return Ok(Answer::Locked),
        ["busy"] => return Ok(Answer::Busy),
        ["picture", id, ref numbers @ ..] if is_id(id) => (id, numbers),
        _ => return Err(ErrorKind::InvalidData.into()),
    };
    let numbers: Result<Vec<u32>, _> = numbers.iter().map(|number| number.parse()).collect();
    let Ok(&[width, height, list, length]) = numbers.as_deref() else {
        return Err(ErrorKind::InvalidData.into());
    };
    let (list, length) = (list as usize, length as usize);
    let sides = 1..=SIDE_LIMIT;
    if !sides.contains(&width) || !sides.contains(&height) || list > LIST_LIMIT || !(1..=PICTURE_LIMIT).contains(&length) {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; list + length];
    reader.read_exact(&mut body)?;
    let jpeg = body.split_off(list);
    let monitors: Vec<Monitor> = serde_json::from_slice(&body).map_err(|_| ErrorKind::InvalidData)?;
    let sides = 1..=MONITOR_LIMIT;
    let valid = (1..=picture::MONITORS).contains(&monitors.len())
        && (0..)
            .zip(&monitors)
            .all(|(number, monitor)| monitor.number == number && sides.contains(&monitor.width) && sides.contains(&monitor.height));
    if !valid {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(Answer::Picture {
        id: id.to_owned(),
        width,
        height,
        monitors,
        jpeg,
    })
}

fn is_id(text: &str) -> bool {
    text.len() == 16 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn server_core() -> bool {
    let mut value = [0u16; 32];
    let mut length = size_of_val(&value) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("InstallationType"),
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut length,
        )
    };
    status == 0 && String::from_utf16_lossy(&value).trim_end_matches('\0') == "Server Core"
}

#[cfg(test)]
mod tests {
    use std::os::windows::io::FromRawHandle;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc::channel;

    use rokan_collect::desktop::{Picture, Rect, Target};
    use rokan_winsec::token_sid;
    use windows_sys::Win32::Security::TOKEN_QUERY;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    use super::*;

    const LOGON: i64 = 7;

    fn state(folder: &Path) -> State {
        State::open(folder.join("desktop.json"))
    }

    #[test]
    fn exit_codes_decide_what_follows() {
        let folder = tempfile::tempdir().unwrap();
        let mut state = state(folder.path());
        let start = Instant::now();
        let mut at = start;
        let brief = Duration::from_secs(1);
        assert!(state.may_start(LOGON, at));
        state.ended(LOGON, brief, 0, at, 1);
        assert!(state.may_start(LOGON, at));
        for pause in [10, 60, 300, 300] {
            state.ended(LOGON, brief, 1, at, 1);
            let end = at + Duration::from_secs(pause);
            assert!(!state.may_start(LOGON, end - Duration::from_millis(1)), "{pause}");
            assert!(state.may_start(LOGON, end), "{pause}");
            assert!(state.may_start(LOGON + 1, at));
            at = end;
        }
        state.ended(LOGON, PROVEN, 1, at, 1);
        assert!(state.may_start(LOGON, at + PAUSES[0]));
        state.ended(LOGON, brief, 1, at, 1);
        assert!(!state.may_start(LOGON, at + PAUSES[0]));
        state.ended(LOGON + 1, brief, 0xc000_0005, at, 1);
        assert!(state.may_start(LOGON + 1, at + PAUSES[0]));
        assert_eq!(state.refusal(), None);
        state.ended(LOGON, brief, 10, at, 1234);
        assert_eq!(state.refusal(), Some(NoPicture::Stopped));
        assert_eq!(state.settings().stopped_at, Some(1234));
    }

    #[test]
    fn a_long_life_or_another_logon_clears_the_failures() {
        let folder = tempfile::tempdir().unwrap();
        let mut state = state(folder.path());
        let at = Instant::now();
        for (logon, lived) in [(LOGON, PROVEN), (LOGON + 1, Duration::ZERO)] {
            state.ended(LOGON, Duration::ZERO, 1, at, 1);
            state.ended(LOGON, Duration::ZERO, 1, at, 1);
            state.ended(logon, lived, 0, at, 1);
            assert!(state.may_start(logon, at));
            state.ended(LOGON, Duration::ZERO, 1, at, 1);
            assert!(state.may_start(LOGON, at + PAUSES[0]), "{logon}");
        }
    }

    #[test]
    fn a_stop_that_could_not_be_saved_is_saved_later() {
        let folder = tempfile::tempdir().unwrap();
        let obstacle = folder.path().join("desktop.new");
        fs::create_dir(&obstacle).unwrap();
        let mut stopped = state(folder.path());
        stopped.ended(LOGON, Duration::ZERO, 10, Instant::now(), 1234);
        stopped.save_again();
        assert_eq!(state(folder.path()).refusal(), Some(NoPicture::Off));
        fs::remove_dir(obstacle).unwrap();
        stopped.save_again();
        assert_eq!(state(folder.path()).refusal(), Some(NoPicture::Stopped));
    }

    #[test]
    fn what_was_ended_stays_ended_while_nothing_can_be_saved() {
        let end: [fn(&mut State); 4] = [
            |state| state.ended(LOGON, Duration::ZERO, AI_STOPPED as u32, Instant::now(), 5),
            |state| state.ended(LOGON, Duration::ZERO, STOPPED as u32, Instant::now(), 5),
            |state| assert!(state.allow(false).is_err()),
            |state| assert!(state.set(false).is_err()),
        ];
        for (number, end) in end.into_iter().enumerate() {
            let folder = tempfile::tempdir().unwrap();
            assert!(state(folder.path()).allow(true).unwrap().ai);
            fs::create_dir(folder.path().join("desktop.new")).unwrap();
            end(&mut state(folder.path()));
            let mut again = state(folder.path());
            assert_eq!(again.denial(), Some(Reason::DesktopOff), "{number}");
            assert_eq!(again.refusal(), Some(NoPicture::Off), "{number}");
            assert!(again.allow(true).is_err());
            assert_eq!(state(folder.path()).denial(), Some(Reason::DesktopOff), "{number}");
        }
    }

    #[test]
    fn a_damaged_settings_file_turns_the_preview_off() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(state(folder.path()).refusal(), None);
        for text in ["", "{", r#"{"preview":"yes"}"#] {
            fs::write(folder.path().join("desktop.json"), text).unwrap();
            assert_eq!(state(folder.path()).refusal(), Some(NoPicture::Off), "{text}");
        }
    }

    #[test]
    fn stopping_survives_a_new_start() {
        let folder = tempfile::tempdir().unwrap();
        state(folder.path()).ended(LOGON, Duration::ZERO, 10, Instant::now(), 1234);
        let again = state(folder.path());
        assert_eq!(again.refusal(), Some(NoPicture::Stopped));
        assert_eq!(again.settings().stopped_at, Some(1234));
    }

    #[test]
    fn turning_on_clears_the_stop() {
        let folder = tempfile::tempdir().unwrap();
        let mut stopped = state(folder.path());
        stopped.stored.notified = Some(LOGON);
        stopped.ended(LOGON, Duration::ZERO, 10, Instant::now(), 1234);
        assert_eq!(stopped.set(false).unwrap().stopped_at, Some(1234));
        let on = DesktopSettings {
            preview: true,
            stopped_at: None,
            ai: false,
            ai_stopped_at: None,
        };
        assert_eq!(stopped.set(true), Ok(on));
        let again = state(folder.path());
        assert_eq!((again.refusal(), again.stored.notified), (None, Some(LOGON)));
    }

    #[test]
    fn a_helper_reply_out_of_bounds_is_refused() {
        const ID: &str = "0123456789abcdef";
        let list = |count: u32, width: u32| {
            let monitors: Vec<Monitor> = (0..count)
                .map(|number| Monitor {
                    number,
                    x: 0,
                    y: 0,
                    width,
                    height: 1440,
                    scale: 100,
                    primary: number == 0,
                })
                .collect();
            serde_json::to_string(&monitors).unwrap()
        };
        let reply = |id: &str, width: u32, height: u32, list: &str, length: usize| {
            let head = format!("picture {id} {width} {height} {} {length}\n{list}", list.len());
            read_answer([head.as_bytes(), &vec![7; length]].concat().as_slice()).map_err(|error| error.kind())
        };
        let good = list(2, 2560);
        for (length, width) in [(1, 1), (PICTURE_LIMIT, SIDE_LIMIT)] {
            let Ok(Answer::Picture { monitors, jpeg, .. }) = reply(ID, width, 360, &good, length) else {
                panic!("{length}")
            };
            assert_eq!((monitors.len(), jpeg.len()), (2, length));
        }
        for refused in [
            reply(ID, 640, 360, &good, PICTURE_LIMIT + 1),
            reply(ID, 640, 360, &good, 0),
            reply(ID, 0, 360, &good, 1),
            reply(ID, 640, SIDE_LIMIT + 1, &good, 1),
            reply("0123456789ABCDEF", 640, 360, &good, 1),
            reply("01234", 640, 360, &good, 1),
            reply(ID, 640, 360, &list(0, 2560), 1),
            reply(ID, 640, 360, &list(17, 2560), 1),
            reply(ID, 640, 360, &list(1, MONITOR_LIMIT + 1), 1),
            reply(ID, 640, 360, &good.replace(r#""number":1"#, r#""number":5"#), 1),
            reply(ID, 640, 360, &format!("{good}{}", " ".repeat(LIST_LIMIT)), 1),
            reply(ID, 640, 360, "{}", 1),
            read_answer(
                [format!("picture {ID} 640 360 {} 1 x\n{good}", good.len()).as_bytes(), &[7]]
                    .concat()
                    .as_slice(),
            )
            .map_err(|error| error.kind()),
        ] {
            assert_eq!(refused, Err(ErrorKind::InvalidData));
        }
        for (text, expected) in [
            ("same\n", Ok(Answer::Same)),
            ("locked\n", Ok(Answer::Locked)),
            ("busy\n", Ok(Answer::Busy)),
            ("", Err(ErrorKind::UnexpectedEof)),
            ("same", Err(ErrorKind::InvalidData)),
            ("other\n", Err(ErrorKind::InvalidData)),
            (&"x".repeat(1000), Err(ErrorKind::InvalidData)),
        ] {
            assert_eq!(read_answer(text.as_bytes()).map_err(|error| error.kind()), expected, "{text}");
        }
    }

    type Script = Box<dyn FnOnce(&mut Peer) + Send>;

    struct Stage {
        file: PathBuf,
        stop: Arc<Event>,
        scripts: Mutex<Vec<Script>>,
        started: Mutex<Vec<(String, String)>>,
        meanwhile: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        broken: AtomicBool,
    }

    struct Peer {
        reader: BufReader<Stream>,
        process: OwnedHandle,
    }

    impl Peer {
        fn line(&mut self) -> String {
            let mut line = String::new();
            self.reader.read_line(&mut line).unwrap();
            line.trim_end().into()
        }

        fn ask(&mut self) -> Ask<DesktopUse> {
            let line = self.line();
            let mut ask = vec![0; line.strip_prefix("use ").unwrap().parse().unwrap()];
            self.reader.read_exact(&mut ask).unwrap();
            serde_json::from_slice(&ask).unwrap()
        }

        fn say(&mut self, text: &str) {
            self.reader.get_mut().write_all(text.as_bytes()).unwrap();
        }

        fn reply(&mut self, reply: &UseReply) {
            let reply = serde_json::to_string(reply).unwrap();
            self.say(&format!("used {}\n{reply}", reply.len()));
        }

        fn end(&self, code: i32) {
            unsafe { TerminateProcess(self.process.as_raw_handle(), code as u32) };
        }
    }

    fn account() -> OwnedHandle {
        let mut token = null_mut();
        unsafe {
            assert_ne!(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token), 0);
            OwnedHandle::from_raw_handle(token)
        }
    }

    fn listener(stop: &Arc<Event>) -> (String, Listener) {
        let name = format!("desktop-unit-{}", random().unwrap());
        let listener = Listener::with_descriptor(&name, "O:BAD:P(A;;GA;;;SY)(A;;GA;;;BA)", 1, stop).unwrap();
        (name, listener)
    }

    impl Place for Arc<Stage> {
        fn find(&self, _: &Sid) -> Result<Session, NoPicture> {
            Ok(Session {
                id: 1,
                logon: LOGON,
                user: String::new(),
                token: account(),
            })
        }

        fn start(&self, _: &Session, words: &str) -> io::Result<(Listener, OwnedHandle, u32)> {
            let settings = fs::read_to_string(&self.file).unwrap_or_default();
            lock(&self.started).push((words.into(), settings));
            if let Some(meanwhile) = lock(&self.meanwhile).take() {
                meanwhile();
            }
            if self.broken.load(Ordering::Relaxed) {
                return Err(ErrorKind::Other.into());
            }
            let mut scripts = lock(&self.scripts);
            assert!(!scripts.is_empty(), "one helper too many");
            let script = scripts.remove(0);
            let (name, listener) = listener(&self.stop);
            let program = Command::new("ping").args(["-n", "100", "127.0.0.1"]).stdout(Stdio::null()).spawn()?;
            let process = OwnedHandle::from(program);
            let own = process.try_clone()?;
            thread::spawn(move || {
                let mut peer = Peer {
                    reader: BufReader::new(Stream::connect(&name).unwrap()),
                    process: own,
                };
                script(&mut peer);
                peer.end(0);
            });
            Ok((listener, process, std::process::id()))
        }

        fn asks_for_approval(&self, _: &Session) -> bool {
            false
        }
    }

    struct Setup {
        desktop: Desktop,
        stage: Arc<Stage>,
        client: Stream,
        other_end: Mutex<Option<Stream>>,
        _folder: tempfile::TempDir,
    }

    impl Setup {
        fn new(settings: &str, scripts: Vec<Script>) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let file = folder.path().join("desktop.json");
            fs::write(&file, settings).unwrap();
            let stop = Arc::new(Event::new().unwrap());
            let stage = Arc::new(Stage {
                file: file.clone(),
                stop: stop.clone(),
                scripts: Mutex::new(scripts),
                started: Mutex::default(),
                meanwhile: Mutex::default(),
                broken: AtomicBool::new(false),
            });
            let (name, listener) = listener(&stop);
            let other_end = Stream::connect(&name).unwrap();
            Self {
                desktop: Desktop::with_place(file, true, Box::new(stage.clone()), &stop),
                stage,
                client: listener.accept_one(START_WAIT).unwrap(),
                other_end: Mutex::new(Some(other_end)),
                _folder: folder,
            }
        }

        fn act(&self, owner: &str, action: Action) -> Result<UseReply, &'static str> {
            let request = DesktopUse {
                owner: owner.into(),
                name: owner.to_uppercase(),
                action,
            };
            self.desktop.act(&self.client, 1, &token_sid(&account()).unwrap(), &request)
        }

        fn started(&self) -> Vec<String> {
            lock(&self.stage.started).iter().map(|(words, _)| words.clone()).collect()
        }

        fn until(&self, what: &str, ready: impl Fn() -> bool) {
            let deadline = Instant::now() + START_WAIT;
            while !ready() {
                assert!(Instant::now() < deadline, "{what}");
                thread::sleep(TURN_LOOK);
            }
        }
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            self.desktop.end();
        }
    }

    const ALLOWED: &str = r#"{"preview":true,"stopped_at":null,"notified":7,"ai":true}"#;

    fn hover() -> Action {
        Action::Hover {
            target: Target::Focus { window: "1-1".into() },
        }
    }

    fn end(code: i32) -> Script {
        Box::new(move |peer| {
            peer.ask();
            peer.end(code);
        })
    }

    #[test]
    fn off_and_stopped_start_no_helper() {
        for (settings, reason) in [
            (r#"{"preview":true,"stopped_at":null,"notified":null,"ai":false}"#, Reason::DesktopOff),
            (
                r#"{"preview":true,"stopped_at":null,"notified":null,"ai":true,"ai_stopped_at":5}"#,
                Reason::DesktopStopped,
            ),
        ] {
            let setup = Setup::new(settings, vec![]);
            for action in [Action::Windows, hover(), Action::Status, Action::Release] {
                assert_eq!(setup.act("a", action), Ok(refused(reason)));
            }
            assert!(setup.started().is_empty());
        }
    }

    #[test]
    fn old_settings_files_do_not_allow() {
        for settings in [r#"{"preview":true,"stopped_at":null,"notified":7}"#, "{"] {
            let setup = Setup::new(settings, vec![]);
            assert_eq!(setup.act("a", Action::Windows), Ok(refused(Reason::DesktopOff)));
            assert!(!setup.desktop.settings().unwrap().ai);
            assert!(setup.desktop.allow(true).unwrap().ai);
            assert!(State::open(setup.stage.file.clone()).stored.ai);
        }
    }

    #[test]
    fn stopping_is_saved_before_it_is_shown() {
        let show: Script = Box::new(|peer| drop(peer.line()));
        let setup = Setup::new(ALLOWED, vec![end(AI_STOPPED), show]);
        assert_eq!(setup.act("a", hover()), Ok(refused(Reason::DesktopStopped)));
        setup.until("nothing shows the stop", || setup.started().len() == 2);
        let started = lock(&setup.stage.started);
        assert_eq!(started[1].0, " stopped");
        let saved: Stored = serde_json::from_str(&started[1].1).unwrap();
        assert!(saved.ai && saved.ai_stopped_at.is_some());
    }

    #[test]
    fn allowing_again_clears_the_stop() {
        let allow: Script = Box::new(|peer| {
            thread::sleep(CLIENT_LOOK);
            peer.end(AI_ALLOWED);
        });
        let look: Script = Box::new(|peer| {
            peer.ask();
            peer.reply(&done(Outcome::Empty));
        });
        let setup = Setup::new(ALLOWED, vec![end(AI_STOPPED), allow, look]);
        assert_eq!(setup.act("a", hover()), Ok(refused(Reason::DesktopStopped)));
        setup.until("the stop stays", || {
            setup.started().len() == 2 && setup.desktop.settings().unwrap().ai_stopped_at.is_none()
        });
        assert!(setup.desktop.settings().unwrap().ai);
        assert_eq!(setup.act("a", Action::Windows), Ok(done(Outcome::Empty)));
    }

    #[test]
    fn a_reply_that_is_not_ours_is_refused() {
        let picture = |mime: &str| {
            let picture = serde_json::to_string(&done(Outcome::Picture(Picture {
                place: Rect {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                },
                image_width: 1,
                image_height: 1,
                mime: mime.into(),
                data: String::new(),
                elements: None,
            })));
            let picture = picture.unwrap();
            format!("used {}\n{picture}", picture.len())
        };
        assert!(matches!(read_used(picture("image/png").as_bytes()), Ok(Used::Reply(_))));
        let waiting = r#"{"state":"waiting","ahead":0,"holder":null}"#;
        for text in [
            &picture("image/svg+xml"),
            &format!("used {}\n{waiting}", waiting.len()),
            "used 2\n{}",
            "used x\n",
            &format!("used {}\n", REPLY_LIMIT + 1),
            "error secret\n",
            "same\n",
            &"x".repeat(1000),
        ] {
            let error = read_used(text.as_bytes()).err().map(|error| error.kind());
            assert_eq!(error, Some(ErrorKind::InvalidData), "{}", &text[..text.len().min(20)]);
        }
        assert_eq!(read_used(&b"used 9\n{"[..]).err().unwrap().kind(), ErrorKind::UnexpectedEof);
    }

    #[test]
    fn a_client_that_leaves_cancels() {
        let (asked, was_asked) = channel();
        let (heard, was_heard) = channel();
        let script: Script = Box::new(move |peer| {
            peer.ask();
            asked.send(()).unwrap();
            heard.send(peer.line()).unwrap();
            peer.say("error busy\n");
            peer.line();
        });
        let setup = Setup::new(ALLOWED, vec![script]);
        thread::scope(|scope| {
            let acting = scope.spawn(|| setup.act("a", hover()));
            was_asked.recv_timeout(START_WAIT).unwrap();
            drop(lock(&setup.other_end).take());
            assert_eq!(was_heard.recv_timeout(START_WAIT).unwrap(), "cancel");
            assert_eq!(acting.join().unwrap(), Err("busy"));
        });
    }

    #[test]
    fn turning_it_off_cancels() {
        let (asked, was_asked) = channel();
        let script: Script = Box::new(move |peer| {
            peer.ask();
            asked.send(()).unwrap();
            assert_eq!(peer.line(), "cancel");
            peer.say("error busy\n");
            peer.line();
        });
        let setup = Setup::new(ALLOWED, vec![script]);
        thread::scope(|scope| {
            let acting = scope.spawn(|| setup.act("a", hover()));
            was_asked.recv_timeout(START_WAIT).unwrap();
            assert!(!setup.desktop.allow(false).unwrap().ai);
            assert_eq!(acting.join().unwrap(), Ok(refused(Reason::DesktopOff)));
        });
    }

    #[test]
    fn nothing_is_asked_when_it_ended_while_the_helper_started() {
        for leaves in [false, true] {
            let (heard, was_heard) = channel();
            let script: Script = Box::new(move |peer| heard.send(peer.line()).unwrap());
            let setup = Setup::new(ALLOWED, vec![script]);
            let shared = setup.desktop.0.clone();
            let other_end = if leaves { lock(&setup.other_end).take() } else { None };
            *lock(&setup.stage.meanwhile) = Some(Box::new(move || {
                if leaves {
                    drop(other_end);
                } else {
                    assert!(!Desktop(shared).allow(false).unwrap().ai);
                }
            }));
            let expected = if leaves { Err("busy") } else { Ok(refused(Reason::DesktopOff)) };
            assert_eq!(setup.act("a", hover()), expected);
            setup.desktop.end();
            assert_eq!(was_heard.recv_timeout(START_WAIT).unwrap(), "");
        }
    }

    #[test]
    fn a_stop_ends_the_reservation() {
        let show: Script = Box::new(|peer| {
            peer.ask();
            peer.reply(&done(Outcome::Nothing));
            peer.line();
        });
        let setup = Setup::new(ALLOWED, vec![end(AI_STOPPED), show]);
        let reserve = Action::Reserve {
            minutes: 5,
            purpose: "tests".into(),
        };
        assert_eq!(setup.act("a", reserve), Ok(done(Outcome::Nothing)));
        assert_eq!(setup.act("a", hover()), Ok(refused(Reason::DesktopStopped)));
        assert!(setup.desktop.allow(true).unwrap().ai);
        assert_eq!(setup.act("b", hover()), Ok(done(Outcome::Nothing)));
    }

    #[test]
    fn a_stop_stays_untold_until_a_helper_started() {
        let setup = Setup::new(ALLOWED, vec![]);
        let shared = setup.desktop.0.clone();
        let stage = setup.stage.clone();
        let break_it: Script = Box::new(move |peer| {
            peer.ask();
            stage.broken.store(true, Ordering::Relaxed);
            peer.end(AI_STOPPED);
        });
        *lock(&setup.stage.scripts) = vec![break_it];
        assert_eq!(setup.act("a", hover()), Ok(refused(Reason::DesktopStopped)));
        setup.until("no helper is started for the stop", || lock(&shared.state).pause.is_some());
        assert!(lock(&shared.state).untold);
        assert_eq!(setup.started(), ["", " stopped"]);
    }

    #[test]
    fn a_helper_killed_while_operating_is_followed_by_a_recovery() {
        let status: Script = Box::new(|peer| {
            peer.ask();
            peer.reply(&done(Outcome::Status(Status {
                person_idle: 7,
                holder: None,
                yours: false,
                waiting: 0,
            })));
            peer.line();
        });
        let lost: Script = Box::new(|peer| {
            assert!(!peer.ask().real);
            peer.say("needs real\n");
            assert!(peer.ask().real);
            peer.end(1);
        });
        let setup = Setup::new(ALLOWED, vec![lost, status]);
        let reserve = Action::Reserve {
            minutes: 5,
            purpose: "tests".into(),
        };
        assert_eq!(setup.act("a", reserve), Ok(done(Outcome::Nothing)));
        assert_eq!(setup.act("a", hover()), Err("timeout"));
        assert_eq!(setup.started(), ["", " recover"]);
        let Ok(UseReply::Done {
            result: Outcome::Status(status),
            ..
        }) = setup.act("b", Action::Status)
        else {
            panic!("no status")
        };
        let holder = status.holder.unwrap();
        assert_eq!((status.person_idle, status.yours, holder.name.as_str()), (7, false, "A"));
        assert!(matches!(setup.act("b", hover()), Ok(UseReply::Waiting { .. })));
        setup.desktop.closed(1);
        assert_eq!(lock(&setup.desktop.0.turns).status(moment(), "b").holder, None);
    }

    #[test]
    fn a_request_has_one_time_limit() {
        let slow: Script = Box::new(|peer| {
            peer.ask();
            thread::sleep(USE_WAIT - Duration::from_secs(2));
            peer.say("needs real\n");
            peer.ask();
            peer.line();
        });
        let wait: Script = Box::new(|peer| drop(peer.line()));
        let setup = Setup::new(ALLOWED, vec![slow, wait]);
        let started = Instant::now();
        assert_eq!(setup.act("a", hover()), Err("timeout"));
        assert!((USE_WAIT..USE_WAIT + Duration::from_secs(5)).contains(&started.elapsed()));
    }

    #[test]
    fn a_helper_lost_behind_the_window_leaves_the_keys_alone() {
        let strange: Script = Box::new(|peer| {
            peer.ask();
            peer.say("used 2\n{}");
            peer.line();
        });
        for lost in [end(1), strange] {
            let wait: Script = Box::new(|peer| drop(peer.line()));
            let setup = Setup::new(ALLOWED, vec![lost, wait]);
            assert_eq!(setup.act("a", hover()), Err("timeout"));
            assert_eq!(setup.started(), ["", " unlock"]);
        }
    }

    #[test]
    fn a_helper_has_time_to_let_go() {
        let slow: Script = Box::new(|peer| {
            peer.ask();
            peer.reply(&done(Outcome::Nothing));
            peer.line();
            thread::sleep(Duration::from_millis(1500));
            peer.end(0);
        });
        let setup = Setup::new(ALLOWED, vec![slow]);
        assert_eq!(setup.act("a", hover()), Ok(done(Outcome::Nothing)));
        let helper = lock(&setup.desktop.0.helper).take().unwrap();
        assert!(helper.dismiss());
    }

    #[test]
    fn a_view_is_tried_again_once() {
        let setup = Setup::new(ALLOWED, vec![end(0), end(0)]);
        assert_eq!(setup.act("a", Action::Windows), Ok(refused(Reason::HelperFailed)));
        assert_eq!(setup.started().len(), 2);
        let setup = Setup::new(ALLOWED, vec![end(1)]);
        assert_eq!(setup.act("a", Action::Windows), Ok(refused(Reason::HelperFailed)));
        assert_eq!(setup.act("a", Action::Windows), Ok(refused(Reason::HelperFailed)));
        assert_eq!(setup.started().len(), 1);
    }

    #[test]
    fn the_real_mouse_is_asked_for_before_anything_is_done() {
        let script: Script = Box::new(|peer| {
            for real in [false, true, false] {
                assert_eq!(peer.ask().real, real);
                if real {
                    peer.reply(&done(Outcome::Nothing));
                } else {
                    peer.say("needs real\n");
                }
            }
            peer.line();
        });
        let setup = Setup::new(ALLOWED, vec![script]);
        assert_eq!(setup.act("a", hover()), Ok(done(Outcome::Nothing)));
        let Ok(UseReply::Waiting {
            ahead: 0,
            holder: Some(holder),
        }) = setup.act("b", hover())
        else {
            panic!("it did not wait")
        };
        assert_eq!(holder.name, "A");
    }
}
