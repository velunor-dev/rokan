//! What AI does to windows. The way is chosen for every target before anything is done to the first (desk/choose.rs).
//! When one of them needs the real mouse or keyboard the service has to ask for it, and nothing was done yet.
//! Everything before `begin` only looks. To find a target is to look at the desktop already, so the notice is announced
//! before that. The reply names the first target and the most noticeable way.
//!
//! Just before a target gets its turn it is looked at again: the window is there and not minimized, it did not move
//! when a position was given, and an element is still what was read. An element out of sight is scrolled into view, and
//! is stale when it stays there. Keys go to an element only once it says that it has the keyboard. The real mouse is
//! where it is, not where it was sent, so the window under it is looked at before every press. A window is put where
//! its visible frame should be. Windows wants the place with the invisible border.
//!
//! Messages go to the window that is on top at the spot when that belongs to the target, or else to the innermost one
//! there. Without a control known to have the keyboard, characters would get lost, so the real keyboard has to do.
//!
//! What was pressed is released at the end of every request that may press something, also when it fails. A drag
//! that ends early gets an Escape first, or a file would be dropped where the mouse happens to be. When something stays
//! down all the same the request has failed.

use std::thread::sleep;
use std::time::{Duration, Instant};

use rokan_collect::desktop::{Action, Button, Change, DesktopUse, Direction, Field, Method, Modifier, Outcome, Reason, Rect, Target, Window};
use windows::Win32::UI::Accessibility::IUIAutomationElement;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, VkKeyScanExW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::elements::{self, Automation, Element};
use super::focus::{FRONT, Hands, in_front, lands, no_admin, reaches};
use super::notice::{Kind as Shown, Notice};
use super::presence::{cursor, watched};
use super::windows::{Top, at, class, listed, part_of};
use super::{Ask, Desk, Done, Fault, Unwanted, clipboard, input, notice, open, post, ready, wanted};
use crate::desk::choose::{Act, Can, Kind, Way, choose, is_edit, kind};
use crate::desk::geometry::{center, overlap, spot};
use crate::desk::keys::{ALT, CTRL, DELETE, ENTER, Key, SHIFT, Shortcut, WIN, shortcut};

const SETTLE: Duration = Duration::from_millis(300);
const OPENED: Duration = Duration::from_millis(500);
const OPENING: Duration = Duration::from_secs(5);
const LOOK: Duration = Duration::from_millis(50);
const SCROLLED: Duration = Duration::from_millis(100);
const LETTERS: usize = 20;
const REAL_TEXT: usize = 8_000;
const LINES: usize = 200;
const STEPS: u32 = 10;

struct Aim {
    top: Top,
    place: Option<Rect>,
    element: Option<Element>,
    node: Option<IUIAutomationElement>,
    spot: Option<(i32, i32)>,
    window: Option<HWND>,
    own: bool,
    kind: Kind,
    can: Can,
    way: Way,
}

impl Aim {
    fn spot(&self) -> Result<(i32, i32), Fault> {
        self.spot.ok_or(Fault::INVALID)
    }

    fn window(&self) -> Result<HWND, Fault> {
        self.window.ok_or(Fault::INVALID)
    }

    fn node(&self) -> Result<&IUIAutomationElement, Fault> {
        self.node.as_ref().ok_or(Fault::INVALID)
    }

    fn field(&self) -> Option<HWND> {
        self.window.filter(|&window| is_edit(&class(window)))
    }

    fn fixed(&self) -> bool {
        self.can.fixed || self.field().is_some_and(post::is_fixed)
    }

    fn stays(&self) -> Result<(), Fault> {
        let top = Top::find(&self.top.id())?;
        if top.minimized() {
            return Err(Reason::WindowMinimized.into());
        }
        if self.place.is_some_and(|place| top.place() != place) {
            return Err(Reason::WindowMoved.into());
        }
        Ok(())
    }

