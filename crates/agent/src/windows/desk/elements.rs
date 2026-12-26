//! The elements of a window, read through UI Automation on a thread that has no window.
//!
//! The tree is read one level at a time, each with everything a row needs. Asking for a whole tree at once can hang an
//! Electron program. Limits end a reading early (desk/rows.rs). Menus and lists that belong to the window and are open
//! follow it. A browser builds its tree only once somebody reads it, so without a document yet it is read twice,
//! in the time of one reading. A search for text (`has`) wants it in lower case and answers `None` when not all of the
//! window could be searched.
//!
//! An element that was read stays reachable. Before it is used it is asked again, and is stale when it does not answer
//! or has become something else, as the rows of a list do when it scrolls.
//!
//! A list row in a classic window opens what it stands for when it is pressed, so there `press` selects first. A notch
//! of the wheel is three lines. `can` leaves `scroll` and `edit` to its caller, since they depend on more than the
//! element. A web page says that it is read-only, but what one types there may have a use, so only elements that are
//! there for text count as `fixed`.
//!
//! By default every use of an element first gives it the focus. That is right in the window in front, where a form may
//! only take what was typed once its field loses the focus. Behind it Windows would wait two seconds for nothing each
//! time, so `focuses` switches it off there.
//!
//! The calls take addresses of locals or none at all.

use std::thread::sleep;
use std::time::{Duration, Instant};

use rokan_collect::desktop::{Direction, Elements, Reason, Rect};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::core::{BSTR, Interface};

use super::windows::{Top, class, popups};
use super::{Fault, Unwanted};
use crate::desk::choose::{Can, Kind, is_edit};
use crate::desk::rows::{Facts, Reading, contains};
use crate::windows::install::random;

const CONNECT: u32 = 2000;
const CALL: u32 = 5000;
const BUILD: Duration = Duration::from_millis(500);
const PARENTS: usize = 20;
const LINES: u32 = 3;
const FIND: Duration = Duration::from_secs(3);
const PROPERTIES: [UIA_PROPERTY_ID; 23] = [
    UIA_NamePropertyId,
    UIA_ControlTypePropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_IsOffscreenPropertyId,
    UIA_IsEnabledPropertyId,
    UIA_IsPasswordPropertyId,
    UIA_HasKeyboardFocusPropertyId,
    UIA_ProcessIdPropertyId,
    UIA_NativeWindowHandlePropertyId,
    UIA_IsInvokePatternAvailablePropertyId,
    UIA_IsTogglePatternAvailablePropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId,
    UIA_IsExpandCollapsePatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId,
    UIA_IsScrollPatternAvailablePropertyId,
    UIA_IsScrollItemPatternAvailablePropertyId,
    UIA_ScrollVerticallyScrollablePropertyId,
    UIA_ScrollHorizontallyScrollablePropertyId,
    UIA_ToggleToggleStatePropertyId,
    UIA_SelectionItemIsSelectedPropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId,
    UIA_ValueValuePropertyId,
    UIA_ValueIsReadOnlyPropertyId,
];

pub(super) struct Automation {
    api: IUIAutomation,
    ask: IUIAutomationCacheRequest,
    shown: IUIAutomationCondition,
}

#[derive(Clone)]
pub(super) struct Element {
    node: IUIAutomationElement,
    pub window: String,
    process: i32,
    pub role: &'static str,
    name: String,
}

impl Automation {
    pub(super) fn open() -> Result<Self, Fault> {
        unsafe {
            let api: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            let limits: IUIAutomation2 = api.cast()?;
            limits.SetConnectionTimeout(CONNECT)?;
            limits.SetTransactionTimeout(CALL)?;
            let ask = api.CreateCacheRequest()?;
            for property in PROPERTIES {
                ask.AddProperty(property)?;
            }
            let shown = api.ControlViewCondition()?;
            Ok(Self { api, ask, shown })
        }
    }

    pub(super) fn focuses(&self, on: bool) -> windows::core::Result<()> {
        unsafe { self.api.cast::<IUIAutomation2>()?.SetAutoSetFocus(on) }
    }

    pub(super) fn read(&self, top: &Top, web: bool, unwanted: Unwanted) -> Result<(String, Elements, Vec<Element>), Fault> {
        let browser = ["Chrome_WidgetWin_", "MozillaWindowClass"].iter().any(|class| top.class.starts_with(class));
        let start = Instant::now();
        let mut read = self.walk(top, web, start, unwanted)?;
        if browser && !read.document && read.reading.is_complete() {
            sleep(BUILD);
            let again = self.walk(top, web, start, unwanted)?;
            if again.document || again.found.len() >= read.found.len() {
                read = again;
            }
        }
        let (id, elements) = read.reading.finish();
        Ok((id, elements, read.found))
    }

