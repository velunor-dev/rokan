//! Who may use the desktop now. Looking at it never waits. The mouse belongs to one owner from its first use until
//! HOLD passed without another call of that owner. A call that only looks counts as well, and while an operation is
//! under way no time passes. Others stand in line for it in the order they first asked. A waiting client asks again
//! twice a second, and one that has not for GONE leaves the line, so nobody has to say that they gave up.
//!
//! A reservation keeps every other owner from operating the desktop at all. It is got like the mouse. It belongs to the
//! connection that asked last, and ends with that, with its time or with a release. A lost connection or a release also
//! gives up the mouse, unless it is in use; a reservation whose time is over leaves it to HOLD.
//!
//! An owner stays in line while it does something without the mouse, because only that shows whether it needs it. The
//! time comes with each call: `at` to measure with, and `unix` in seconds for what others are shown. `status` leaves
//! `person_idle` to its caller.

use std::time::{Duration, Instant};

use rokan_collect::desktop::{Holder, Status};

const HOLD: Duration = Duration::from_secs(10);
const GONE: Duration = Duration::from_secs(3);

#[derive(Clone, Copy)]
pub(crate) struct Now {
    pub at: Instant,
    pub unix: u64,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Who {
    pub owner: String,
    pub name: String,
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) enum Turn {
    Go,
    Wait { ahead: u32, holder: Option<Holder> },
}

struct Mouse {
    who: Who,
    since: Option<Instant>,
}

struct Reservation {
    who: Who,
    purpose: String,
    end: Instant,
    line: u64,
}

struct Waiting {
    owner: String,
    seen: Instant,
}

#[derive(Default)]
pub(crate) struct Turns {
    mouse: Option<Mouse>,
    reservation: Option<Reservation>,
    line: Vec<Waiting>,
}

impl Turns {
    pub(crate) fn enter(&mut self, now: Now, who: &Who, real: bool) -> Turn {
        self.settle(now.at);
        let reserved = self.reservation.as_ref().map(|reservation| reservation.who.owner == who.owner);
        let place = self.line.iter().position(|waiting| waiting.owner == who.owner);
        let free = self.mouse.as_ref().is_none_or(|mouse| mouse.who.owner == who.owner);
        let mine = self.mouse.is_some() && free;
        let go = match reserved {
            Some(mine) => mine && (!real || free),
            None => !real || mine || free && place.unwrap_or(self.line.len()) == 0,
        };
        if go {
            if real {
                self.leave(&who.owner);
                self.mouse = Some(Mouse { who: who.clone(), since: None });
            } else if let Some(place) = place {
                self.line[place].seen = now.at;
            }
            return Turn::Go;
        }
        let place = place.unwrap_or_else(|| {
            self.line.push(Waiting {
                owner: who.owner.clone(),
                seen: now.at,
            });
            self.line.len() - 1
        });
        self.line[place].seen = now.at;
        Turn::Wait {
            ahead: place as u32,
            holder: self.holder(now),
        }
    }

    pub(crate) fn seen(&mut self, now: Now, owner: &str) {
        self.settle(now.at);
        if let Some(mouse) = self.mouse.as_mut().filter(|mouse| mouse.who.owner == owner)
            && mouse.since.is_some()
        {
            mouse.since = Some(now.at);
        }
    }

    pub(crate) fn used(&mut self, now: Now, who: &Who) {
        self.leave(&who.owner);
        if let Some(mouse) = self.mouse.as_mut().filter(|mouse| mouse.who.owner == who.owner) {
            mouse.since = Some(now.at);
        }
    }

    pub(crate) fn reserve(&mut self, now: Now, who: &Who, minutes: u8, purpose: String, line: u64) -> Turn {
        let in_use = self.mouse.as_ref().is_some_and(|mouse| mouse.who.owner == who.owner && mouse.since.is_none());
        let turn = self.enter(now, who, true);
        if let Turn::Go = turn {
            if !in_use {
                self.used(now, who);
            }
            self.reservation = Some(Reservation {
                who: who.clone(),
                purpose,
                end: now.at + Duration::from_secs(u64::from(minutes) * 60),
                line,
            });
        }
        turn
    }

    pub(crate) fn release(&mut self, owner: &str) {
        self.reservation.take_if(|reservation| reservation.who.owner == owner);
        self.mouse.take_if(|mouse| mouse.who.owner == owner && mouse.since.is_some());
        self.leave(owner);
    }

    pub(crate) fn closed(&mut self, line: u64) {
        if let Some(lost) = self.reservation.take_if(|reservation| reservation.line == line) {
            self.mouse.take_if(|mouse| mouse.who.owner == lost.who.owner && mouse.since.is_some());
        }
    }