    fn check(&mut self, automation: &Automation) -> Result<(), Fault> {
        self.stays()?;
        automation.focuses(part_of(unsafe { GetForegroundWindow() }, &self.top))?;
        if self.element.is_none() && self.spot.is_none() {
            self.window = post::focused(&self.top);
        }
        if let Some(element) = &self.element {
            let mut node = automation.again(element)?;
            if elements::show(&node)? {
                sleep(SCROLLED);
                node = automation.again(element)?;
            }
            if !self.stands(node) {
                return Err(Reason::StaleElement.into());
            }
        }
        Ok(())
    }

    fn stands(&mut self, node: IUIAutomationElement) -> bool {
        self.spot = spot(elements::place(&node), screen());
        let seen = self.spot.is_some() && !elements::hidden(&node);
        let own = elements::own_window(&node);
        self.own = own.is_some();
        self.window = own.or(self.spot.map(|spot| post::receiver(&self.top, spot)));
        self.can = elements::can(&node);
        self.node = Some(node);
        seen
    }
}

impl Desk {
    pub(super) fn operate(&mut self, ask: &Ask<DesktopUse>, unwanted: Unwanted) -> Result<Done, Fault> {
        self.hands.begin();
        let mut result = self.attempt(ask, unwanted);
        if ask.real
            && let Err(fault) = self.hands.let_go()
        {
            result = result.and(Err(fault));
        }
        if matches!(&result, Err(Fault::Refused(refusal)) if refusal.reason == Reason::PersonActive) {
            self.show(Notice {
                kind: Shown::Paused,
                key: ask.request.name.clone(),
                app: None,
            })?;
        }
        result
    }

