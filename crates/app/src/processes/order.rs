//! Keep the relative order of surviving IDs and append newcomers in model order.
//! None releases the selection and restores the model's order.
use super::{ProcessesStatus, SortState};
use std::collections::HashMap;

#[derive(Clone)]
pub struct ProcessOrder<T = String> {
    pub ids: Vec<T>,
    pub sort: SortState,
    pub filter: String,
}

pub fn process_order<T: AsRef<str>>(displayed: ProcessOrder<T>, next: ProcessOrder<T>, status: ProcessesStatus, selection: Option<String>) -> Option<Vec<u32>> {
    let selected = selection?;
    if !matches!(status, ProcessesStatus::Live | ProcessesStatus::Stale) || !next.ids.iter().any(|id| id.as_ref() == selected) {
        return None;
    }
    if displayed.sort != next.sort || displayed.filter != next.filter {
        return Some((0..next.ids.len() as u32).collect());
    }
    let mut fresh: HashMap<_, _> = next.ids.iter().map(AsRef::as_ref).zip(0u32..).collect();
    let mut result = Vec::with_capacity(fresh.len());
    result.extend(displayed.ids.iter().filter_map(|id| fresh.remove(id.as_ref())));
    let kept = result.len();
    result.extend(fresh.into_values());
    result[kept..].sort_unstable();
    Some(result)
}

#[cfg(test)]
mod tests;
