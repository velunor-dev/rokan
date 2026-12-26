//! Mirrors RokanViews/Sidebar/Sidebar.swift SidebarModel.lines.
//! Keep host runs counted so a large group only requests the visible range.
use super::*;
use rokan_app::hosts::{GroupLine, GroupNode, group_lines};
use std::collections::HashSet;

#[derive(Default, Clone)]
pub(super) struct Groups {
    pub expanded: HashSet<Option<String>>,
    collapsed: HashSet<Option<String>>,
}

impl Groups {
    fn toggled(&self, page: AppPage) -> &HashSet<Option<String>> {
        if page == AppPage::Terminal { &self.collapsed } else { &self.expanded }
    }
    pub fn set(&mut self, page: AppPage, id: &Option<String>, open: bool) {
        let terminal = page == AppPage::Terminal;
        let toggled = if terminal { &mut self.collapsed } else { &mut self.expanded };
        if open != terminal {
            toggled.insert(id.clone());
        } else {
            toggled.remove(id);
        }
    }
}
pub(super) struct Fold {
    pub range: std::ops::Range<usize>,
    pub progress: f32,
    pub open: bool,
    pub stagger: bool,
}

pub(super) fn descendants(model: &[Line], id: &Option<String>) -> std::ops::Range<usize> {
    let mut offset = 0;
    let mut root = None;
    for row in model {
        if let Some((start, depth)) = root {
            match row {
                Line::Group(_, d, _) | Line::Heading(_, _, d, _) if *d > depth => {}
                Line::Hosts(..) | Line::Name(_) => {}
                _ => return start..offset,
            }
        } else {
            let depth = match row {
                Line::Group(g, d, _) if Some(&g.id) == id.as_ref() => Some(*d),
                Line::Heading(group, _, d, _) if group == id => Some(*d),
                _ => None,
            };
            root = depth.map(|d| (offset + 1, d));
        }
        offset += row.rows()
    }
    root.map_or(0..0, |(start, _)| start..offset)
}

pub(super) enum Line {
    Scope(usize),
    Title(&'static str),
    Name(usize),
    Group(GroupNode, usize, bool),
    Heading(Option<String>, String, usize, bool),
    Hosts(Option<String>, usize, usize),
    Session(usize),
    Forward(usize),
    Tags,
}
impl Line {
    pub fn rows(&self) -> usize {
        match self {
            Self::Hosts(_, _, n) => *n,
            _ => 1,
        }
    }
    #[cfg(test)]
    pub fn kind(&self) -> String {
        match self {
            Self::Scope(_) => "scope",
            Self::Title(key) => key,
            Self::Name(_) => "name",
            Self::Group(g, ..) => &g.name,
            Self::Heading(None, ..) => "ungrouped",
            Self::Heading(_, name, ..) => name,
            Self::Hosts(_, _, n) => return n.to_string(),
            Self::Session(_) => "session",
            Self::Forward(_) => "forward",
            Self::Tags => "chips",
        }
        .to_owned()
    }
}
pub(super) fn build(page: AppPage, s: &Store, groups: &Groups, naming: Option<&str>, cx: &App) -> Vec<Line> {
    let h = s.hosts();
    let terminal = page == AppPage::Terminal;
    let mut lines = vec![];
    if !terminal {
        lines.extend((0..3).map(Line::Scope));
        lines.push(Line::Title("ui-sidebar-groups"));
        if naming == Some("") {
            lines.push(Line::Name(0))
        }
    }
    let toggled = groups.toggled(page).iter().cloned().collect();
    for line in group_lines(h.groups.clone(), h.ungrouped, !h.query.is_empty(), terminal, toggled) {
        lines.push(match line {
            GroupLine::Group { group, depth, open } if terminal => Line::Heading(Some(group.id), group.name, depth as usize, open),
            GroupLine::Group { group, depth, .. } if naming == Some(&group.id) => Line::Name(depth as usize),
            GroupLine::Group { group, depth, open } => Line::Group(group, depth as usize, open),
            GroupLine::Ungrouped { open } => Line::Heading(None, t("hosts-ungrouped"), 0, open),
            GroupLine::Hosts { group, count, depth } => Line::Hosts(group, depth as usize, count as usize),
        });
    }
    if !terminal && !s.sessions().sessions.is_empty() {
        lines.push(Line::Title("ui-sidebar-sessions"));
        lines.extend((0..s.sessions().sessions.len()).map(Line::Session));
    }
    lines.push(Line::Title("ui-nav-forwards"));
    lines.extend((0..s.features.forwards.read(cx).snapshot.running_rows.len()).map(Line::Forward));
    if !terminal && !h.tag_counts.is_empty() {
        lines.push(Line::Title("ui-sidebar-tags"));
        lines.push(Line::Tags)
    }
    lines
}