    fn attempt(&mut self, ask: &Ask<DesktopUse>, unwanted: Unwanted) -> Result<Done, Fault> {
        let owner = ask.request.owner.as_str();
        let looks = !matches!(
            ask.request.action,
            Action::Open { .. } | Action::ReadClipboard | Action::WriteClipboard { .. } | Action::Notify { .. }
        );
        if looks {
            self.announce(&ask.request.name)?;
        }
        match &ask.request.action {
            Action::Click {
                targets,
                button,
                count,
                hold,
                method,
            } => {
                let act = match (hold.as_slice(), *button, *count) {
                    ([], Button::Left, 1) => Act::Click,
                    ([], ..) => Act::OtherClick,
                    ([Modifier::Ctrl], Button::Left, 1) => Act::Add,
                    _ => Act::HeldClick,
                };
                let mut aims = Vec::new();
                for target in targets {
                    let aim = self.aim(owner, target, act, *method)?;
                    if aim.spot.is_none() && aim.node.is_none() {
                        return Err(Fault::INVALID);
                    }
                    aims.push(aim);
                }
                self.begin(ask, aims.first().map(|aim| &aim.top), aims.iter().any(|aim| aim.way == Way::Real), unwanted)?;
                let (automation, hands) = self.tools()?;
                let front = unsafe { GetForegroundWindow() };
                let behind = |aim: &Aim| (aim.way != Way::Real).then(|| !part_of(front, &aim.top));
                for group in aims.chunk_by_mut(|a, b| behind(a).is_some() && behind(a) == behind(b)) {
                    if let [aim] = group
                        && aim.way == Way::Real
                    {
                        hands.bring_for(aim, unwanted)?;
                        aim.check(automation)?;
                        hands.click(aim, *button, *count, hold, unwanted)?;
                        continue;
                    }
                    let top = group.first().map(|aim| Top::new(aim.top.handle));
                    hands.guarded(top.as_ref(), SETTLE, || -> Result<(), Fault> {
                        for aim in group {
                            aim.check(automation)?;
                            wanted(unwanted)?;
                            match (aim.way, act) {
                                (Way::Message, _) => post::click(aim.window()?, aim.spot()?, *button, *count)?,
                                (_, Act::Add) => elements::add(aim.node()?)?,
                                _ => elements::press(aim.node()?, aim.kind)?,
                            }
                        }
                        Ok(())
                    })?;
                }
                Ok(done(&aims))
            }
            Action::Type { fields, clear, enter, method } => self.write(ask, fields, *clear, *enter, *method, unwanted),
            Action::Key { window, keys, times } => {
                let shortcut = shortcut(keys).ok_or(Fault::INVALID)?;
                let top = window.as_deref().map(Top::find).transpose()?;
                match &top {
                    Some(top) => ready(top)?,
                    None if shortcut.held.contains(&WIN) => {}
                    None => return Err(Fault::INVALID),
                }
                self.begin(ask, top.as_ref(), true, unwanted)?;
                match &top {
                    Some(top) => self.hands.bring(top, unwanted)?,
                    None => no_admin()?,
                }
                self.hands.shortcut(&shortcut, *times, top.as_ref(), unwanted)?;
                Ok(Done {
                    method: Some(Method::Real),
                    ..Done::new(top.map(|top| top.app()), Outcome::Nothing)
                })
            }
            Action::Scroll {
                target,
                direction,
                amount,
                method,
            } => self.scroll(ask, target, *direction, *amount, *method, unwanted),
            Action::Drag { from, to, hold } => {
                let mut aims = [
                    self.aim(owner, from, Act::HeldClick, Method::Real)?,
                    self.aim(owner, to, Act::HeldClick, Method::Real)?,
                ];
                self.begin(ask, Some(&aims[0].top), true, unwanted)?;
                let (automation, hands) = self.tools()?;
                hands.bring_for(&aims[0], unwanted)?;
                for aim in &mut aims {
                    aim.check(automation)?;
                }
                hands.drag(&aims, hold, unwanted)?;
                Ok(done(&aims[..1]))
            }
            Action::Hover { target } => {
                let mut aim = self.aim(owner, target, Act::HeldClick, Method::Real)?;
                self.begin(ask, Some(&aim.top), true, unwanted)?;
                let (automation, hands) = self.tools()?;
                hands.bring_for(&aim, unwanted)?;
                aim.check(automation)?;
                let spot = aim.spot()?;
                hands.through((spot, spot), |hands| hands.point_at(&aim, unwanted))?;
                Ok(done(&[aim]))
            }
            Action::Open { program, arguments } => {
                self.begin(ask, None, false, unwanted)?;
                let windows = self.open(program, arguments, unwanted)?;
                self.remember(owner, &windows);
                Ok(Done::new(windows.first().map(|window| window.app.clone()), Outcome::Opened { windows }))
            }
            Action::Window { window, change } => self.change(ask, window, *change, unwanted),
            Action::ReadClipboard => {
                self.begin(ask, None, false, unwanted)?;
                Ok(Done::new(None, clipboard::read()?))
            }
            Action::WriteClipboard { content } => {
                self.begin(ask, None, false, unwanted)?;
                clipboard::write(content, unwanted)?;
                Ok(Done::new(None, Outcome::Nothing))
            }
            Action::Notify { title, text } => {
                self.begin(ask, None, false, unwanted)?;
                if !self.icon.notify(title, text) {
                    return Err(Fault::BUSY);
                }
                Ok(Done::new(None, Outcome::Nothing))
            }
            _ => Err(Fault::INVALID),
        }
    }

    fn announce(&self, key: &str) -> Result<(), Fault> {
        self.icon.shown();
        let notice = Notice {
            kind: Shown::Viewing,
            key: key.into(),
            app: None,
        };
        if self.icon.announce(&notice) {
            Ok(())
        } else {
            Err(Reason::HelperFailed.into())
        }
    }

    fn begin(&mut self, ask: &Ask<DesktopUse>, top: Option<&Top>, real: bool, unwanted: Unwanted) -> Result<(), Fault> {
        if real {
            self.icon.listen();
        }
        if real && !ask.real {
            return Err(Fault::Real);
        }
        if real && let Some(seconds) = watched().person() {
            no_admin()?;
            return Err(Fault::person(seconds));
        }
        self.show(Notice {
            kind: Shown::Using,
            key: ask.request.name.clone(),
            app: top.map(Top::app_name),
        })?;
        wanted(unwanted)
    }

