//! What each owner was told last: the elements of its last reading and where it saw the windows. Element ids are
//! `<reading>.<number>`. A new reading replaces the one before, whose ids then mean nothing. The owner that was away
//! the longest is forgotten first.

use std::collections::HashMap;

use rokan_collect::desktop::Rect;

const OWNERS: usize = 4;

pub(crate) struct Known<E> {
    owner: String,
    places: HashMap<String, Rect>,
    reading: String,
    elements: Vec<E>,
}

pub(crate) struct Memory<E>(Vec<Known<E>>);

impl<E> Default for Memory<E> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<E> Memory<E> {
    pub(crate) fn of(&mut self, owner: &str) -> &mut Known<E> {
        let known = match self.0.iter().position(|known| known.owner == owner) {
            Some(at) => self.0.remove(at),
            None => {
                if self.0.len() == OWNERS {
                    self.0.remove(0);
                }
                Known {
                    owner: owner.into(),
                    places: HashMap::new(),
                    reading: String::new(),
                    elements: Vec::new(),
                }
            }
        };
        self.0.push(known);
        self.0.last_mut().expect("it was pushed")
    }
}

impl<E> Known<E> {
    pub(crate) fn read(&mut self, reading: String, elements: Vec<E>) {
        self.reading = reading;
        self.elements = elements;
    }

    pub(crate) fn element(&self, id: &str) -> Option<&E> {
        let (reading, number) = id.split_once('.')?;
        if reading != self.reading {
            return None;
        }
        self.elements.get(number.parse::<usize>().ok()?.checked_sub(1)?)
    }

    pub(crate) fn saw(&mut self, window: &str, place: Rect) {
        self.places.insert(window.into(), place);
    }

    pub(crate) fn saw_all(&mut self, windows: impl IntoIterator<Item = (String, Rect)>) {
        self.places = windows.into_iter().collect();
    }

    pub(crate) fn place(&self, window: &str) -> Option<Rect> {
        self.places.get(window).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_reading_is_stale() {
        let mut memory = Memory::default();
        memory.of("a").read("0a1b".into(), vec!["first", "second"]);
        memory.of("b").read("0a1b".into(), vec!["other"]);
        assert_eq!(memory.of("a").element("0a1b.2"), Some(&"second"));
        for id in ["0a1b.0", "0a1b.3", "0a1c.1", ".1", "0a1b.", "0a1b", "0a1b.-1"] {
            assert_eq!(memory.of("a").element(id), None, "{id}");
        }
        memory.of("a").read("ffff".into(), vec!["new"]);
        assert_eq!(memory.of("a").element("0a1b.1"), None);
        assert_eq!(memory.of("a").element("ffff.1"), Some(&"new"));
        assert_eq!(memory.of("b").element("0a1b.1"), Some(&"other"));
        assert_eq!(memory.of("c").element(".1"), None);
    }

    #[test]
    fn four_owners_are_remembered() {
        let mut memory = Memory::default();
        let place = Rect {
            x: 1,
            y: 2,
            width: 3,
            height: 4,
        };
        for owner in ["a", "b", "c", "d"] {
            memory.of(owner).read("1111".into(), vec![0]);
            memory.of(owner).saw("1-1", place);
        }
        memory.of("a");
        memory.of("e");
        assert_eq!(memory.of("b").place("1-1"), None);
        assert_eq!(memory.of("a").place("1-1"), Some(place));
        memory.of("a").saw_all([("2-1".into(), place)]);
        assert_eq!(memory.of("a").place("1-1"), None);
    }
}
