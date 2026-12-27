//! Persist dock layout in points at 100% scale. Edit the settled record, preserving unknown
//! panel IDs and temporarily unavailable active choices. The displayed arrangement filters
//! against the current catalogue and must never replace those saved preferences.
//! A section or column that a saved order does not know goes behind the one it follows by default.
//! Ignore malformed sizes independently so the rest of the dock survives.

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashSet;
use std::ops::RangeInclusive;

pub const DOCK_SIZE: RangeInclusive<u32> = 160..=2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[serde(rename_all = "lowercase")]
pub enum Dock {
    Leading,
    Bottom,
    Trailing,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
#[serde(default)]
pub struct DockState {
    pub panels: Vec<String>,
    pub active: Option<String>,
    #[serde(deserialize_with = "read_size")]
    pub size: Option<u32>,
    pub collapsed: bool,
}

pub(crate) fn clamp_size(size: u32) -> u32 {
    size.clamp(*DOCK_SIZE.start(), *DOCK_SIZE.end())
}

fn read_size<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u32>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value.as_u64().and_then(|size| u32::try_from(size).ok()).map(clamp_size))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PageLayout {
    pub leading: DockState,
    pub bottom: DockState,
    pub trailing: DockState,
    pub sections: Vec<DetailSection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailSection {
    pub id: String,
    pub collapsed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PanelSlot {
    pub id: String,
    pub dock: Dock,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LayoutEdit {
    Toggle {
        dock: Dock,
    },
    Size {
        dock: Dock,
        size: Option<u32>,
    },
    Activate {
        panel: String,
    },
    Move {
        panel: String,
        dock: Dock,
    },
    Reorder {
        dock: Dock,
        panel: String,
        target: String,
    },
    CollapseDetail {
        defaults: Vec<DetailSection>,
        id: String,
        on: bool,
    },
    MoveDetail {
        defaults: Vec<DetailSection>,
        hidden: Vec<String>,
        id: String,
        target: String,
    },
    Replace {
        layout: PageLayout,
    },
}

fn move_visible<T>(rows: &mut [T], slots: &[usize], mut at: usize, to: usize) {
    while at != to {
        let next = if at < to { at + 1 } else { at - 1 };
        rows.swap(slots[at], slots[next]);
        at = next;
    }
}

impl LayoutEdit {
    pub(crate) fn apply(self, stored: Option<PageLayout>, panels: Vec<PanelSlot>) -> PageLayout {
        let mut layout = settle(stored, &panels);
        match self {
            Self::Toggle { dock } => {
                let state = layout.dock_mut(dock);
                state.collapsed = !state.collapsed;
            }
            Self::Size { dock, size } => layout.dock_mut(dock).size = size.map(clamp_size),
            Self::Activate { panel } => {
                if let Some(state) = layout.docks_mut().into_iter().find(|state| state.panels.contains(&panel)) {
                    state.active = Some(panel);
                    state.collapsed = false;
                }
            }
            Self::Move { panel, dock } => return move_panel(layout, panel, dock),
            Self::Reorder { dock, panel, target } => {
                let state = layout.dock_mut(dock);
                let visible: Vec<_> = state
                    .panels
                    .iter()
                    .enumerate()
                    .filter_map(|(i, id)| panels.iter().any(|slot| slot.id == *id).then_some(i))
                    .collect();
                let position = |id: &str| visible.iter().position(|&i| state.panels[i] == id);
                if let (Some(from), Some(to)) = (position(&panel), position(&target)) {
                    if state.active.is_none() {
                        state.active = Some(state.panels[visible[0]].clone());
                    }
                    move_visible(&mut state.panels, &visible, from, to);
                }
            }
            Self::CollapseDetail { defaults, id, on } => {
                layout.sections = detail_sections(layout.sections, defaults);
                if let Some(row) = layout.sections.iter_mut().find(|row| row.id == id) {
                    row.collapsed = on;
                }
            }
            Self::MoveDetail { defaults, hidden, id, target } => {
                let mut rows = detail_sections(layout.sections.clone(), defaults);
                let slots: Vec<_> = rows
                    .iter()
                    .enumerate()
                    .filter_map(|(i, row)| (!hidden.contains(&row.id)).then_some(i))
                    .collect();
                let position = |id: &str| slots.iter().position(|&i| rows[i].id == id);
                if let (Some(from), Some(to)) = (position(&id), position(&target)) {
                    move_visible(&mut rows, &slots, from, to);
                    layout.sections = rows;
                }
            }
            Self::Replace { layout: mut replacement } => {
                for dock in replacement.docks_mut() {
                    dock.size = dock.size.map(clamp_size);
                }
                return replacement;
            }
        }
        layout
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn detail_sections(stored: Vec<DetailSection>, defaults: Vec<DetailSection>) -> Vec<DetailSection> {
    filled_in(stored, defaults, |section| &section.id)
}

pub(crate) fn filled_in<T>(mut stored: Vec<T>, defaults: Vec<T>, id: impl Fn(&T) -> &str) -> Vec<T> {
    let mut missing: HashSet<_> = defaults.iter().map(|row| id(row).to_owned()).collect();
    stored.retain(|row| missing.remove(id(row)));
    let mut at = 0;
    for row in defaults {
        if missing.contains(id(&row)) {
            stored.insert(at, row);
            at += 1;
        } else {
            at = stored.iter().position(|kept| id(kept) == id(&row)).map_or(at, |kept| kept + 1);
        }
    }
    stored
}

impl PageLayout {
    pub(crate) fn docks_mut(&mut self) -> [&mut DockState; 3] {
        [&mut self.leading, &mut self.bottom, &mut self.trailing]
    }

    fn dock_mut(&mut self, dock: Dock) -> &mut DockState {
        match dock {
            Dock::Leading => &mut self.leading,
            Dock::Bottom => &mut self.bottom,
            Dock::Trailing => &mut self.trailing,
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn settled(stored: Option<PageLayout>, panels: Vec<PanelSlot>) -> PageLayout {
    settle(stored, &panels)
}

fn settle(stored: Option<PageLayout>, panels: &[PanelSlot]) -> PageLayout {
    let mut layout = stored.unwrap_or_default();
    let mut placed = HashSet::new();
    for dock in layout.docks_mut() {
        dock.panels.retain(|id| placed.insert(id.clone()));
    }
    for slot in panels {
        if placed.insert(slot.id.clone()) {
            layout.dock_mut(slot.dock).panels.push(slot.id.clone());
        }
    }
    layout
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn arrange(stored: Option<PageLayout>, panels: Vec<PanelSlot>) -> PageLayout {
    let known: HashSet<String> = panels.iter().map(|slot| slot.id.clone()).collect();
    let mut layout = settled(stored, panels);
    for dock in layout.docks_mut() {
        dock.panels.retain(|id| known.contains(id));
        dock.active = dock
            .active
            .take()
            .filter(|id| dock.panels.contains(id))
            .or_else(|| dock.panels.first().cloned());
    }
    layout
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn move_panel(mut layout: PageLayout, panel: String, dock: Dock) -> PageLayout {
    if layout.dock_mut(dock).panels.contains(&panel) {
        return layout;
    }
    for from in layout.docks_mut() {
        from.panels.retain(|id| *id != panel);
        if from.active.as_ref() == Some(&panel) {
            from.active = None;
        }
    }
    let target = layout.dock_mut(dock);
    target.panels.push(panel.clone());
    target.active = Some(panel);
    target.collapsed = false;
    layout
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(id: &str, dock: Dock) -> PanelSlot {
        PanelSlot { id: id.into(), dock }
    }

    fn dock(panels: &[&str]) -> DockState {
        DockState {
            panels: panels.iter().map(|p| (*p).into()).collect(),
            ..Default::default()
        }
    }

    fn catalogue() -> Vec<PanelSlot> {
        vec![slot("hosts", Dock::Leading), slot("files", Dock::Bottom), slot("monitor", Dock::Trailing)]
    }

    #[test]
    fn edits_keep_hidden_slots_and_activate_the_actual_dock() {
        let mut layout = PageLayout {
            bottom: dock(&["a", "hidden", "b", "c"]),
            ..Default::default()
        };
        let panels = ["a", "b", "c"].map(|id| slot(id, Dock::Trailing)).to_vec();
        layout.bottom.collapsed = true;
        let layout = LayoutEdit::Reorder {
            dock: Dock::Bottom,
            panel: "a".into(),
            target: "c".into(),
        }
        .apply(Some(layout), panels.clone());
        assert_eq!(layout.bottom.panels, ["b", "hidden", "c", "a"]);
        assert_eq!(layout.bottom.active.as_deref(), Some("a"));
        for panel in ["a", "b"] {
            let next = LayoutEdit::Activate { panel: panel.into() }.apply(Some(layout.clone()), panels.clone());
            assert!(!next.bottom.collapsed);
            assert_eq!(next.bottom.active.as_deref(), Some(panel));
        }
    }

    #[test]
    fn detail_sections_keep_saved_order_once_and_fill_in_defaults() {
        let defaults = ["resources", "system", "processes"].map(|id| DetailSection {
            id: id.into(),
            collapsed: id == "system",
        });
        let saved = vec![defaults[1].clone(), defaults[1].clone()];
        assert_eq!(detail_sections(saved, defaults.to_vec()), defaults.to_vec());
    }

    #[test]
    fn detail_moves_preserve_hidden_slots() {
        for (id, target, expected) in [
            ("cert", "files", ["domains", "files", "sites", "cert"]),
            ("files", "domains", ["files", "domains", "sites", "cert"]),
        ] {
            let defaults = ["domains", "cert", "sites", "files"]
                .map(|id| DetailSection {
                    id: id.into(),
                    collapsed: id == "cert",
                })
                .to_vec();
            let edit = LayoutEdit::MoveDetail {
                defaults,
                hidden: vec!["sites".into()],
                id: id.into(),
                target: target.into(),
            };
            let rows = edit.apply(None, vec![]).sections;
            assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), expected);
            assert!(rows[3].collapsed);
        }
    }

    #[test]
    fn section_order_and_collapse_survive_dock_edits() {
        let layout = PageLayout {
            sections: vec![
                DetailSection {
                    id: "memory".into(),
                    collapsed: true,
                },
                DetailSection {
                    id: "cpu".into(),
                    collapsed: false,
                },
            ],
            ..Default::default()
        };
        let stored = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        let moved = move_panel(settled(Some(stored), catalogue()), "monitor".into(), Dock::Bottom);
        assert_eq!(arrange(Some(moved), catalogue()).sections, layout.sections);
    }

    #[test]
    fn moving_a_default_panel_activates_and_expands_its_new_dock() {
        let layout = arrange(None, catalogue());
        assert_eq!(layout.leading.panels, ["hosts"]);
        assert_eq!(layout.bottom.panels, ["files"]);
        assert_eq!(layout.trailing.panels, ["monitor"]);
        assert_eq!(layout.leading.active.as_deref(), Some("hosts"));
        let mut stored = layout;
        stored.bottom.active = Some("files".into());
        stored.bottom.collapsed = true;
        let moved = move_panel(stored, "hosts".into(), Dock::Bottom);
        assert!(moved.leading.panels.is_empty() && moved.leading.active.is_none());
        assert_eq!(moved.bottom.panels, ["files", "hosts"]);
        assert_eq!(moved.bottom.active.as_deref(), Some("hosts"));
        assert!(!moved.bottom.collapsed);
    }

    #[test]
    fn arrange_keeps_the_stored_order_size_and_collapse() {
        let stored = PageLayout {
            bottom: DockState {
                panels: vec!["monitor".into(), "files".into()],
                active: Some("files".into()),
                size: Some(300),
                collapsed: true,
            },
            ..Default::default()
        };
        let layout = arrange(Some(stored), vec![slot("files", Dock::Bottom), slot("monitor", Dock::Trailing)]);
        assert_eq!(layout.bottom.panels, ["monitor", "files"]);
        assert_eq!(layout.bottom.active.as_deref(), Some("files"));
        assert_eq!((layout.bottom.size, layout.bottom.collapsed), (Some(300), true));
        assert!(layout.trailing.panels.is_empty() && layout.trailing.active.is_none());
    }

    #[test]
    fn temporarily_missing_panels_keep_their_place() {
        let stored = PageLayout {
            leading: dock(&["hosts"]),
            bottom: DockState {
                panels: vec!["gone".into(), "files".into()],
                active: Some("gone".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let shown = arrange(Some(stored.clone()), vec![slot("hosts", Dock::Leading), slot("files", Dock::Bottom)]);
        assert_eq!(shown.bottom.panels, ["files"]);
        assert_eq!(shown.bottom.active.as_deref(), Some("files"));
        let raw = settled(Some(stored), vec![slot("hosts", Dock::Leading), slot("files", Dock::Bottom)]);
        assert_eq!(raw.bottom.panels, ["gone", "files"]);
        assert_eq!(raw.bottom.active.as_deref(), Some("gone"));
        let moved = move_panel(raw, "hosts".into(), Dock::Trailing);
        assert_eq!(moved.bottom.panels, ["gone", "files"]);
        assert_eq!(moved.bottom.active.as_deref(), Some("gone"));
        let with = vec![slot("filter", Dock::Leading), slot("detail", Dock::Trailing)];
        let without = vec![slot("filter", Dock::Leading)];
        let moved = move_panel(settled(None, with.clone()), "detail".into(), Dock::Bottom);
        let mut later = settled(Some(moved), without.clone());
        later.leading.collapsed = true;
        assert!(arrange(Some(later.clone()), without).bottom.panels.is_empty());
        assert_eq!(arrange(Some(later), with).bottom.panels, ["detail"]);
    }

    #[test]
    fn moving_to_the_dock_it_is_in_changes_nothing() {
        let layout = PageLayout {
            bottom: DockState {
                panels: vec!["a".into(), "b".into()],
                active: Some("b".into()),
                collapsed: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(move_panel(layout.clone(), "a".into(), Dock::Bottom), layout);
    }
}