    fn tools(&mut self) -> Result<(&Automation, &mut Hands), Fault> {
        self.automation()?;
        Ok((self.automation.as_ref().ok_or(Fault::BUSY)?, &mut self.hands))
    }

    fn aim(&mut self, owner: &str, target: &Target, act: Act, asked: Method) -> Result<Aim, Fault> {
        let mut aim = self.find_target(owner, target)?;
        let child = aim.window.map(class).unwrap_or_default();
        aim.kind = kind(&aim.top.class, &child);
        aim.can.edit = is_edit(&child);
        aim.can.fixed = aim.fixed();
        if aim.window.is_none() {
            aim.kind = Kind::Xaml;
        }
        if let Act::Scroll = act {
            return Ok(aim);
        }
        aim.way = choose(aim.kind, act, aim.can, asked).ok_or(Fault::INVALID)?;
        Ok(aim)
    }

    fn find_target(&mut self, owner: &str, target: &Target) -> Result<Aim, Fault> {
        let aim = |top| Aim {
            top,
            place: None,
            element: None,
            node: None,
            spot: None,
            window: None,
            own: false,
            kind: Kind::Classic,
            can: Can::default(),
            way: Way::Real,
        };
        match target {
            Target::Element { id } => {
                let element = self.memory.of(owner).element(id).cloned().ok_or(Reason::StaleElement)?;
                let top = Top::find(&element.window)?;
                ready(&top)?;
                let node = self.automation()?.again(&element)?;
                let mut aim = Aim {
                    element: Some(element),
                    ..aim(top)
                };
                let comes = elements::comes_into_view(&node);
                if !aim.stands(node) && !comes {
                    return Err(Reason::StaleElement.into());
                }
                Ok(aim)
            }
            Target::Point { window, x, y } => {
                let top = Top::find(window)?;
                ready(&top)?;
                let place = top.place();
                if self.memory.of(owner).place(window) != Some(place) {
                    return Err(Reason::WindowMoved.into());
                }
                let spot = (*x, *y);
                let inside = overlap(
                    Rect {
                        x: *x,
                        y: *y,
                        width: 1,
                        height: 1,
                    },
                    place,
                );
                let uncovered = part_of(at(spot).1, &top);
                if inside.is_none() && !uncovered {
                    return Err(Fault::INVALID);
                }
                let node = if uncovered { self.automation()?.at(spot) } else { None };
                Ok(Aim {
                    place: Some(place),
                    can: node.as_ref().map(elements::can).unwrap_or_default(),
                    node,
                    spot: Some(spot),
                    window: Some(post::receiver(&top, spot)),
                    ..aim(top)
                })
            }
            Target::Focus { window } => {
                let top = Top::find(window)?;
                ready(&top)?;
                Ok(Aim {
                    window: post::focused(&top),
                    ..aim(top)
                })
            }
        }
    }