    pub(crate) fn status(&mut self, now: Now, owner: &str) -> Status {
        self.settle(now.at);
        let holds = [
            self.reservation.as_ref().map(|reservation| &reservation.who),
            self.mouse.as_ref().map(|mouse| &mouse.who),
        ];
        Status {
            person_idle: 0,
            holder: self.holder(now),
            yours: holds.into_iter().flatten().next().is_some_and(|who| who.owner == owner),
            waiting: self.line.iter().filter(|waiting| waiting.owner != owner).count() as u32,
        }
    }

    fn holder(&self, now: Now) -> Option<Holder> {
        let until = |end: Instant| now.unix + end.saturating_duration_since(now.at).as_secs();
        if let Some(reservation) = &self.reservation {
            return Some(Holder {
                name: reservation.who.name.clone(),
                purpose: Some(reservation.purpose.clone()),
                until: until(reservation.end),
            });
        }
        self.mouse.as_ref().map(|mouse| Holder {
            name: mouse.who.name.clone(),
            purpose: None,
            until: until(mouse.since.unwrap_or(now.at) + HOLD),
        })
    }

    fn settle(&mut self, at: Instant) {
        self.mouse.take_if(|mouse| mouse.since.is_some_and(|since| at >= since + HOLD));
        self.reservation.take_if(|reservation| at >= reservation.end);
        self.line.retain(|waiting| at <= waiting.seen + GONE);
    }

