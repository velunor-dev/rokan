//! Mirrors TransfersStore.swift. Keep independent caches for the page, panel and overview.
use crate::bridge::Pulse;
use crate::lock;
use crate::ui::paged::PagedRows;
use gpui_kit::{App, AppContext as _, Entity};
use rokan_app::transfers::*;
use std::cell::RefCell;
use std::sync::Arc;
pub struct TransfersStore {
    pub(super) model: Arc<Transfers>,
    pub(super) previous: Option<TransferConflict>,
    pub(super) rest: Option<String>,
    pub(super) error: lock::Failure,
    cache: [RefCell<PagedRows<TransferRow>>; 3],
    pub header: TransferHeader,
    pub(super) focus: [crate::ui::list_nav::ListFocus; 2],
}
pub fn new(core: Arc<rokan_app::app::App>, pulse: Entity<Pulse>, cx: &mut App) -> Entity<TransfersStore> {
    let model = core.transfers();
    cx.new(|cx| {
        let header = model.header();
        let tr = model.clone();
        cx.observe(&pulse, move |s: &mut TransfersStore, _, cx| {
            let next = model.header();
            if next != s.header {
                let offered = next.pending.as_ref().filter(|p| offer_rest(p.others, p.changed));
                s.rest.take_if(|id| offered.is_none_or(|p| p.id != *id));
                if s.header.pending.is_some() && next.pending.is_none() {
                    s.previous = s.header.pending.take()
                }
                s.header = next;
                s.publish();
                cx.notify()
            }
        })
        .detach();
        let mut s = TransfersStore {
            model: tr,
            previous: None,
            rest: None,
            error: Default::default(),
            cache: Default::default(),
            header,
            focus: std::array::from_fn(|_| crate::ui::list_nav::ListFocus::new(cx)),
        };
        s.publish();
        s
    })
}

impl TransfersStore {
    fn publish(&mut self) {
        let h = &self.header;
        for (cache, list) in self.cache.iter().zip([&h.page, &h.panel, &h.overview]) {
            cache.borrow_mut().update(h.version, list.shown_count, list.blocks.clone());
        }
    }
    pub(super) fn row<T>(&self, list: Option<TransferList>, index: u32, read: impl FnOnce(&TransferRow) -> T) -> Option<T> {
        self.cache[list.map_or(2, |l| l as usize)]
            .borrow_mut()
            .row(index, |offset, count| {
                let page = match list {
                    Some(l) => self.model.rows(l, offset, count),
                    None => {
                        let mut page = self.model.overview_rows(offset, count);
                        for row in &mut page.rows {
                            if let (TransferState::Done, Some(at)) = (row.state, row.finished) {
                                row.done_at = rokan_app::format::display_date(at, rokan_app::format::DateStyle::LogFile, Some(at));
                            }
                        }
                        page
                    }
                };
                (page.version, page.rows)
            })
            .map(read)
    }
    pub(super) fn run(&mut self, work: impl Future<Output = Result<(), rokan_app::app::AppError>> + 'static, cx: &mut gpui_kit::Context<Self>) {
        lock::report(self, |s| &mut s.error, |_| true, work, cx)
    }
}