    fn write(&mut self, ask: &Ask<DesktopUse>, fields: &[Field], clear: bool, enter: bool, method: Method, unwanted: Unwanted) -> Result<Done, Fault> {
        let act = if clear { Act::Replace { enter } } else { Act::Append };
        let mut aims = Vec::new();
        let (mut real, mut lines) = (0, 0);
        for field in fields {
            let text: Vec<char> = field.text.replace("\r\n", "\n").replace('\r', "\n").chars().collect();
            let aim = self.aim(&ask.request.owner, &field.target, act, method)?;
            match aim.way {
                Way::Real => real += text.len(),
                Way::Message if aim.kind == Kind::Drawn => lines += text.iter().filter(|&&character| character == '\n').count(),
                _ => {}
            }
            aims.push((aim, text));
        }
        if real > REAL_TEXT || lines > LINES {
            return Err(Fault::LARGE);
        }
        self.begin(
            ask,
            aims.first().map(|(aim, _)| &aim.top),
            aims.iter().any(|(aim, _)| aim.way == Way::Real),
            unwanted,
        )?;
        let (automation, hands) = self.tools()?;
        let mut typed = 0;
        for (aim, text) in &mut aims {
            let mut write = || {
                if aim.way == Way::Real {
                    hands.bring_for(aim, unwanted)?;
                }
                aim.check(automation)?;
                if aim.fixed() {
                    return Err(Fault::INVALID);
                }
                wanted(unwanted)?;
                if aim.way == Way::Real {
                    hands.go_to(automation, aim, unwanted)?;
                    return hands.write(aim, text, clear, enter, &mut typed, unwanted);
                }
                hands.guarded(Some(&Top::new(aim.top.handle)), SETTLE, || fill(aim, text, clear, enter, &mut typed, unwanted))
            };
            let result = write();
            if let Err(mut fault) = result {
                if let Fault::Refused(refusal) = &mut fault {
                    refusal.typed = Some(typed);
                }
                return Err(fault);
            }
        }
        let aims: Vec<Aim> = aims.into_iter().map(|(aim, _)| aim).collect();
        Ok(done(&aims))
    }

    fn scroll(&mut self, ask: &Ask<DesktopUse>, target: &Target, direction: Direction, amount: u8, method: Method, unwanted: Unwanted) -> Result<Done, Fault> {
        let mut aim = self.aim(&ask.request.owner, target, Act::Scroll, method)?;
        if let Target::Focus { .. } = target {
            let middle = center(aim.top.place());
            aim.spot = Some(middle);
            aim.window = Some(post::receiver(&aim.top, middle));
            aim.kind = kind(&aim.top.class, &aim.window.map(class).unwrap_or_default());
            aim.node = if part_of(at(middle).1, &aim.top) {
                self.automation()?.at(middle)
            } else {
                None
            };
        }
        let scrolling = match &aim.node {
            Some(node) => self.automation()?.scrolling(node, direction),
            None => None,
        };
        aim.can.scroll = scrolling.is_some();
        aim.way = choose(aim.kind, Act::Scroll, aim.can, method).ok_or(Fault::INVALID)?;
        self.begin(ask, Some(&aim.top), aim.way == Way::Real, unwanted)?;
        let (automation, hands) = self.tools()?;
        if aim.way == Way::Real {
            hands.bring_for(&aim, unwanted)?;
        }
        aim.check(automation)?;
        wanted(unwanted)?;
        match (aim.way, &scrolling) {
            (Way::Real, _) => {
                let spot = aim.spot()?;
                hands.through((spot, spot), |hands| {
                    hands.point_at(&aim, unwanted)?;
                    (0..amount).try_for_each(|_| {
                        hands.step(unwanted, || {
                            lands(&aim.top)?;
                            input::send(&input::wheel(direction))
                        })
                    })
                })?;
            }
            (Way::Accessibility, Some(node)) => hands.guarded(Some(&aim.top), SETTLE, || elements::scroll(node, direction, amount, unwanted))?,
            _ => hands.guarded(Some(&aim.top), SETTLE, || post::scroll(aim.window()?, aim.spot()?, direction, amount))?,
        }
        Ok(done(&[aim]))
    }