    fn walk(&self, top: &Top, web: bool, start: Instant, unwanted: Unwanted) -> Result<Walk, Fault> {
        let mut id = random()?;
        id.truncate(8);
        let mut walk = Walk {
            reading: Reading::new(id, start),
            found: Vec::new(),
            document: false,
        };
        let window = top.id();
        let mut left = vec![(self.window(top)?, 0, 0)];
        if !web {
            left.extend(popups(top).iter().filter_map(|popup| Some((self.window(popup).ok()?, 1, 1))));
            left.reverse();
        }
        while let Some((node, depth, under)) = left.pop() {
            if unwanted() {
                return Err(Fault::BUSY);
            }
            if !walk.reading.goes_on(Instant::now(), depth) {
                break;
            }
            let facts = facts(&node);
            if facts.offscreen && depth > 0 {
                continue;
            }
            let document = facts.role == "document";
            let page = web && !walk.document;
            if page && document {
                left.clear();
            }
            walk.document |= document;
            let mut under = under;
            if !page || document {
                let element = Element {
                    node: node.clone(),
                    window: window.clone(),
                    process: number(&node, UIA_ProcessIdPropertyId),
                    role: facts.role,
                    name: facts.name.clone(),
                };
                if walk.reading.list(facts, under) {
                    walk.found.push(element);
                    under += 1;
                }
            }
            match self.children(&node) {
                Ok(children) => left.extend(children.into_iter().rev().map(|child| (child, depth + 1, under))),
                Err(error) if error.code().0 as u32 == UIA_E_TIMEOUT => {
                    walk.reading.give_up();
                    break;
                }
                Err(_) => {}
            }
        }
        Ok(walk)
    }

    pub(super) fn has(&self, top: &Top, text: &str, unwanted: Unwanted) -> Result<Option<bool>, Fault> {
        let end = Instant::now() + FIND;
        let mut left = vec![self.window(top)?];
        let popups = popups(top);
        left.extend(popups.iter().filter_map(|popup| self.window(popup).ok()));
        left.reverse();
        let mut complete = left.len() == popups.len() + 1;
        while let Some(node) = left.pop() {
            if unwanted() || Instant::now() >= end {
                return Ok(None);
            }
            let facts = facts(&node);
            let value = facts.value.filter(|_| !facts.password).unwrap_or_default();
            if contains(&facts.name, text) || contains(&value, text) {
                return Ok(Some(true));
            }
            match self.children(&node) {
                Ok(children) => left.extend(children.into_iter().rev()),
                Err(_) => complete = false,
            }
        }
        Ok(complete.then_some(false))
    }

    pub(super) fn again(&self, element: &Element) -> Result<IUIAutomationElement, Fault> {
        let node = unsafe { element.node.BuildUpdatedCache(&self.ask) }?;
        let name = unsafe { node.CachedName() }.map(|name| name.to_string()).unwrap_or_default();
        let same = number(&node, UIA_ProcessIdPropertyId) == element.process && self::role(&node) == element.role && name == element.name;
        if same { Ok(node) } else { Err(Reason::StaleElement.into()) }
    }

    pub(super) fn has_keyboard(&self, node: &IUIAutomationElement) -> bool {
        let Ok(focused) = (unsafe { self.api.GetFocusedElementBuildCache(&self.ask) }) else {
            return false;
        };
        std::iter::successors(Some(focused), |node| self.parent(node))
            .take(PARENTS)
            .any(|around| unsafe { self.api.CompareElements(&around, node) }.is_ok_and(|same| same.as_bool()))
    }

    pub(super) fn at(&self, (x, y): (i32, i32)) -> Option<IUIAutomationElement> {
        let node = unsafe { self.api.ElementFromPointBuildCache(POINT { x, y }, &self.ask) }.ok()?;
        if !matches!(role(&node), "text" | "image") || can(&node).press {
            return Some(node);
        }
        self.parent(&node).filter(|parent| can(parent).press).or(Some(node))
    }

    pub(super) fn scrolling(&self, node: &IUIAutomationElement, direction: Direction) -> Option<IUIAutomationElement> {
        let property = match direction {
            Direction::Up | Direction::Down => UIA_ScrollVerticallyScrollablePropertyId,
            Direction::Left | Direction::Right => UIA_ScrollHorizontallyScrollablePropertyId,
        };
        let around = std::iter::successors(Some(node.clone()), |node| self.parent(node));
        around
            .take(PARENTS)
            .find(|node| flag(node, UIA_IsScrollPatternAvailablePropertyId) && flag(node, property))
    }

