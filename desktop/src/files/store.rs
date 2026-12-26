//! Mirrors RokanKit/FilesStore.swift. Only selection changes carry IDs, the listing revision covers all pages.
//! The filter field never outlives the filter it shows: an edit is read back at once, and a field that differs from
//! the snapshot is dropped, to be drawn again while the filter is set or the user keeps the bar open (`filtering`).
use super::*;
use std::cell::RefCell;
pub struct FilesStore {
    pub browser: FileBrowser,
    pub(super) core: Arc<Core>,
    cache: RefCell<ui::paged::PagedRows<FileRow>>,
    pub(super) epoch: u64,
    pub(super) menu: Option<(gpui_kit::Point<gpui_kit::Pixels>, Entity<bool>)>,
    pub(super) menu_anchor: Option<u32>,
    pub(super) opening: Option<String>,
    pointed: Option<String>,
    pub(super) reveal: Option<(String, String)>,
    pub(super) turn: u64,
    pub(super) error: crate::lock::Failure,
    pub(super) naming: Option<name_bar::Naming>,
    pub(super) path: Option<Entity<InputState>>,
    pub(super) filter: Option<Entity<InputState>>,
    pub(super) filtering: bool,
    pub(super) watching: bool,
    pub(super) focus: gpui_kit::FocusHandle,
    pub(crate) rendered: std::cell::Cell<std::ops::Range<usize>>,
    pub(crate) scroll: gpui_kit::UniformListScrollHandle,
}
pub fn new(core: Arc<Core>, pulse: Entity<crate::bridge::Pulse>, cx: &mut App) -> Entity<FilesStore> {
    cx.new(|cx| {
        cx.observe(&pulse, |s: &mut FilesStore, _, cx| s.refresh(cx)).detach();
        let browser = core.files().focused_state(None);
        let f = FilesStore {
            browser,
            core,
            cache: Default::default(),
            epoch: 0,
            menu: None,
            menu_anchor: None,
            opening: None,
            pointed: None,
            reveal: None,
            turn: 0,
            error: Default::default(),
            naming: None,
            path: None,
            filter: None,
            filtering: false,
            watching: false,
            focus: cx.focus_handle(),
            rendered: Default::default(),
            scroll: gpui_kit::UniformListScrollHandle::new(),
        };
        f.invalidate();
        f
    })
}
impl FilesStore {
    fn invalidate(&self) {
        let s = &self.browser.snapshot;
        self.cache.borrow_mut().update(s.revision, s.shown, vec![]);
    }
    pub(super) fn row<T>(&self, index: u32, read: impl FnOnce(&FileRow) -> T) -> Option<T> {
        let session = self.browser.session.as_ref()?;
        self.cache
            .borrow_mut()
            .row(index, |offset, count| {
                let page = self.core.files().rows(session.clone(), offset, count);
                (page.revision, page.rows)
            })
            .map(read)
    }
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        let mut b = self.core.files().focused_state(Some(self.browser.selection_version));
        if b.selection_version == self.browser.selection_version {
            if b.snapshot == self.browser.snapshot && b.session == self.browser.session {
                return;
            }
            b.selection = std::mem::take(&mut self.browser.selection);
            b.indexes = std::mem::take(&mut self.browser.indexes);
        }
        self.apply(b, cx)
    }
    pub(super) fn apply(&mut self, b: FileBrowser, cx: &mut Context<Self>) {
        if self.browser == b {
            return;
        }
        let changed = b.session != self.browser.session || b.snapshot.path != self.browser.snapshot.path;
        if changed {
            self.opening = None;
            self.close_name();
            self.menu = None;
            self.path = None;
            self.filter = None;
            self.filtering = false;
            self.error.clear();
            self.scroll.scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
        }
        let reset = changed || b.snapshot.revision != self.browser.snapshot.revision;
        self.browser = b;
        self.filter
            .take_if(|input| !input.read(cx).is_composing() && ui::input_value(input, cx).as_ref() != self.browser.snapshot.filter);
        if reset {
            self.menu = None;
            self.invalidate()
        }
        self.try_reveal(cx);
        cx.notify()
    }
    pub(super) fn clear_filter(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = &self.browser.session {
            self.core.files().set_filter(id.clone(), String::new())
        }
        self.refresh(cx)
    }
    pub(super) fn point(&mut self, row: &str, over: bool) {
        if !over && self.pointed.as_deref() != Some(row) {
            return;
        }
        self.pointed = over.then(|| row.to_owned());
        if let Some(place) = self.browser.place.clone() {
            self.core.files().point(place, self.pointed.clone())
        }
    }
    pub(super) fn select(&mut self, idx: Vec<u32>, cx: &mut Context<Self>) {
        if let Some(p) = self.browser.place.clone() {
            self.apply(self.core.files().select_rows(p, self.browser.snapshot.revision, idx), cx)
        }
    }
}