    fn change(&mut self, ask: &Ask<DesktopUse>, id: &str, change: Change, unwanted: Unwanted) -> Result<Done, Fault> {
        let top = Top::find(id)?;
        if top.admin() {
            return Err(Fault::admin(&top));
        }
        if top.hung() {
            return Err(Reason::NotResponding.into());
        }
        let front = change == Change::Front;
        self.begin(ask, Some(&top), front, unwanted)?;
        let show = |how| match unsafe { ShowWindowAsync(top.handle, how) } {
            0 => Err(Fault::BUSY),
            _ => Ok(()),
        };
        let app = top.app();
        if front {
            if top.minimized() {
                show(SW_SHOWNOACTIVATE)?;
                sleep(SETTLE);
            }
            self.hands.bring(&top, unwanted)?;
            return Ok(Done::new(Some(app), Outcome::Nothing));
        }
        self.hands.guarded(Some(&top), SETTLE, || {
            wanted(unwanted)?;
            match change {
                Change::Front => Ok(()),
                Change::Minimize => show(SW_SHOWMINNOACTIVE),
                Change::Maximize => show(SW_SHOWMAXIMIZED),
                Change::Restore => show(SW_SHOWNOACTIVATE),
                Change::Close => match unsafe { PostMessageW(top.handle, WM_CLOSE, 0, 0) } {
                    0 => Err(Fault::BUSY),
                    _ => Ok(()),
                },
                Change::Move { x, y, size } => put(&top, (x, y), size),
            }
        })?;
        Ok(Done::new(Some(app), Outcome::Nothing))
    }

    fn open(&mut self, program: &str, arguments: &str, unwanted: Unwanted) -> Result<Vec<Window>, Fault> {
        let before: Vec<HWND> = listed().iter().map(|top| top.handle).collect();
        let new = || listed().into_iter().filter(|top| !before.contains(&top.handle)).collect::<Vec<_>>();
        self.hands.guarded(None, OPENED, || {
            let end = Instant::now() + OPENING;
            open::start(program, arguments, end, unwanted)?;
            while new().is_empty() && Instant::now() < end && !unwanted() {
                sleep(LOOK);
            }
            Ok::<_, Fault>(())
        })?;
        let front = unsafe { GetForegroundWindow() };
        Ok(new().iter().map(|top| top.shown(front)).collect())
    }

    fn remember(&mut self, owner: &str, windows: &[Window]) {
        for window in windows {
            self.memory.of(owner).saw(&window.id, window.place);
        }
    }
}

fn done(aims: &[Aim]) -> Done {
    let first = aims.first();
    Done {
        method: aims.iter().map(|aim| aim.way).max().map(Method::from),
        role: first.and_then(|aim| aim.node.as_ref()).map(|node| elements::role(node).into()),
        ..Done::new(first.map(|aim| aim.top.app()), Outcome::Nothing)
    }
}

fn fill(aim: &Aim, text: &[char], clear: bool, enter: bool, typed: &mut u32, unwanted: Unwanted) -> Result<(), Fault> {
    if (aim.kind == Kind::Drawn || !aim.own)
        && let (Some(window), Some(spot)) = (aim.window, aim.spot)
        && (aim.way == Way::Message || enter)
    {
        post::click(window, spot, Button::Left, 1)?;
        sleep(SCROLLED);
    }
    if aim.way == Way::Accessibility {
        elements::set(aim.node()?, &text.iter().collect::<String>())?;
        *typed += text.len() as u32;
    } else {
        if clear {
            post::clear(aim.window()?)?;
        } else if let Some(field) = aim.field() {
            post::go_to_end(field)?;
        }
        if aim.kind == Kind::Drawn {
            let read = || aim.node.as_ref().and_then(elements::value);
            let one_line = aim.node.as_ref().is_some_and(elements::one_line);
            post::lines(aim.window()?, text, typed, one_line, read, unwanted)?;
        } else {
            post::text(aim.window()?, text, typed, unwanted)?;
        }
    }
    if enter { post::enter(aim.window()?) } else { Ok(()) }
}

