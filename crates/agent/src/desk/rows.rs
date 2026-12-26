//! The list of the elements of a window. Limits end a reading early, which `complete` tells. What cannot be seen is
//! left out, and so are containers without a name or a use, whose children move up in their place. A password is never
//! shown, whatever its field holds. Only controls get a number in a picture, since the rest would cover it. The `depth`
//! given to `goes_on` counts the levels below the window, the one given to `list` the rows an element is under.
//! `contains` wants its `part` in lower case.
//!
//! The roles are the control types of UI Automation, by their number from 50000 on.

use std::time::{Duration, Instant};

use rokan_collect::desktop::{Elements, Rect, Row};

const LISTED: usize = 500;
const VISITED: usize = 5000;
const DEPTH: usize = 60;
const TIME: Duration = Duration::from_secs(10);
const BYTES: usize = 200 << 10;
const NAME: usize = 200;
const VALUE: usize = 500;
const HIDDEN: &str = "(hidden)";
const OTHER: &str = "other";
const FIRST: i32 = 50_000;
const ROLES: [&str; 41] = [
    "button",
    "calendar",
    "checkbox",
    "combobox",
    "edit",
    "link",
    "image",
    "list_item",
    "list",
    "menu",
    "menu_bar",
    "menu_item",
    "progress_bar",
    "radio",
    "scroll_bar",
    "slider",
    "spinner",
    "status_bar",
    "tab",
    "tab_item",
    "text",
    "toolbar",
    "tooltip",
    "tree",
    "tree_item",
    "custom",
    "group",
    "thumb",
    "data_grid",
    "data_item",
    "document",
    "split_button",
    "window",
    "pane",
    "header",
    "header_item",
    "table",
    "title_bar",
    "separator",
    "semantic_zoom",
    "app_bar",
];

pub(crate) fn role(kind: i32) -> &'static str {
    let at = usize::try_from(kind.wrapping_sub(FIRST));
    at.ok().and_then(|at| ROLES.get(at)).copied().unwrap_or(OTHER)
}

pub(crate) fn is_control(role: &str) -> bool {
    matches!(
        role,
        "button"
            | "checkbox"
            | "combobox"
            | "edit"
            | "link"
            | "list_item"
            | "menu_item"
            | "radio"
            | "slider"
            | "spinner"
            | "tab_item"
            | "tree_item"
            | "data_item"
            | "split_button"
            | "header_item"
    )
}

pub(crate) struct Facts {
    pub role: &'static str,
    pub name: String,
    pub value: Option<String>,
    pub password: bool,
    pub offscreen: bool,
    pub operable: bool,
    pub states: Vec<&'static str>,
    pub place: Rect,
}

pub(crate) struct Reading {
    id: String,
    end: Instant,
    visited: usize,
    bytes: usize,
    rows: Vec<Row>,
    complete: bool,
}

impl Reading {
    pub(crate) fn new(id: String, now: Instant) -> Self {
        Self {
            id,
            end: now + TIME,
            visited: 0,
            bytes: 0,
            rows: Vec::new(),
            complete: true,
        }
    }

    pub(crate) fn goes_on(&mut self, now: Instant, depth: usize) -> bool {
        self.visited += 1;
        self.complete &= self.visited <= VISITED && self.rows.len() < LISTED && self.bytes < BYTES && depth <= DEPTH && now < self.end;
        self.complete
    }

    pub(crate) fn give_up(&mut self) {
        self.complete = false;
    }

    pub(crate) fn is_complete(&self) -> bool {
        self.complete
    }

    pub(crate) fn list(&mut self, facts: Facts, depth: u8) -> bool {
        let place = facts.place;
        let value = if facts.password {
            Some(HIDDEN.into())
        } else {
            facts.value.map(|value| cut(&value, VALUE))
        };
        let blank = facts.name.trim().is_empty() && value.as_ref().is_none_or(|value| value.trim().is_empty());
        if facts.offscreen || place.width == 0 || place.height == 0 || blank && !facts.operable {
            return false;
        }
        let row = Row {
            id: format!("{}.{}", self.id, self.rows.len() + 1),
            depth,
            role: facts.role.into(),
            name: cut(&facts.name, NAME),
            value,
            states: facts.states.into_iter().map(Into::into).collect(),
            place,
        };
        let bytes = serde_json::to_vec(&row).map_or(0, |row| row.len() + 1);
        if self.bytes + bytes > BYTES {
            self.bytes = BYTES;
            return false;
        }
        self.bytes += bytes;
        self.rows.push(row);
        true
    }

    pub(crate) fn finish(self) -> (String, Elements) {
        let elements = Elements {
            rows: self.rows,
            complete: self.complete && self.bytes < BYTES,
        };
        (self.id, elements)
    }
}

pub(crate) fn cut(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.into(),
    }
}