    fn leave(&mut self, owner: &str) {
        self.line.retain(|waiting| waiting.owner != owner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Clock(Instant);

    impl Clock {
        fn at(&self, milliseconds: u64) -> Now {
            Now {
                at: self.0 + Duration::from_millis(milliseconds),
                unix: 1000 + milliseconds / 1000,
            }
        }
    }

    fn setup() -> (Turns, Clock, [Who; 3]) {
        let who = |name: &str| Who {
            owner: name.to_lowercase(),
            name: name.into(),
        };
        (Turns::default(), Clock(Instant::now()), ["A", "B", "C"].map(who))
    }

    fn holder(name: &str, purpose: Option<&str>, until: u64) -> Option<Holder> {
        Some(Holder {
            name: name.into(),
            purpose: purpose.map(Into::into),
            until,
        })
    }

    fn waits(turn: Turn) -> u32 {
        match turn {
            Turn::Wait { ahead, .. } => ahead,
            Turn::Go => panic!("it went ahead"),
        }
    }

    #[test]
    fn one_owner_holds_the_mouse() {
        let (mut turns, clock, [a, b, _]) = setup();
        assert_eq!(turns.enter(clock.at(0), &a, true), Turn::Go);
        let wait = Turn::Wait {
            ahead: 0,
            holder: holder("A", None, 1012),
        };
        assert_eq!(turns.enter(clock.at(2000), &b, true), wait);
        assert_eq!(turns.enter(clock.at(2000), &b, false), Turn::Go);
        turns.used(clock.at(3000), &a);
        assert_eq!(turns.enter(clock.at(3000), &a, true), Turn::Go);
    }

    #[test]
    fn ten_idle_seconds_give_it_up() {
        let (mut turns, clock, [a, b, _]) = setup();
        turns.enter(clock.at(0), &a, true);
        waits(turns.enter(clock.at(14_999), &b, true));
        turns.used(clock.at(15_000), &a);
        turns.seen(clock.at(20_000), "a");
        turns.seen(clock.at(21_000), "b");
        waits(turns.enter(clock.at(29_999), &b, true));
        assert_eq!(turns.enter(clock.at(30_000), &b, true), Turn::Go);
    }

    #[test]
    fn waiting_owners_go_in_order() {
        let (mut turns, clock, [a, b, c]) = setup();
        turns.enter(clock.at(0), &a, true);
        assert_eq!(waits(turns.enter(clock.at(100), &b, true)), 0);
        assert_eq!(waits(turns.enter(clock.at(200), &c, true)), 1);
        turns.used(clock.at(300), &a);
        turns.release("a");
        assert_eq!(waits(turns.enter(clock.at(400), &c, true)), 1);
        assert_eq!(waits(turns.enter(clock.at(500), &a, true)), 2);
        assert_eq!(turns.enter(clock.at(600), &b, false), Turn::Go);
        assert_eq!(turns.enter(clock.at(600), &b, true), Turn::Go);
        assert_eq!(waits(turns.enter(clock.at(700), &c, true)), 0);
        assert_eq!(waits(turns.enter(clock.at(700), &a, true)), 1);
    }

    #[test]
    fn an_owner_that_stops_asking_leaves_the_queue() {
        let (mut turns, clock, [a, b, c]) = setup();
        turns.enter(clock.at(0), &a, true);
        waits(turns.enter(clock.at(0), &b, true));
        assert_eq!(waits(turns.enter(clock.at(3000), &c, true)), 1);
        assert_eq!(waits(turns.enter(clock.at(3001), &c, true)), 0);
        waits(turns.enter(clock.at(3500), &b, true));
        turns.used(clock.at(4000), &c);
        assert_eq!(waits(turns.enter(clock.at(4500), &b, true)), 0);
    }

    #[test]
    fn a_reservation_holds_back_every_operation_but_no_view() {
        let (mut turns, clock, [a, b, _]) = setup();
        assert_eq!(turns.reserve(clock.at(0), &a, 10, "tests".into(), 1), Turn::Go);
        for real in [false, true] {
            let wait = Turn::Wait {
                ahead: 0,
                holder: holder("A", Some("tests"), 1600),
            };
            assert_eq!(turns.enter(clock.at(60_000), &b, real), wait);
            assert_eq!(turns.enter(clock.at(60_000), &a, real), Turn::Go);
        }
        turns.seen(clock.at(60_000), "b");
        assert_eq!(turns.reserve(clock.at(61_000), &a, 1, "more".into(), 2), Turn::Go);
        assert_eq!(turns.status(clock.at(61_000), "b").holder, holder("A", Some("more"), 1121));
    }

    #[test]
    fn a_reservation_ends_by_time_release_and_lost_line() {
        let (mut turns, clock, [a, b, _]) = setup();
        turns.reserve(clock.at(0), &a, 1, String::new(), 1);
        waits(turns.enter(clock.at(59_999), &b, false));
        assert_eq!(turns.enter(clock.at(60_000), &b, false), Turn::Go);
        turns.used(clock.at(60_000), &b);
        turns.reserve(clock.at(60_000), &a, 1, String::new(), 1);
        turns.release("b");
        waits(turns.enter(clock.at(60_000), &b, false));
        turns.release("a");
        assert_eq!(turns.enter(clock.at(60_000), &b, true), Turn::Go);
        turns.used(clock.at(60_000), &b);
        turns.reserve(clock.at(70_000), &a, 1, String::new(), 1);
        turns.reserve(clock.at(70_000), &a, 1, String::new(), 2);
        turns.closed(1);
        waits(turns.enter(clock.at(70_000), &b, false));
        turns.closed(2);
        assert_eq!(turns.enter(clock.at(70_000), &b, false), Turn::Go);
    }

    #[test]
    fn a_lost_line_gives_the_mouse_back_too() {
        let (mut turns, clock, [a, b, _]) = setup();
        assert_eq!(turns.reserve(clock.at(0), &a, 5, "tests".into(), 1), Turn::Go);
        turns.closed(2);
        assert_eq!(waits(turns.enter(clock.at(100), &b, true)), 0);
        turns.closed(1);
        assert_eq!(turns.enter(clock.at(200), &b, true), Turn::Go);
    }

    #[test]
    fn a_reservation_waits_for_the_mouse_too() {
        let (mut turns, clock, [a, b, c]) = setup();
        turns.enter(clock.at(0), &a, true);
        assert_eq!(waits(turns.reserve(clock.at(0), &b, 5, String::new(), 1)), 0);
        assert_eq!(waits(turns.enter(clock.at(0), &c, true)), 1);
        turns.used(clock.at(1000), &a);
        waits(turns.enter(clock.at(2500), &c, true));
        waits(turns.reserve(clock.at(2500), &b, 5, String::new(), 1));
        waits(turns.enter(clock.at(5000), &c, true));
        waits(turns.reserve(clock.at(5000), &b, 5, String::new(), 1));
        waits(turns.enter(clock.at(8000), &c, true));
        waits(turns.reserve(clock.at(8000), &b, 5, String::new(), 1));
        assert_eq!(waits(turns.enter(clock.at(11_000), &c, true)), 1);
        assert_eq!(turns.reserve(clock.at(11_000), &b, 5, String::new(), 1), Turn::Go);
        waits(turns.enter(clock.at(11_000), &c, false));
    }

    #[test]
    fn status_names_the_holder() {
        let (mut turns, clock, [a, b, c]) = setup();
        let status = |holder, yours, waiting| Status {
            person_idle: 0,
            holder,
            yours,
            waiting,
        };
        assert_eq!(turns.status(clock.at(0), "a"), status(None, false, 0));
        turns.enter(clock.at(0), &a, true);
        turns.used(clock.at(1000), &a);
        waits(turns.enter(clock.at(2000), &b, true));
        assert_eq!(turns.status(clock.at(2000), "a"), status(holder("A", None, 1011), true, 1));
        assert_eq!(turns.status(clock.at(2000), "b"), status(holder("A", None, 1011), false, 0));
        turns.release("a");
        turns.used(clock.at(2000), &b);
        turns.reserve(clock.at(2000), &c, 1, "tests".into(), 1);
        assert_eq!(turns.status(clock.at(3000), "a"), status(holder("C", Some("tests"), 1062), false, 0));
    }
}
