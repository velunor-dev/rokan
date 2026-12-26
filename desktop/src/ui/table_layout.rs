//! Mirrors RokanViews/TableColumns.swift. Fitting never changes the saved widths or visibility.
use rokan_app::{
    hosts::ColumnDef,
    settings::{ColumnState, merged_columns},
};

#[derive(Clone)]
pub struct Column {
    pub id: String,
    pub title: String,
    pub width: f32,
    pub min: u32,
    pub priority: u32,
    pub visible: bool,
    pub user_set: bool,
    pub sortable: bool,
}

pub fn merge(defs: &[ColumnDef], stored: Vec<ColumnState>) -> Vec<Column> {
    merged_columns(defs.to_vec(), stored)
        .into_iter()
        .map(|s| {
            let d = defs.iter().find(|d| d.id == s.id).unwrap();
            Column {
                id: s.id,
                title: d.title.clone(),
                width: s.width.unwrap_or(d.default_width) as f32,
                min: d.min_width,
                priority: d.priority,
                visible: s.visible,
                user_set: s.user_set,
                sortable: d.sortable,
            }
        })
        .collect()
}
pub fn shown(cols: &[Column], available: f32, scale: f32) -> Vec<Column> {
    let mut kept: Vec<_> = cols.iter().filter(|c| c.visible).cloned().collect();
    let mut total = kept.iter().map(|c| c.width * scale).sum::<f32>();
    while total > available {
        let Some((index, c)) = kept
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, c)| !c.user_set && c.priority > 0)
            .min_by_key(|(_, c)| c.priority)
        else {
            break;
        };
        total -= c.width * scale;
        kept.remove(index);
    }
    kept
}
pub fn min_width(cols: &[Column], available: f32, scale: f32) -> f32 {
    shown(cols, available, scale).iter().map(|c| c.min as f32 * scale).sum()
}
pub fn fit(cols: &[Column], available: f32, scale: f32) -> Vec<Column> {
    fit_with_fill(cols, available, scale, "name")
}
pub(crate) fn fit_with_fill(cols: &[Column], available: f32, scale: f32, fill: &str) -> Vec<Column> {
    let mut kept = shown(cols, available, scale);
    let excess = kept.iter().map(|c| c.width).sum::<f32>() - available / scale;
    let slack = kept.iter().map(|c| c.width - c.min as f32).sum::<f32>();
    if excess > 0. && slack > 0. {
        let share = (excess / slack).min(1.);
        for c in &mut kept {
            let min = c.min as f32;
            c.width = (c.width - (c.width - min) * share).floor().max(min);
        }
    }
    let room = available - kept.iter().map(|c| (c.width * scale).ceil()).sum::<f32>();
    if room >= scale
        && let Some(column) = kept.iter_mut().find(|c| c.id == fill)
    {
        column.width += (room / scale).floor()
    }
    for c in &mut kept {
        c.width *= scale
    }
    kept
}