pub(crate) fn fitting(parts: Vec<(String, bool)>, mut room: i32, width: impl Fn(&str, bool) -> i32) -> Vec<(String, bool)> {
    let mut kept = Vec::new();
    for (part, strong) in parts {
        let whole = width(&part, strong);
        if whole <= room {
            room -= whole;
            kept.push((part, strong));
            continue;
        }
        let length = part.chars().count();
        let short = (0..length).rev().map(|length| cut(&part, length)).find(|short| width(short, strong) <= room);
        kept.extend(short.map(|short| (short, strong)));
        break;
    }
    kept
}

pub(crate) fn contains(text: &str, part: &str) -> bool {
    text.to_lowercase().contains(part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sentence_is_cut_to_its_room() {
        let parts = || vec![("ab ".to_owned(), false), ("中文字".into(), true), (" cd".into(), false)];
        let width = |text: &str, strong: bool| text.chars().count() as i32 * if strong { 20 } else { 10 };
        for (room, expected) in [
            (120, "ab |中文字| cd"),
            (119, "ab |中文字| …"),
            (99, "ab |中文字"),
            (89, "ab |中…"),
            (49, "ab |"),
            (50, "ab |…"),
            (29, "a…"),
            (9, ""),
            (-5, ""),
        ] {
            let kept: Vec<String> = fitting(parts(), room, width).into_iter().map(|(part, _)| part).collect();
            assert_eq!(kept.join("|"), expected.trim_end_matches('|'), "{room}");
        }
    }

    fn facts(name: &str) -> Facts {
        Facts {
            role: "text",
            name: name.into(),
            value: None,
            password: false,
            offscreen: false,
            operable: false,
            states: vec![],
            place: Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
        }
    }

    fn reading() -> (Reading, Instant) {
        let now = Instant::now();
        (Reading::new("0a1b".into(), now), now)
    }

    #[test]
    fn budgets_stop_a_reading() {
        let count = |name: &str, depth: usize, list: bool, late: Duration| {
            let (mut reading, now) = reading();
            let mut visited = 0;
            while visited < 10_000 && reading.goes_on(now + late, depth) {
                visited += 1;
                if list {
                    reading.list(facts(name), 0);
                }
            }
            let (_, elements) = reading.finish();
            assert!(!elements.complete);
            assert!(serde_json::to_vec(&elements.rows).unwrap().len() <= BYTES + 2);
            (visited, elements.rows.len())
        };
        assert_eq!(count("x", 1, true, Duration::ZERO), (500, 500));
        assert_eq!(count("x", 1, false, Duration::ZERO), (5000, 0));
        assert_eq!(count("x", 61, true, Duration::ZERO), (0, 0));
        assert_eq!(count("x", 1, true, TIME), (0, 0));
        let (visited, listed) = count(&"中".repeat(1000), 1, true, Duration::ZERO);
        assert!((200..500).contains(&listed) && visited == listed + 1, "{visited} {listed}");
        let (mut reading, now) = reading();
        assert!(reading.goes_on(now, 60) && reading.list(facts("x"), 3));
        let (id, elements) = reading.finish();
        assert!(elements.complete && id == "0a1b" && elements.rows[0].id == "0a1b.1" && elements.rows[0].depth == 3);
    }

    #[test]
    fn offscreen_and_nameless_rows_are_left_out() {
        let (mut reading, _) = reading();
        let offscreen = Facts {
            offscreen: true,
            ..facts("name")
        };
        let mut flat = facts("name");
        flat.place.height = 0;
        for facts in [offscreen, flat, facts(""), facts(" \n")] {
            assert!(!reading.list(facts, 0));
        }
        let button = Facts { operable: true, ..facts("") };
        let filled = Facts {
            value: Some("value".into()),
            ..facts("")
        };
        for facts in [button, filled, facts("name")] {
            assert!(reading.list(facts, 0));
        }
    }

    #[test]
    fn password_values_are_hidden() {
        for value in [None, Some("private-marker".into())] {
            let (mut reading, _) = reading();
            reading.list(
                Facts {
                    password: true,
                    value,
                    ..facts("Password")
                },
                0,
            );
            assert_eq!(reading.finish().1.rows[0].value.as_deref(), Some("(hidden)"));
        }
    }

    #[test]
    fn long_texts_are_cut() {
        assert_eq!(cut("中文", 2), "中文");
        assert_eq!(cut("中文字", 2), "中文…");
        assert!(contains("Save AS", "save as") && !contains("Save", "as"));
    }

    #[test]
    fn control_types_have_roles() {
        for (kind, name) in [
            (50_000, "button"),
            (50_004, "edit"),
            (50_020, "text"),
            (50_030, "document"),
            (50_033, "pane"),
            (50_040, "app_bar"),
            (50_041, "other"),
            (0, "other"),
            (i32::MIN, "other"),
        ] {
            assert_eq!(role(kind), name);
        }
    }
}
