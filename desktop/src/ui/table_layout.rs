//! Mirrors RokanViews/TableColumns.swift. Fitting never changes the saved widths or visibility.
use super::*;
use gpui_kit::Div;
use rokan_app::{
    hosts::ColumnDef,
    i18n::t,
    settings::{ColumnState, ColumnsEdit, merged_columns},
};
use std::{collections::HashMap, rc::Rc};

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

/// A choice for each column and one that restores all of them. A column of priority 0 cannot be hidden.
pub fn column_menu<'a>(columns: impl IntoIterator<Item = &'a Column>, change: impl Fn(ColumnsEdit, &mut App) + 'static) -> Vec<MenuItem> {
    let change = Rc::new(change);
    let choice = |c: &Column| {
        let (change, id, on) = (change.clone(), c.id.clone(), !c.visible);
        MenuItem::choice(c.title.clone(), c.visible, move |_, cx| change(ColumnsEdit::Visible { id: id.clone(), on }, cx))
            .disabled(c.visible && c.priority == 0)
    };
    let mut items: Vec<_> = columns.into_iter().map(choice).collect();
    items.push(MenuItem::new(t("ui-columns-reset"), Glyph::ArrowCounterClockwise, move |_, cx| {
        change(ColumnsEdit::Reset, cx)
    }));
    items
}

pub(crate) fn snapped(width: f32, min: u32) -> u32 {
    ((width / 8.).round() as u32).max(min.div_ceil(8)) * 8
}

/// The handle on the right edge of a header cell. `preview` holds the width during a drag, `done` gets the final one unscaled.
pub(crate) fn column_handle<V: 'static>(
    c: &Column,
    theme: &Theme,
    cx: &Context<V>,
    preview: fn(&mut V) -> &mut Option<(String, f32)>,
    done: fn(&mut V, HashMap<String, u32>, &mut Context<V>),
) -> Div {
    let m = &theme.metrics;
    let (max, min, scale) = (m.sheet_width, c.min, m.scale);
    let (id, dragged) = (c.id.clone(), c.id.clone());
    splitter(c.title.clone(), gpui_kit::Axis::Horizontal, c.width / max, max, theme)
        .limits(min as f32 * scale / max..=1.)
        .step(m.spacing[1] / max)
        .on_preview(cx.listener(move |s, value: &f32, _, cx| {
            *preview(s) = Some((dragged.clone(), *value * max));
            cx.notify()
        }))
        .on_change(cx.listener(move |s, value: &f32, _, cx| {
            *preview(s) = None;
            done(s, [(id.clone(), snapped(*value * max / scale, min))].into(), cx);
            cx.notify()
        }))
        .build()
        .absolute()
        .right_0()
        .h_full()
}
