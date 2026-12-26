//! Whether a person uses the computer. Windows only tells when the last input was, not whose. What this process sends
//! has a time as well, and any other time belongs to a person, also over RDP. Since the own input takes the place of
//! the time before, `seen` has to be asked before each input is sent, and what it saw of a person is kept in `last`.
//!
//! A mouse that is a little away from where it was put was pushed by a desk or a cable. That place stays until this
//! process moves the mouse or a person was there, so that a slow hand adds up. A time that changed while the mouse
//! stayed where it was seen last is a key or a click, unless it is known that it did nothing: some programs send the
//! mouse nowhere to keep the screen on. Only an event that a program sent, without a button, a wheel or a move, counts
//! as that. Other input by a program, as of one for remote control, is a person's. Such an event takes the place of the
//! time before too, so buttons and wheels have a time of their own. Such an event is taken for ours only near the place
//! where the mouse was put. Before anything else was seen, or with the mouse elsewhere, it may hide a person.
//!
//! Times are the milliseconds since Windows started, which begin again after 49 days. They go in steps of up to 16,
//! which is why STEPS is 32. Windows does not say when it drops what was sent, but then the time of the last input
//! stays. Right after other input a time that stayed proves nothing, as the two may be the same (`dropped`).
//!
//! shortcut: before the first own input a push cannot be told from a person and costs up to a minute. So does the last
//! event that did nothing before anybody listened (windows/desk/presence.rs). A person whose input has the same time as
//! the own one is noticed with the next. So is a key that is followed by an event that does nothing before anybody
//! looked, which is within 250 ms while somebody listens. Listen all the time if the minute matters, and to the
//! keyboard too if the last two do.

const REST: u32 = 60_000;
const STEPS: u32 = 32;
const SHAKE: u32 = 5;

#[derive(Default)]
pub(crate) struct Person {
    ours: Option<u32>,
    put: Option<(i32, i32)>,
    at: (i32, i32),
    last: Option<u32>,
}

impl Person {
    pub(crate) fn sent(&mut self, tick: u32, cursor: (i32, i32)) {
        self.ours = Some(tick);
        self.at = cursor;
        self.put.get_or_insert(cursor);
    }

    pub(crate) fn placed(&mut self, cursor: (i32, i32)) {
        self.put = Some(cursor);
        self.at = cursor;
    }

    pub(crate) fn is_new(&self, tick: u32, cursor: (i32, i32)) -> bool {
        ![self.ours, self.last].contains(&Some(tick)) && cursor == self.at
    }

    fn nothing(&mut self, tick: u32, cursor: (i32, i32)) {
        if self.put.is_some_and(|put| is_near(cursor, put)) {
            self.ours = Some(tick);
        }
    }

    pub(crate) fn heard(&mut self, now: u32, tick: u32, cursor: (i32, i32), events: &Events) -> Option<u32> {
        if let Some(press) = events.press
            && self.last.is_none_or(|last| press.wrapping_sub(last).cast_signed() > 0)
        {
            self.last = Some(press);
        }
        if events.nothing(tick) == Some(true) {
            self.nothing(tick, cursor);
        }
        self.seen(now, tick, cursor)
    }

    pub(crate) fn seen(&mut self, now: u32, tick: u32, cursor: (i32, i32)) -> Option<u32> {
        if let (Some(ours), Some(put)) = (self.ours.as_mut(), self.put)
            && *ours != tick
            && cursor != self.at
            && is_near(cursor, put)
        {
            *ours = tick;
        }
        self.at = cursor;
        if self.ours != Some(tick) {
            self.last = Some(tick);
            self.put = Some(cursor);
        }
        let left = REST.checked_sub(now.wrapping_sub(self.last?))?;
        (left > 0).then(|| left.div_ceil(1000))
    }

    pub(crate) fn last(&self) -> Option<u32> {
        self.last
    }
}

fn is_near(cursor: (i32, i32), put: (i32, i32)) -> bool {
    cursor.0.abs_diff(put.0) <= SHAKE && cursor.1.abs_diff(put.1) <= SHAKE
}

#[derive(Clone, Copy)]
pub(crate) struct Event {
    pub sent: bool,
    pub absolute: bool,
    pub buttons: u32,
    pub by: (i32, i32),
}

impl Event {
    fn does_nothing(self) -> bool {
        self.sent && !self.absolute && self.buttons == 0 && self.by == (0, 0)
    }
}

#[derive(Default)]
pub(crate) struct Events {
    nothing: [Option<u32>; 8],
    next: usize,
    something: Option<u32>,
    press: Option<u32>,
}

impl Events {
    pub(crate) fn add(&mut self, time: u32, event: Event) {
        if event.buttons != 0 {
            self.press = Some(time);
        }
        if !event.does_nothing() {
            self.something = Some(time);
        } else if self.nothing(time) != Some(true) {
            self.nothing[self.next] = Some(time);
            self.next = (self.next + 1) % self.nothing.len();
        }
    }

