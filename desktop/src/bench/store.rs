//! Mirrors BenchStore.swift. Benchmark updates share the monitor pulse with unrelated usage samples.
use super::*;
use crate::bridge::Pulse;
use std::sync::Arc;
pub struct BenchStore {
    pub snapshot: BenchSnapshot,
    pub preview: bool,
}
impl BenchStore {
    pub(super) fn refresh(&mut self, model: &Bench, cx: &mut Context<Self>) {
        let next = model.snapshot();
        if self.snapshot != next {
            self.snapshot = next;
            cx.notify()
        }
    }
    pub fn entry(&self, id: &str) -> Option<&BenchEntry> {
        self.snapshot.entries.iter().find(|e| e.connection == id)
    }
}
pub fn new(core: Arc<rokan_app::app::App>, pulse: Entity<Pulse>, cx: &mut App) -> Entity<BenchStore> {
    let model = core.bench();
    cx.new(|cx| {
        let snapshot = model.snapshot();
        cx.observe(&pulse, move |s: &mut BenchStore, _, cx| {
            s.refresh(&model, cx);
        })
        .detach();
        BenchStore { snapshot, preview: false }
    })
}
