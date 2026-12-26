//! Mirrors RokanKit/ProcessesStore.swift. Summary rows and virtual pages use the same publication.
use super::*;
use crate::{bridge::Pulse, ui::paged::PagedRows};
use std::{cell::RefCell, sync::Arc};

pub struct ProcessesStore {
    pub snapshot: ProcessesSnapshot,
    pub rows: Vec<ProcessRow>,
    model: Arc<Processes>,
    pages: RefCell<PagedRows<ProcessRow>>,
}
impl ProcessesStore {
    fn publish(&mut self, snapshot: ProcessesSnapshot) {
        self.pages.get_mut().update(snapshot.version, snapshot.shown, snapshot.blocks.clone());
        let page = self.model.rows(0, 64);
        self.rows = if page.version == snapshot.version { page.rows } else { vec![] };
        self.snapshot = snapshot;
    }
    pub fn with_row<T>(&self, index: u32, show: impl FnOnce(&ProcessRow) -> T) -> Option<T> {
        self.pages
            .borrow_mut()
            .row(index, |offset, n| {
                let page = self.model.rows(offset, n);
                (page.version, page.rows)
            })
            .map(show)
    }
    pub fn sort_title(&self) -> Option<String> {
        use rokan_app::i18n::{Arg, tf};
        let p = &self.snapshot;
        let column = p.columns.iter().find(|c| c.id == p.sort.column)?;
        Some(tf("ui-monitor-processes-by", &[("column", Arg::Str(column.title.clone()))]))
    }
    pub fn summary(&self, id: &str) -> &[ProcessRow] {
        if self.snapshot.connection.as_deref() == Some(id) && matches!(self.snapshot.status, ProcessesStatus::Live | ProcessesStatus::Stale) {
            &self.rows[..self.rows.len().min(3)]
        } else {
            &[]
        }
    }
}
pub fn new(core: Arc<rokan_app::app::App>, pulse: Entity<Pulse>, cx: &mut App) -> Entity<ProcessesStore> {
    let model = core.processes();
    cx.new(|cx| {
        let mut store = ProcessesStore {
            snapshot: model.state(),
            model,
            rows: vec![],
            pages: Default::default(),
        };
        store.publish(store.snapshot.clone());
        cx.observe(&pulse, |s: &mut ProcessesStore, _, cx| {
            let next = s.model.state();
            if s.snapshot != next {
                s.publish(next);
                cx.notify()
            }
        })
        .detach();
        store
    })
}
