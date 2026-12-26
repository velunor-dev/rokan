//! The C interface for the native (Swift) views; `include/rokan_term.h` declares every function
//! here and documents the contract, including the safety preconditions of each `unsafe` entry
//! point, which is why `missing_safety_doc` is allowed for this module.
//!
//! Opaque terminal and frame pointers own Arc references. A frame starts with its C header
//! (frame.rs) and outlives the terminal if retained. RokanString owns a boxed byte slice. The
//! waker context crosses threads as usize. The caller must keep it valid.
//!
//! Validate byte arguments even for ignored key fields. Null byte pointers require zero length.
//! Contain panics across the ABI, including a second panic while dropping the first payload.

#![allow(clippy::missing_safety_doc)]

use std::borrow::Cow;
use std::ffi::c_void;
use std::mem;
use std::panic::{self, AssertUnwindSafe};
use std::ptr;
use std::slice;
use std::sync::Arc;

use crate::frame::{Frame, FrameHeader};
use crate::input::{Key, KeyEvent, KeyLocation, KeyState, Mods, MouseAction, MouseButton, MouseEvent, NamedKey};
use crate::interact::{SelectionKind, Side};
use crate::session::{TermSize, Terminal};

pub type RokanTerm = Terminal;

pub type RokanFrame = FrameHeader;

#[repr(C)]
pub struct RokanString {
    pub ptr: *mut u8,
    pub len: usize,
}

#[repr(C)]
pub struct RokanKeyEvent {
    pub named_key: u32,
    pub chars: *const u8,
    pub chars_len: usize,
    pub chars_unmodified: *const u8,
    pub chars_unmodified_len: usize,
    pub text: *const u8,
    pub text_len: usize,
    pub mods: u32,
    pub location: u8,
    pub state: u8,
    pub repeat: u8,
}

#[repr(C)]
pub struct RokanMouseEvent {
    pub button: u8,
    pub action: u8,
    pub col: u16,
    pub row: u16,
    pub mods: u32,
}

const NO_STRING: RokanString = RokanString { ptr: ptr::null_mut(), len: 0 };

pub fn into_raw(terminal: Arc<Terminal>) -> *mut RokanTerm {
    Arc::into_raw(terminal).cast_mut()
}

pub fn named_key(value: u32) -> Option<NamedKey> {
    NamedKey::ALL.iter().copied().find(|key| *key as u32 == value)
}

fn guard<R>(fallback: R, body: impl FnOnce() -> Option<R>) -> R {
    match panic::catch_unwind(AssertUnwindSafe(body)) {
        Ok(result) => result.unwrap_or(fallback),
        Err(payload) => {
            if let Err(again) = panic::catch_unwind(AssertUnwindSafe(|| drop(payload))) {
                mem::forget(again);
            }
            fallback
        }
    }
}

unsafe fn utf8<'a>(ptr: *const u8, len: usize) -> Option<Cow<'a, str>> {
    if ptr.is_null() {
        return (len == 0).then_some(Cow::Borrowed(""));
    }
    Some(String::from_utf8_lossy(unsafe { slice::from_raw_parts(ptr, len) }))
}

fn mods(bits: u32) -> Option<Mods> {
    Mods::from_bits(u8::try_from(bits).ok()?)
}

fn pick<T: Copy>(values: &[T], index: u8) -> Option<T> {
    values.get(usize::from(index)).copied()
}

fn side(value: u8) -> Option<Side> {
    pick(&[Side::Left, Side::Right], value)
}

fn string(value: Option<String>) -> RokanString {
    value.map_or(NO_STRING, |value| {
        let bytes = Box::into_raw(value.into_bytes().into_boxed_slice());
        RokanString {
            ptr: bytes.cast(),
            len: bytes.len(),
        }
    })
}

