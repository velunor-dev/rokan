use super::*;

struct Display {
    order: ProcessOrder,
    selection: Option<String>,
}

fn order(ids: &[&str], sort: &str, filter: &str) -> ProcessOrder {
    ProcessOrder {
        ids: ids.iter().map(|id| id.to_string()).collect(),
        sort: SortState {
            column: sort.into(),
            ascending: false,
        },
        filter: filter.into(),
    }
}

impl Display {
    fn watched() -> Self {
        Self {
            order: order(&["a", "b", "c"], "cpu", ""),
            selection: Some("b".into()),
        }
    }

    fn refresh(&mut self, mut next: ProcessOrder, status: ProcessesStatus, expected: &[&str], selected: Option<&str>) {
        let positions = process_order(self.order.clone(), next.clone(), status, self.selection.clone());
        assert_eq!(positions.is_some(), selected.is_some(), "{expected:?}");
        if let Some(positions) = positions {
            next.ids = positions.into_iter().map(|i| next.ids[i as usize].clone()).collect();
        } else {
            self.selection = None;
        }
        assert_eq!(self.selection.as_deref(), selected);
        assert_eq!(next.ids, expected);
        self.order = next;
    }

    fn live(&mut self, ids: &[&str], expected: &[&str], selected: Option<&str>) {
        self.refresh(order(ids, "cpu", ""), ProcessesStatus::Live, expected, selected);
    }
}

#[test]
fn selection_holds_order_until_paused() {
    let mut view = Display::watched();
    let expected = &["a", "b", "c"];
    view.live(expected, expected, Some("b"));
    view.live(&["c", "b", "a"], expected, Some("b"));
    view.live(&["b", "c", "a"], expected, Some("b"));
    view.refresh(order(&["c", "a", "b"], "cpu", ""), ProcessesStatus::Stale, expected, Some("b"));

    view.refresh(order(&[], "cpu", ""), ProcessesStatus::Paused, &[], None);
    view.live(&["c", "b", "a"], &["c", "b", "a"], None);
}

#[test]
fn refresh_reconciles_selection_and_membership() {
    for (ids, expected, selected) in [
        (&["d", "c", "e", "b", "a"][..], &["a", "b", "c", "d", "e"][..], Some("b")),
        (&["c", "b"], &["b", "c"], Some("b")),
        (&["c", "a"], &["c", "a"], None),
    ] {
        Display::watched().live(ids, expected, selected);
    }
}

#[test]
fn a_new_generation_clears_selection_and_tracks_model_order() {
    let mut view = Display {
        order: order(&["1-a", "1-b", "1-c"], "cpu", ""),
        selection: Some("1-b".into()),
    };
    let ids = &["2-c", "2-b", "2-a"];
    view.live(ids, ids, None);

    view.live(&["a", "b", "c"], &["a", "b", "c"], None);
    view.live(&["c", "a", "b"], &["c", "a", "b"], None);
}

#[test]
fn sort_and_filter_changes_reset_the_order_once() {
    for (sort, filter, expected, second) in [("name", "", &["c", "b", "a"][..], &["a", "b", "c"][..]), ("cpu", "x", &["c", "b"], &["b", "c"])] {
        let mut view = Display::watched();
        for ids in [expected, second] {
            view.refresh(order(ids, sort, filter), ProcessesStatus::Live, expected, Some("b"));
        }
    }
}
