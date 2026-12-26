//! A tab's split tree. Paths from the root use 0 for the first child and 1 for the second.
//! The first child is left on a horizontal split and above on a vertical split.

use super::{Axis, Pane};
use uuid::Uuid;

impl Pane {
    pub(super) fn contains(&self, id: &str) -> bool {
        match self {
            Pane::Leaf { session } => session == id,
            Pane::Split { first, second, .. } => first.contains(id) || second.contains(id),
        }
    }

    fn collect_leaves<T>(&self, leaves: &mut Vec<T>, map: fn(&str) -> Option<T>) {
        match self {
            Pane::Leaf { session } => leaves.extend(map(session)),
            Pane::Split { first, second, .. } => {
                first.collect_leaves(leaves, map);
                second.collect_leaves(leaves, map);
            }
        }
    }

    pub(super) fn sessions(&self) -> Vec<Uuid> {
        let mut ids = Vec::new();
        self.collect_leaves(&mut ids, |id| Uuid::parse_str(id).ok());
        ids
    }

    pub(super) fn leaves(&self) -> Vec<String> {
        let mut leaves = Vec::new();
        self.collect_leaves(&mut leaves, |id| Some(id.to_owned()));
        leaves
    }

    pub(super) fn first_leaf(&self) -> &str {
        match self {
            Pane::Leaf { session } => session,
            Pane::Split { first, .. } => first.first_leaf(),
        }
    }

    pub(super) fn split(&mut self, at: &str, new: &str, axis: Axis, before: bool) -> bool {
        match self {
            Pane::Leaf { session } if session == at => {
                let (old, new) = (
                    Box::new(Pane::Leaf { session: at.to_owned() }),
                    Box::new(Pane::Leaf { session: new.to_owned() }),
                );
                let (first, second) = if before { (new, old) } else { (old, new) };
                *self = Pane::Split {
                    axis,
                    ratio: 0.5,
                    first,
                    second,
                };
                true
            }
            Pane::Leaf { .. } => false,
            Pane::Split { first, second, .. } => first.split(at, new, axis, before) || second.split(at, new, axis, before),
        }
    }

    pub(super) fn moved(&self, id: &str, axis: Axis, before: bool) -> Option<Pane> {
        let leaf = Box::new(Pane::Leaf { session: id.to_owned() });
        if let Pane::Split {
            axis: current, first, second, ..
        } = self
            && *current == axis
            && *(if before { first } else { second }) == leaf
        {
            return None;
        }
        let rest = Box::new(self.without(id)?);
        let (first, second) = if before { (leaf, rest) } else { (rest, leaf) };
        Some(Pane::Split {
            axis,
            ratio: 0.5,
            first,
            second,
        })
    }

    pub(super) fn without(&self, id: &str) -> Option<Pane> {
        match self {
            Pane::Leaf { session } => (session != id).then(|| self.clone()),
            Pane::Split { axis, ratio, first, second } => match (first.without(id), second.without(id)) {
                (Some(first), Some(second)) => Some(Pane::Split {
                    axis: *axis,
                    ratio: *ratio,
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (one, other) => one.or(other),
            },
        }
    }

    pub(super) fn at(&mut self, path: &[u32]) -> Option<&mut Pane> {
        let Some((step, rest)) = path.split_first() else { return Some(self) };
        match (self, step) {
            (Pane::Split { first, .. }, 0) => first.at(rest),
            (Pane::Split { second, .. }, 1) => second.at(rest),
            _ => None,
        }
    }
}