    pub(crate) fn nothing(&self, time: u32) -> Option<bool> {
        if self.something == Some(time) {
            return Some(false);
        }
        self.nothing.contains(&Some(time)).then_some(true)
    }
}

pub(crate) fn dropped(before: u32, after: u32, now: u32) -> bool {
    before == after && now.wrapping_sub(before) >= STEPS
}

#[cfg(test)]
mod tests {
    use super::*;

    const REST_OVER: u32 = 1_000_000;
    const RI_CLICK: u32 = 1;
    const RI_WHEEL: u32 = 0x0078_0400;
    const AT: (i32, i32) = (100, 100);

    fn person() -> Person {
        let mut person = Person::default();
        assert_eq!(person.seen(REST_OVER, 1000, AT), None);
        person.sent(REST_OVER, AT);
        person
    }

    #[test]
    fn our_own_nudge_is_not_a_person() {
        let mut person = person();
        for later in [0, 10, 59_000, 3_600_000] {
            assert_eq!(person.seen(REST_OVER + later, REST_OVER, AT), None);
        }
        assert_eq!(person.last(), Some(1000));
    }

    #[test]
    fn a_nudge_does_not_hide_a_person() {
        let mut person = Person::default();
        assert_eq!(person.seen(20_000, 10_000, AT), Some(50));
        person.sent(20_000, AT);
        assert_eq!(person.seen(20_000, 20_000, AT), Some(50));
        assert_eq!(person.seen(69_001, 20_000, AT), Some(1));
        assert_eq!(person.seen(70_000, 20_000, AT), None);
    }

    #[test]
    fn a_person_is_seen_between_batches() {
        let mut person = person();
        person.sent(REST_OVER + 20, (200, 100));
        assert_eq!(person.seen(REST_OVER + 40, REST_OVER + 20, (200, 100)), None);
        assert_eq!(person.seen(REST_OVER + 60, REST_OVER + 47, (230, 90)), Some(60));
        person.sent(REST_OVER + 60, (230, 90));
        assert_eq!(person.seen(REST_OVER + 80, REST_OVER + 60, (230, 90)), Some(60));
    }

    #[test]
    fn a_small_shake_is_ignored_and_adds_up() {
        let mut person = person();
        for step in 1..=5 {
            let tick = REST_OVER + 100 * step;
            assert_eq!(person.seen(tick, tick, (100 + step as i32, 100 - step as i32)), None, "{step}");
        }
        assert_eq!(person.seen(REST_OVER + 600, REST_OVER + 600, (106, 95)), Some(60));
        let mut fresh = Person::default();
        assert_eq!(fresh.seen(5000, 5000, (1, 1)), Some(60));
    }

    #[test]
    fn a_shake_does_not_hide_the_keys_after_it() {
        let mut person = person();
        assert_eq!(person.seen(REST_OVER + 100, REST_OVER + 100, (102, 100)), None);
        assert_eq!(person.seen(REST_OVER + 200, REST_OVER + 200, (102, 100)), Some(60));
    }

    #[test]
    fn a_slow_hand_adds_up_while_we_type() {
        let mut person = person();
        assert_eq!(person.seen(REST_OVER + 20, REST_OVER + 10, (103, 100)), None);
        person.sent(REST_OVER + 20, (103, 100));
        assert_eq!(person.seen(REST_OVER + 40, REST_OVER + 30, (106, 100)), Some(60));
    }

    #[test]
    fn a_shake_is_counted_from_where_the_mouse_was_put() {
        let mut person = person();
        person.sent(REST_OVER + 20, (500, 500));
        person.placed((500, 500));

        assert_eq!(person.seen(REST_OVER + 40, REST_OVER + 30, (503, 500)), None);
        assert_eq!(person.seen(REST_OVER + 60, REST_OVER + 50, (506, 500)), Some(60));
        person.sent(REST_OVER + 200_000, (506, 500));
        assert_eq!(person.seen(REST_OVER + 200_100, REST_OVER + 200_050, (508, 500)), None);
    }

    #[test]
    fn a_key_without_movement_is_a_person() {
        let mut person = person();
        assert_eq!(person.seen(REST_OVER + 5000, REST_OVER + 4000, AT), Some(59));
    }