    fn parent(&self, node: &IUIAutomationElement) -> Option<IUIAutomationElement> {
        unsafe { self.api.ControlViewWalker().ok()?.GetParentElementBuildCache(node, &self.ask) }.ok()
    }

    fn window(&self, top: &Top) -> Result<IUIAutomationElement, Fault> {
        Ok(unsafe { self.api.ElementFromHandleBuildCache(HWND(top.handle), &self.ask) }?)
    }

    fn children(&self, node: &IUIAutomationElement) -> windows::core::Result<Vec<IUIAutomationElement>> {
        unsafe {
            let children = node.FindAllBuildCache(TreeScope_Children, &self.shown, &self.ask)?;
            (0..children.Length()?).map(|at| children.GetElement(at)).collect()
        }
    }
}

struct Walk {
    reading: Reading,
    found: Vec<Element>,
    document: bool,
}

fn facts(node: &IUIAutomationElement) -> Facts {
    let has = |property| flag(node, property);
    let mut states = Vec::new();
    if !has(UIA_IsEnabledPropertyId) {
        states.push("disabled");
    }
    let toggles = has(UIA_IsTogglePatternAvailablePropertyId);
    if toggles {
        let state = number(node, UIA_ToggleToggleStatePropertyId);
        let known = [(ToggleState_On, "checked"), (ToggleState_Off, "unchecked")];
        states.push(known.iter().find(|(known, _)| known.0 == state).map_or("mixed", |(_, word)| word));
    }
    let selects = has(UIA_IsSelectionItemPatternAvailablePropertyId);
    if selects && has(UIA_SelectionItemIsSelectedPropertyId) {
        states.push("selected");
    }
    let expands = has(UIA_IsExpandCollapsePatternAvailablePropertyId);
    if expands {
        let state = number(node, UIA_ExpandCollapseExpandCollapseStatePropertyId);
        let known = [
            (ExpandCollapseState_Collapsed, "collapsed"),
            (ExpandCollapseState_Expanded, "expanded"),
            (ExpandCollapseState_PartiallyExpanded, "expanded"),
        ];
        states.extend(known.iter().find(|(known, _)| known.0 == state).map(|(_, word)| *word));
    }
    let valued = has(UIA_IsValuePatternAvailablePropertyId);
    let fixed = has(UIA_ValueIsReadOnlyPropertyId);
    let role = role(node);
    if valued && fixed && role == "edit" {
        states.push("readonly");
    }
    if has(UIA_HasKeyboardFocusPropertyId) {
        states.push("focused");
    }
    Facts {
        role,
        name: unsafe { node.CachedName() }.map(|name| name.to_string()).unwrap_or_default(),
        value: valued
            .then(|| property(node, UIA_ValueValuePropertyId))
            .flatten()
            .and_then(|value| BSTR::try_from(&value).ok())
            .map(|value| value.to_string())
            .filter(|value| !value.is_empty()),
        password: has(UIA_IsPasswordPropertyId),
        offscreen: has(UIA_IsOffscreenPropertyId),
        operable: has(UIA_IsInvokePatternAvailablePropertyId) || toggles || selects || expands || valued && !fixed,
        states,
        place: place(node),
    }
}

pub(super) fn can(node: &IUIAutomationElement) -> Can {
    let has = |property| flag(node, property);
    let select = has(UIA_IsSelectionItemPatternAvailablePropertyId);
    let (valued, read_only) = (has(UIA_IsValuePatternAvailablePropertyId), has(UIA_ValueIsReadOnlyPropertyId));
    Can {
        press: select
            || has(UIA_IsInvokePatternAvailablePropertyId)
            || has(UIA_IsTogglePatternAvailablePropertyId)
            || has(UIA_IsExpandCollapsePatternAvailablePropertyId),
        select,
        value: valued && !read_only,
        fixed: !has(UIA_IsEnabledPropertyId) || valued && read_only && is_field(node),
        ..Can::default()
    }
}

fn is_field(node: &IUIAutomationElement) -> bool {
    role(node) == "edit" || own_window(node).is_some_and(|window| is_edit(&class(window)))
}

pub(super) fn press(node: &IUIAutomationElement, kind: Kind) -> windows::core::Result<()> {
    let has = |property| flag(node, property);
    let selects = has(UIA_IsSelectionItemPatternAvailablePropertyId);
    unsafe {
        if selects && kind == Kind::Classic {
            node.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)?
                .Select()
        } else if has(UIA_IsInvokePatternAvailablePropertyId) {
            node.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke()
        } else if has(UIA_IsTogglePatternAvailablePropertyId) {
            node.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)?.Toggle()
        } else if selects {
            node.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)?
                .Select()
        } else {
            let pattern: IUIAutomationExpandCollapsePattern = node.GetCurrentPatternAs(UIA_ExpandCollapsePatternId)?;
            if pattern.CurrentExpandCollapseState()? == ExpandCollapseState_Collapsed {
                pattern.Expand()
            } else {
                pattern.Collapse()
            }
        }
    }
}