fn put(top: &Top, (x, y): (i32, i32), size: Option<(u32, u32)>) -> Result<(), Fault> {
    if unsafe { IsZoomed(top.handle) != 0 } || top.minimized() {
        unsafe { ShowWindow(top.handle, SW_SHOWNOACTIVATE) };
    }
    let (seen, whole) = (top.place(), top.whole());
    let (width, height) = size.unwrap_or((seen.width, seen.height));
    let width = width.saturating_add(whole.width.saturating_sub(seen.width)).min(i32::MAX as u32);
    let height = height.saturating_add(whole.height.saturating_sub(seen.height)).min(i32::MAX as u32);
    let (x, y) = (x.saturating_sub(seen.x - whole.x), y.saturating_sub(seen.y - whole.y));
    let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
    let moved = unsafe { SetWindowPos(top.handle, std::ptr::null_mut(), x, y, width as i32, height as i32, flags) };
    if moved == 0 { Err(Fault::BUSY) } else { Ok(()) }
}

fn screen() -> Rect {
    let metric = |index| unsafe { GetSystemMetrics(index) };
    Rect {
        x: metric(SM_XVIRTUALSCREEN),
        y: metric(SM_YVIRTUALSCREEN),
        width: metric(SM_CXVIRTUALSCREEN).max(0) as u32,
        height: metric(SM_CYVIRTUALSCREEN).max(0) as u32,
    }
}

fn code(modifier: Modifier) -> u16 {
    match modifier {
        Modifier::Ctrl => CTRL,
        Modifier::Shift => SHIFT,
        Modifier::Alt => ALT,
    }
}

impl Hands {
    fn bring_for(&mut self, aim: &Aim, unwanted: Unwanted) -> Result<(), Fault> {
        aim.stays()?;
        self.bring(&aim.top, unwanted)
    }

    fn point_at(&mut self, aim: &Aim, unwanted: Unwanted) -> Result<(), Fault> {
        let spot = aim.spot()?;
        self.bring(&aim.top, unwanted)?;
        reaches(&aim.top, spot)?;
        self.move_to(spot, unwanted)
    }

    fn hold(&mut self, codes: &[u16], unwanted: Unwanted) -> Result<(), Fault> {
        if codes.is_empty() {
            return Ok(());
        }
        self.step(unwanted, || codes.iter().try_for_each(|&code| input::hold(input::press(code))))
    }

    fn click(&mut self, aim: &Aim, button: Button, count: u8, hold: &[Modifier], unwanted: Unwanted) -> Result<(), Fault> {
        let spot = aim.spot()?;
        self.through((spot, spot), |hands| hands.click_there(aim, button, count, hold, unwanted))
    }

    fn click_there(&mut self, aim: &Aim, button: Button, count: u8, hold: &[Modifier], unwanted: Unwanted) -> Result<(), Fault> {
        self.point_at(aim, unwanted)?;
        let hold: Vec<u16> = hold.iter().map(|&modifier| code(modifier)).collect();
        self.hold(&hold, unwanted)?;
        for _ in 0..count {
            self.step(unwanted, || {
                lands(&aim.top)?;
                input::send(&input::button(button))
            })?;
        }
        if hold.is_empty() {
            return Ok(());
        }
        self.let_up(unwanted)
    }

    fn let_up(&mut self, unwanted: Unwanted) -> Result<(), Fault> {
        self.step(unwanted, input::release)
    }

    fn go_to(&mut self, automation: &Automation, aim: &Aim, unwanted: Unwanted) -> Result<(), Fault> {
        match aim.spot {
            Some(_) => self.click(aim, Button::Left, 1, &[], unwanted)?,
            None => self.bring(&aim.top, unwanted)?,
        }
        if aim.element.is_none() {
            return Ok(());
        }
        let node = aim.node()?;
        let arrives = || {
            let end = Instant::now() + FRONT;
            while !automation.has_keyboard(node) {
                if Instant::now() >= end {
                    return false;
                }
                sleep(LOOK);
            }
            true
        };
        if arrives() {
            return Ok(());
        }
        wanted(unwanted)?;
        if let Some(seconds) = watched().person() {
            return Err(Fault::person(seconds));
        }
        let _ = elements::focus(node);
        if arrives() { Ok(()) } else { Err(Reason::NotInFront.into()) }
    }