    #[test]
    fn only_a_program_that_sends_nothing_does_nothing() {
        let nothing = Event {
            sent: true,
            absolute: false,
            buttons: 0,
            by: (0, 0),
        };
        assert!(nothing.does_nothing());
        for event in [
            Event { sent: false, ..nothing },
            Event { absolute: true, ..nothing },
            Event { buttons: 1, ..nothing },
            Event { buttons: RI_WHEEL, ..nothing },
            Event { by: (1, 0), ..nothing },
            Event { by: (0, -1), ..nothing },
        ] {
            assert!(!event.does_nothing());
        }
        let mut events = Events::default();
        assert_eq!(events.nothing(5), None);
        for time in [5, 5, 6, 7, 8, 9, 10, 11, 12] {
            events.add(time, nothing);
        }
        assert_eq!((events.nothing(5), events.nothing(12)), (Some(true), Some(true)));
        events.add(13, nothing);
        assert_eq!((events.nothing(5), events.nothing(6)), (None, Some(true)));
        events.add(13, Event { by: (1, 0), ..nothing });
        events.add(13, nothing);
        assert_eq!(events.nothing(13), Some(false), "a person moved it at the same time");
    }

    #[test]
    fn what_did_nothing_is_not_a_person() {
        let mut person = person();
        for tick in [REST_OVER + 100, REST_OVER + 50_100] {
            assert!(person.is_new(tick, AT));
            person.nothing(tick, AT);
            assert!(!person.is_new(tick, AT));
            assert_eq!(person.seen(tick + 10, tick, AT), None);
        }
        assert_eq!(person.last(), Some(1000));
        assert_eq!(person.seen(REST_OVER + 60_000, REST_OVER + 60_000, AT), Some(60));
        person.nothing(REST_OVER + 70_000, AT);
        assert_eq!(person.seen(REST_OVER + 70_000, REST_OVER + 70_000, AT), Some(50));
    }

    #[test]
    fn a_press_is_not_hidden_by_what_did_nothing_after_it() {
        let nothing = Event {
            sent: true,
            absolute: false,
            buttons: 0,
            by: (0, 0),
        };
        for buttons in [RI_CLICK, RI_WHEEL] {
            let (mut person, mut events) = (person(), Events::default());
            events.add(REST_OVER + 100, Event { buttons, ..nothing });
            events.add(REST_OVER + 5_100, nothing);
            assert_eq!(person.heard(REST_OVER + 5_100, REST_OVER + 5_100, AT, &events), Some(55));
            assert_eq!(person.last(), Some(REST_OVER + 100));
            events.add(REST_OVER + 60_100, nothing);
            assert_eq!(person.heard(REST_OVER + 60_100, REST_OVER + 60_100, AT, &events), None);
        }
        let (mut person, mut events) = (person(), Events::default());
        events.add(REST_OVER + 100, nothing);
        assert_eq!(person.heard(REST_OVER + 100, REST_OVER + 100, AT, &events), None);
    }

    #[test]
    fn a_press_counts_when_the_clock_wraps() {
        let nothing = Event {
            sent: true,
            absolute: false,
            buttons: 0,
            by: (0, 0),
        };
        let mut person = Person::default();
        person.seen(u32::MAX - 100_000, u32::MAX - 100_000, AT);
        let mut events = Events::default();
        events.add(500, Event { buttons: RI_CLICK, ..nothing });
        events.add(1_500, nothing);
        assert_eq!(person.heard(1_500, 1_500, AT, &events), Some(59));
        person.seen(3_000, 3_000, AT);
        events.add(4_000, nothing);
        assert_eq!(person.heard(4_000, 4_000, AT, &events), Some(59), "the older press takes nothing back");
        assert_eq!(person.last(), Some(3_000));
    }

    #[test]
    fn nothing_does_not_hide_a_person() {
        let mut fresh = Person::default();
        fresh.nothing(5000, AT);
        assert_eq!(fresh.seen(5000, 5000, AT), Some(60), "nobody knows what was before");
        let mut person = person();
        person.nothing(REST_OVER + 100, (300, 100));
        assert_eq!(person.seen(REST_OVER + 100, REST_OVER + 100, (300, 100)), Some(60), "the mouse went away");
    }

    #[test]
    fn dropped_input_is_noticed() {
        assert!(dropped(1000, 1000, 1032));
        assert!(!dropped(1000, 1000, 1031), "the clock may not have moved");
        assert!(!dropped(1000, 1040, 1040));
        assert!(dropped(u32::MAX - 9, u32::MAX - 9, 100));
    }

    #[test]
    fn sixty_seconds_count_down() {
        let mut person = person();
        let tick = REST_OVER + 1000;
        for (later, left) in [
            (0, Some(60)),
            (1, Some(60)),
            (1000, Some(59)),
            (59_999, Some(1)),
            (60_000, None),
            (90_000, None),
        ] {
            assert_eq!(person.seen(tick + later, tick, AT), left, "{later}");
        }
    }

    #[test]
    fn the_clock_may_wrap() {
        let mut person = Person::default();
        let before = u32::MAX - 9_999;
        assert_eq!(person.seen(before.wrapping_add(20_000), before, AT), Some(40));
        person.sent(10_000, AT);
        assert_eq!(person.seen(50_000, 10_000, AT), None);
    }
}