unsafe fn key_event(event: &RokanKeyEvent) -> Option<KeyEvent> {
    let chars = unsafe { utf8(event.chars, event.chars_len) }?;
    let unmodified = unsafe { utf8(event.chars_unmodified, event.chars_unmodified_len) }?;
    let (key, key_without_mods) = match event.named_key {
        0 => (Key::Character(chars.into_owned()), Key::Character(unmodified.into_owned())),
        value => {
            let named = named_key(value)?;
            (Key::Named(named), Key::Named(named))
        }
    };
    let text = if event.text.is_null() && event.text_len == 0 {
        None
    } else {
        Some(unsafe { utf8(event.text, event.text_len) }?.into_owned())
    };
    Some(KeyEvent {
        key,
        location: pick(
            &[KeyLocation::Standard, KeyLocation::Left, KeyLocation::Right, KeyLocation::Numpad],
            event.location,
        )?,
        mods: mods(event.mods)?,
        state: pick(&[KeyState::Pressed, KeyState::Released], event.state)?,
        repeat: event.repeat != 0,
        text,
        key_without_mods,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_retain(t: *mut RokanTerm) {
    guard((), || (!t.is_null()).then(|| unsafe { Arc::increment_strong_count(t) }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_release(t: *mut RokanTerm) {
    guard((), || (!t.is_null()).then(|| unsafe { Arc::decrement_strong_count(t) }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_acquire(t: *mut RokanTerm) -> *const RokanFrame {
    guard(ptr::null(), || Some(Arc::into_raw(unsafe { t.as_ref() }?.acquire()?).cast()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_is_closed(t: *mut RokanTerm) -> bool {
    guard(false, || Some(unsafe { t.as_ref() }?.is_closed()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_frame_release(f: *const RokanFrame) {
    guard((), || (!f.is_null()).then(|| drop(unsafe { Arc::from_raw(f.cast::<Frame>()) })))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_set_waker(t: *mut RokanTerm, wake: Option<extern "C" fn(*mut c_void)>, ctx: *mut c_void) {
    guard((), || {
        let ctx = ctx as usize;
        let waker = wake.map(|wake| Box::new(move || wake(ctx as *mut c_void)) as Box<dyn Fn() + Send + Sync>);
        unsafe { t.as_ref() }?.set_frame_waker(waker);
        Some(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_fit(width: f64, height: f64, padding: f64, scale: f64, cell_width: f64, cell_height: f64, out: *mut TermSize) -> bool {
    guard(false, || {
        let size = TermSize::fit(width, height, padding, scale, cell_width, cell_height)?;
        if out.is_null() {
            return None;
        }
        unsafe { out.write(size) };
        Some(true)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_resize(t: *mut RokanTerm, cols: u16, rows: u16, cell_w: u16, cell_h: u16) {
    guard((), || {
        unsafe { t.as_ref() }?.resize(TermSize {
            cols,
            rows,
            cell_width: cell_w,
            cell_height: cell_h,
        });
        Some(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_scroll(t: *mut RokanTerm, lines: i32) {
    guard((), || {
        unsafe { t.as_ref() }?.scroll_display(lines);
        Some(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_scroll_to_bottom(t: *mut RokanTerm) {
    guard((), || {
        unsafe { t.as_ref() }?.scroll_to_bottom();
        Some(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_jump_prompt(t: *mut RokanTerm, forward: bool) -> bool {
    guard(false, || Some(unsafe { t.as_ref() }?.jump_prompt(forward)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_key(t: *mut RokanTerm, event: *const RokanKeyEvent) -> bool {
    guard(false, || {
        let event = unsafe { key_event(event.as_ref()?) }?;
        Some(unsafe { t.as_ref() }?.key(&event))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_text(t: *mut RokanTerm, ptr: *const u8, len: usize) -> bool {
    guard(false, || {
        let text = unsafe { utf8(ptr, len) }?;
        Some(unsafe { t.as_ref() }?.text(&text))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_paste(t: *mut RokanTerm, ptr: *const u8, len: usize) -> bool {
    guard(false, || {
        let text = unsafe { utf8(ptr, len) }?;
        Some(unsafe { t.as_ref() }?.paste(&text))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_insert(t: *mut RokanTerm, ptr: *const u8, len: usize) -> bool {
    guard(false, || {
        let text = unsafe { utf8(ptr, len) }?;
        Some(unsafe { t.as_ref() }?.insert(&text))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_typed(t: *mut RokanTerm) -> u64 {
    guard(0, || Some(unsafe { t.as_ref() }?.typed()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_focus(t: *mut RokanTerm, focused: bool) {
    guard((), || {
        unsafe { t.as_ref() }?.focus(focused);
        Some(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_mouse(t: *mut RokanTerm, event: *const RokanMouseEvent) -> bool {
    guard(false, || {
        let event = unsafe { event.as_ref() }?;
        let event = MouseEvent {
            button: pick(&[MouseButton::Left, MouseButton::Middle, MouseButton::Right, MouseButton::None], event.button)?,
            action: pick(&[MouseAction::Press, MouseAction::Release, MouseAction::Move], event.action)?,
            col: event.col,
            row: event.row,
            mods: mods(event.mods)?,
        };
        Some(unsafe { t.as_ref() }?.mouse(&event))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_wheel(t: *mut RokanTerm, lines: i32, col: u16, row: u16, mods_bits: u32) {
    guard((), || {
        let mods = mods(mods_bits)?;
        unsafe { t.as_ref() }?.wheel(lines, col, row, mods);
        Some(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_select_start(t: *mut RokanTerm, kind: u8, col: u16, row: u16, side_value: u8) {
    guard((), || {
        let kind = pick(
            &[SelectionKind::Simple, SelectionKind::Block, SelectionKind::Semantic, SelectionKind::Lines],
            kind,
        )?;
        let side = side(side_value)?;
        unsafe { t.as_ref() }?.select_start(kind, col, row, side);
        Some(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_select_update(t: *mut RokanTerm, col: u16, row: u16, side_value: u8) {
    guard((), || {
        let side = side(side_value)?;
        unsafe { t.as_ref() }?.select_update(col, row, side);
        Some(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_select_clear(t: *mut RokanTerm) {
    guard((), || {
        unsafe { t.as_ref() }?.select_clear();
        Some(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_search(t: *mut RokanTerm, ptr: *const u8, len: usize) -> bool {
    guard(false, || {
        let pattern = unsafe { utf8(ptr, len) }?;
        Some(unsafe { t.as_ref() }?.search(&pattern).is_ok())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_search_next(t: *mut RokanTerm, forward: bool) -> bool {
    guard(false, || Some(unsafe { t.as_ref() }?.search_next(forward)))
}

#[repr(C)]
#[derive(Default)]
pub struct RokanSearchPosition {
    index: usize,
    total: usize,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_search_position(t: *mut RokanTerm) -> RokanSearchPosition {
    guard(RokanSearchPosition::default(), || {
        let (index, total) = unsafe { t.as_ref() }?.search_position()?;
        Some(RokanSearchPosition { index, total })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_search_clear(t: *mut RokanTerm) {
    guard((), || {
        unsafe { t.as_ref() }?.search_clear();
        Some(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_selection_text(t: *mut RokanTerm) -> RokanString {
    guard(NO_STRING, || Some(string(unsafe { t.as_ref() }?.selection_text())))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_term_link_at(t: *mut RokanTerm, generation: u64, col: u16, row: u16) -> RokanString {
    guard(NO_STRING, || Some(string(unsafe { t.as_ref() }?.link_at(generation, col, row))))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rokan_string_free(string: RokanString) {
    guard((), || {
        (!string.ptr.is_null()).then(|| drop(unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(string.ptr, string.len)) }))
    })
}