    fn write(&mut self, aim: &Aim, text: &[char], clear: bool, enter: bool, typed: &mut u32, unwanted: Unwanted) -> Result<(), Fault> {
        let top = &aim.top;
        if clear {
            if let Some(field) = aim.field() {
                post::select_all(field)?;
            } else {
                let all = Shortcut {
                    held: vec![CTRL],
                    key: Key::Code(b'A'.into()),
                };
                self.shortcut(&all, 1, Some(top), unwanted)?;
            }
            self.tap(top, DELETE, unwanted)?;
        } else if let Some(field) = aim.field() {
            post::go_to_end(field)?;
        }
        for part in text.chunks(LETTERS) {
            self.step(unwanted, || {
                in_front(top)?;
                input::send(&input::text(part))
            })?;
            *typed += part.len() as u32;
        }
        if enter { self.tap(top, ENTER, unwanted) } else { Ok(()) }
    }

    fn tap(&mut self, top: &Top, code: u16, unwanted: Unwanted) -> Result<(), Fault> {
        self.step(unwanted, || {
            in_front(top)?;
            input::send(&input::press(code))
        })
    }

    fn shortcut(&mut self, shortcut: &Shortcut, times: u8, top: Option<&Top>, unwanted: Unwanted) -> Result<(), Fault> {
        let mut held = shortcut.held.clone();
        let key = match shortcut.key {
            Key::Code(code) => code,
            Key::Character(character) => {
                let (code, with) = key_for(character).ok_or(Fault::INVALID)?;
                held.extend(with.into_iter().filter(|code| !shortcut.held.contains(code)));
                code
            }
        };
        self.hold(&held, unwanted)?;
        let front = unsafe { GetForegroundWindow() };
        for _ in 0..times {
            self.step(unwanted, || {
                if let Some(top) = top {
                    in_front(top)?;
                    if unsafe { GetForegroundWindow() } != front {
                        return Err(Reason::NotInFront.into());
                    }
                }
                input::send(&input::press(key))
            })?;
        }
        if held.is_empty() {
            return Ok(());
        }
        self.let_up(unwanted)
    }

    fn drag(&mut self, aims: &[Aim; 2], hold: &[Modifier], unwanted: Unwanted) -> Result<(), Fault> {
        let way = (aims[0].spot()?, aims[1].spot()?);
        self.through(way, |hands| hands.drag_there(aims, way, hold, unwanted))
    }

    fn drag_there(&mut self, [from, to]: &[Aim; 2], (start, end): notice::Way, hold: &[Modifier], unwanted: Unwanted) -> Result<(), Fault> {
        self.point_at(from, unwanted)?;
        reaches(&to.top, end)?;
        let codes: Vec<u16> = hold.iter().map(|&modifier| code(modifier)).collect();
        self.hold(&codes, unwanted)?;
        self.step(unwanted, || {
            lands(&from.top)?;
            input::hold(input::button(Button::Left))
        })?;
        (1..=STEPS).try_for_each(|step| {
            let part = |from: i32, to: i32| from + ((i64::from(to) - i64::from(from)) * i64::from(step) / i64::from(STEPS)) as i32;
            let spot = (part(start.0, end.0), part(start.1, end.1));
            self.move_to(spot, unwanted)
        })?;
        self.step(unwanted, || {
            reaches(&to.top, cursor())?;
            input::release()
        })
    }
}

fn key_for(character: char) -> Option<(u16, Vec<u16>)> {
    let mut units = [0; 2];
    let [unit] = character.encode_utf16(&mut units) else { return None };
    let found = unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut());
        VkKeyScanExW(*unit, GetKeyboardLayout(thread))
    };
    let (code, held) = (found as u16 & 0xff, found as u16 >> 8);
    let known = [(1, SHIFT), (2, CTRL), (4, ALT)];
    (found != -1 && held < 8).then(|| (code, known.iter().filter(|(bit, _)| held & bit != 0).map(|(_, code)| *code).collect()))
}