pub(super) fn add(node: &IUIAutomationElement) -> windows::core::Result<()> {
    unsafe {
        node.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)?
            .AddToSelection()
    }
}

pub(super) fn set(node: &IUIAutomationElement, text: &str) -> windows::core::Result<()> {
    unsafe {
        node.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)?
            .SetValue(&BSTR::from(text))
    }
}

pub(super) fn value(node: &IUIAutomationElement) -> Option<String> {
    if !flag(node, UIA_IsValuePatternAvailablePropertyId) {
        return None;
    }
    let value = unsafe { node.GetCurrentPropertyValue(UIA_ValueValuePropertyId) }.ok()?;
    BSTR::try_from(&value).ok().map(|value| value.to_string())
}

pub(super) fn one_line(node: &IUIAutomationElement) -> bool {
    unsafe { node.CurrentAriaProperties() }.is_ok_and(|properties| properties.to_string().split(';').any(|property| property == "multiline=false"))
}

pub(super) fn scroll(node: &IUIAutomationElement, direction: Direction, amount: u8, unwanted: Unwanted) -> Result<(), Fault> {
    let (across, down) = match direction {
        Direction::Up => (ScrollAmount_NoAmount, ScrollAmount_SmallDecrement),
        Direction::Down => (ScrollAmount_NoAmount, ScrollAmount_SmallIncrement),
        Direction::Left => (ScrollAmount_SmallDecrement, ScrollAmount_NoAmount),
        Direction::Right => (ScrollAmount_SmallIncrement, ScrollAmount_NoAmount),
    };
    let pattern: IUIAutomationScrollPattern = unsafe { node.GetCurrentPatternAs(UIA_ScrollPatternId) }?;
    for _ in 0..u32::from(amount) * LINES {
        if unwanted() {
            return Err(Fault::BUSY);
        }
        unsafe { pattern.Scroll(across, down) }?;
    }
    Ok(())
}

pub(super) fn show(node: &IUIAutomationElement) -> windows::core::Result<bool> {
    if !hidden(node) || !comes_into_view(node) {
        return Ok(false);
    }
    unsafe {
        node.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)?
            .ScrollIntoView()
    }?;
    Ok(true)
}

pub(super) fn hidden(node: &IUIAutomationElement) -> bool {
    flag(node, UIA_IsOffscreenPropertyId)
}

pub(super) fn comes_into_view(node: &IUIAutomationElement) -> bool {
    flag(node, UIA_IsScrollItemPatternAvailablePropertyId)
}

pub(super) fn focus(node: &IUIAutomationElement) -> windows::core::Result<()> {
    unsafe { node.SetFocus() }
}

pub(super) fn own_window(node: &IUIAutomationElement) -> Option<windows_sys::Win32::Foundation::HWND> {
    let window = unsafe { node.CachedNativeWindowHandle() }.ok()?;
    (!window.is_invalid()).then_some(window.0)
}

pub(super) fn role(node: &IUIAutomationElement) -> &'static str {
    crate::desk::rows::role(number(node, UIA_ControlTypePropertyId))
}

pub(super) fn place(node: &IUIAutomationElement) -> Rect {
    let area = unsafe { node.CachedBoundingRectangle() }.unwrap_or_default();
    Rect {
        x: area.left,
        y: area.top,
        width: area.right.saturating_sub(area.left).max(0) as u32,
        height: area.bottom.saturating_sub(area.top).max(0) as u32,
    }
}

fn property(node: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Option<VARIANT> {
    unsafe { node.GetCachedPropertyValue(id) }.ok()
}

fn flag(node: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> bool {
    property(node, id).and_then(|value| bool::try_from(&value).ok()).unwrap_or(false)
}

fn number(node: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> i32 {
    property(node, id).and_then(|value| i32::try_from(&value).ok()).unwrap_or(0)
}

#[cfg(test)]
#[test]
fn a_search_cut_short_does_not_say_that_nothing_is_there() {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let automation = Automation::open().unwrap_or_else(|_| panic!("no UI Automation"));
    let top = Top::new(unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetDesktopWindow() });
    let found = automation.has(&top, "no such text", &|| true);
    assert!(matches!(found, Ok(None)));
}
