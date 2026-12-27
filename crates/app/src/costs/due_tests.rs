use super::domain::Found;
use super::*;
use jiff::civil::date;

const TODAY: Date = date(2026, 12, 24);

fn every(count: u16, unit: CycleUnit) -> Cycle {
    Cycle::Every { count, unit }
}

fn entry(kind: CostKind, cycle: Cycle, due: Option<Due>) -> CostEntry {
    CostEntry {
        kind,
        name: "example".to_owned(),
        hosts: vec![],
        vendor: String::new(),
        price: None,
        cycle,
        due,
        pinned: false,
        auto_renew: false,
        notes: String::new(),
        registry: None,
    }
}

fn manual(cycle: Cycle, start: Date, renewed: u32) -> CostEntry {
    entry(CostKind::Host, cycle, Some(Due { start, renewed }))
}

fn domain(registry: Option<Registry>) -> CostEntry {
    CostEntry {
        registry,
        ..entry(CostKind::Domain, every(1, CycleUnit::Year), None)
    }
}

fn found(expires: Date, phase: Phase) -> Found {
    Found::Registered {
        expires: Some(Expires::On(expires)),
        registrar: Some("Example Registrar".to_owned()),
        phase,
    }
}

fn seen(answers: &[Found]) -> Option<Registry> {
    answers.iter().fold(None, |old, found| absorb(old.as_ref(), found))
}

fn at(entry: &CostEntry, today: Date) -> Standing {
    standing(entry, today, &TimeZone::UTC)
}

fn shown(entry: &CostEntry, today: Date) -> Date {
    at(entry, today).date.unwrap()
}

#[test]
fn dates_do_not_drift() {
    use CycleUnit::{Day, Month, Year};
    let january = date(2027, 1, 31);
    let leap = date(2028, 2, 29);
    for (cycle, start, renewed, expected) in [
        (every(1, Month), january, 0, january),
        (every(1, Month), january, 1, date(2027, 2, 28)),
        (every(1, Month), january, 2, date(2027, 3, 31)),
        (every(1, Month), january, 12, date(2028, 1, 31)),
        (every(1, Month), january, 24, date(2029, 1, 31)),
        (every(1, Month), january, 13, date(2028, 2, 29)),
        (every(1, Year), leap, 1, date(2029, 2, 28)),
        (every(1, Year), leap, 4, date(2032, 2, 29)),
        (every(3, Year), january, 1, date(2030, 1, 31)),
        (every(45, Day), january, 1, date(2027, 3, 17)),
        (every(45, Day), january, 2, date(2027, 5, 1)),
        (every(18, Month), january, 1, date(2028, 7, 31)),
    ] {
        assert_eq!(shown(&manual(cycle, start, renewed), TODAY), expected, "{cycle:?} {renewed}");
    }

    let mut monthly = manual(every(1, Month), january, 0);
    let late = Standing {
        date: Some(january),
        days: Some(-1),
        ..Standing::default()
    };
    assert_eq!(at(&monthly, date(2027, 2, 1)), late);
    monthly.auto_renew = true;
    for (today, expected, days) in [
        (january, january, 0),
        (date(2027, 2, 1), date(2027, 2, 28), 27),
        (date(2027, 2, 28), date(2027, 2, 28), 0),
        (date(2027, 3, 1), date(2027, 3, 31), 30),
    ] {
        let standing = at(&monthly, today);
        assert_eq!((standing.date, standing.days), (Some(expected), Some(days)), "{today}");
    }

    for cycle in [Cycle::Once, Cycle::Usage] {
        assert_eq!(at(&manual(cycle, january, 0), TODAY), Standing::default());
    }
    assert_eq!(at(&entry(CostKind::Host, every(1, Month), None), TODAY), Standing::default());
}

#[test]
fn a_renewal_adds_one_period() {
    let mut overdue = manual(every(1, CycleUnit::Month), date(2026, 8, 31), 0);
    for expected in [date(2026, 9, 30), date(2026, 10, 31)] {
        assert_eq!(renewed(&overdue, TODAY), expected);
        overdue.due.as_mut().unwrap().renewed += 1;
        assert_eq!(shown(&overdue, TODAY), expected);
    }
    assert_eq!(renewed(&domain(None), TODAY), date(2027, 12, 24));
}

#[test]
fn turning_auto_renewal_off_keeps_the_date() {
    let mut entry = manual(every(1, CycleUnit::Month), date(2027, 1, 31), 0);
    entry.auto_renew = true;
    let today = date(2029, 2, 10);
    let before = shown(&entry, today);
    assert_eq!(before, date(2029, 2, 28));
    settle_auto(&mut entry, today);
    entry.auto_renew = false;
    assert_eq!(shown(&entry, today), before);
    assert_eq!(shown(&entry, date(2029, 3, 1)), before);
    assert_eq!(renewed(&entry, today), date(2029, 3, 31));

    let mut once = manual(Cycle::Once, date(2020, 1, 1), 0);
    settle_auto(&mut once, today);
    assert_eq!(once.due.unwrap().renewed, 0);
}

#[test]
fn registry_times_become_local_dates() {
    let expires = Expires::At("2027-08-13T20:00:00Z".parse().unwrap());
    let mut entry = domain(absorb(
        None,
        &Found::Registered {
            expires: Some(expires),
            registrar: None,
            phase: Phase::Active,
        },
    ));
    entry.due = Some(Due {
        start: date(2027, 6, 30),
        renewed: 0,
    });
    let shanghai = TimeZone::fixed(jiff::tz::offset(8));
    let local = standing(&entry, TODAY, &shanghai);
    assert_eq!((local.date, local.from_registry), (Some(date(2027, 8, 14)), true));
    assert_eq!(shown(&entry, TODAY), date(2027, 8, 13));
    entry.pinned = true;
    let pinned = standing(&entry, TODAY, &shanghai);
    assert_eq!((pinned.date, pinned.from_registry), (Some(date(2027, 6, 30)), false));
}

#[test]
fn the_grace_period_is_not_a_renewal() {
    use Phase::{Active, AutoRenewed, PendingDelete, Redemption};
    let (old, new) = (date(2026, 12, 22), date(2027, 12, 22));
    let history = |dates: &[(Date, Phase)]| seen(&dates.iter().map(|(date, phase)| found(*date, *phase)).collect::<Vec<_>>());
    for (name, dates, auto_renew, date, unconfirmed) in [
        ("with a date before", &[(old, Active), (new, AutoRenewed)][..], false, old, true),
        ("asked again", &[(old, Active), (new, AutoRenewed), (new, AutoRenewed)], false, old, true),
        ("without a date before", &[(new, AutoRenewed)], false, old, true),
        ("a date before that is not earlier", &[(new, Active), (new, AutoRenewed)], false, old, true),
        ("with automatic renewal", &[(old, Active), (new, AutoRenewed)], true, new, false),
        ("over", &[(old, Active), (new, AutoRenewed), (new, Active)], false, new, false),
        ("then redemption", &[(old, Active), (new, AutoRenewed), (new, Redemption)], false, old, false),
        ("then deletion", &[(old, Active), (new, AutoRenewed), (new, PendingDelete)], true, old, false),
        ("redemption at first sight", &[(new, Redemption)], false, old, false),
        ("redemption with the old date", &[(old, Active), (old, Redemption)], false, old, false),
    ] {
        let mut entry = domain(history(dates));
        entry.auto_renew = auto_renew;
        let standing = at(&entry, TODAY);
        assert_eq!(
            (standing.date, standing.unconfirmed, standing.from_registry),
            (Some(date), unconfirmed, true),
            "{name}"
        );
        assert_eq!(needs_action(&standing, 30, auto_renew), date == old, "{name}");
    }

    let registry = history(&[(date(2026, 12, 20), Active), (new, AutoRenewed)]).unwrap();
    assert_eq!(registry.held, Some(Expires::On(date(2026, 12, 20))));
    let mut confirmed = domain(Some(Registry {
        confirmed: registry.expires,
        ..registry
    }));
    assert_eq!((shown(&confirmed, TODAY), at(&confirmed, TODAY).unconfirmed), (new, false));
    confirmed.registry = absorb(confirmed.registry.as_ref(), &found(new, AutoRenewed));
    assert_eq!(shown(&confirmed, TODAY), new);
    for time in ["2027-12-22T04:00:00Z", "2027-12-22T12:00:00Z"] {
        let timed = Found::Registered {
            expires: Some(Expires::At(time.parse().unwrap())),
            registrar: None,
            phase: AutoRenewed,
        };
        confirmed.registry = absorb(confirmed.registry.as_ref(), &timed);
        assert!(!at(&confirmed, TODAY).unconfirmed, "{time}");
    }
    let lost = absorb(confirmed.registry.as_ref(), &found(new, Redemption));
    assert_eq!(shown(&domain(lost), TODAY), date(2026, 12, 20));
    let mut by_hand = domain(absorb(confirmed.registry.as_ref(), &found(new, Redemption)));
    by_hand.pinned = true;
    by_hand.due = Some(Due {
        start: date(2028, 1, 1),
        renewed: 0,
    });
    assert_eq!(shown(&by_hand, TODAY), date(2026, 12, 20), "lost whatever was entered");
    assert_eq!(entered(&by_hand, TODAY), Some(date(2028, 1, 1)));
    let active = absorb(confirmed.registry.as_ref(), &found(new, Active)).unwrap();
    assert_eq!((active.held, active.confirmed), (None, None));

    assert!(absorb(confirmed.registry.as_ref(), &Found::NotFound) == confirmed.registry);
    assert!(absorb(None, &Found::NotFound).is_none());
}

#[test]
fn a_lost_domain_needs_no_date() {
    use Phase::{Active, AutoRenewed, PendingDelete, Redemption};
    let (old, new) = (date(2026, 12, 22), date(2027, 12, 22));
    let undated = |phase| Found::Registered {
        expires: None,
        registrar: None,
        phase,
    };
    for phase in [Redemption, PendingDelete] {
        for (name, answers, due, expected) in [
            ("the date before", vec![found(old, Active)], None, Some(old)),
            (
                "the date before the extension",
                vec![found(old, Active), found(new, AutoRenewed)],
                None,
                Some(old),
            ),
            ("never had a date", vec![undated(Active)], None, None),
            ("a passed date by hand", vec![], Some(old), Some(old)),
            ("a later date by hand", vec![], Some(new), None),
        ] {
            for (auto_renew, pinned) in [(false, false), (true, false), (false, true)] {
                let mut entry = domain(seen(&[answers.clone(), vec![undated(phase)]].concat()));
                entry.due = due.map(|start| Due { start, renewed: 0 });
                (entry.auto_renew, entry.pinned) = (auto_renew, pinned);
                let standing = at(&entry, TODAY);
                let expected = expected.filter(|_| !(auto_renew && due.is_some()));
                assert_eq!(standing.date, expected, "{phase:?} {name} {auto_renew} {pinned}");
                assert!(standing.from_registry && needs_action(&standing, 7, auto_renew), "{phase:?} {name}");
            }
        }
    }
    let kept = absorb(seen(&[found(old, Active)]).as_ref(), &undated(Active)).unwrap();
    assert_eq!(kept.expires, None, "a registry that no longer publishes dates");
}

#[test]
fn reminder_stages() {
    use Stage::{Ahead, Overdue};
    let (year, month) = (every(1, CycleUnit::Year), every(1, CycleUnit::Month));
    for (setting, cycle, expected) in [
        (Some(30), year, Some(30)),
        (Some(14), year, Some(14)),
        (Some(3), year, Some(3)),
        (None, year, None),
        (Some(30), month, Some(7)),
        (Some(3), month, Some(3)),
        (None, month, None),
        (Some(30), every(2, CycleUnit::Month), Some(7)),
        (Some(30), every(3, CycleUnit::Month), Some(30)),
        (Some(30), every(89, CycleUnit::Day), Some(7)),
        (Some(30), every(90, CycleUnit::Day), Some(30)),
    ] {
        assert_eq!(first_stage(setting, &cycle), expected, "{setting:?} {cycle:?}");
    }

    let days = [31, 30, 8, 7, 1, 0, -1, -20];
    let (a30, a14, a7, a3) = (Some(Ahead(30)), Some(Ahead(14)), Some(Ahead(7)), Some(Ahead(3)));
    let (a1, a0, over) = (Some(Ahead(1)), Some(Ahead(0)), Some(Overdue));
    for (first, auto_renew, sent, expected) in [
        (30, false, None, [None, a30, a30, a7, a1, a0, over, over]),
        (30, false, a30, [None, None, None, a7, a1, a0, over, over]),
        (30, false, a7, [None, None, None, None, a1, a0, over, over]),
        (30, false, a1, [None, None, None, None, None, a0, over, over]),
        (30, false, a0, [None; 8]),
        (30, false, over, [None; 8]),
        (14, false, None, [None, None, a14, a7, a1, a0, over, over]),
        (14, false, a14, [None, None, None, a7, a1, a0, over, over]),
        (7, false, None, [None, None, None, a7, a1, a0, over, over]),
        (3, false, None, [None, None, None, None, a1, a0, over, over]),
        (3, false, a3, [None, None, None, None, a1, a0, over, over]),
        (30, true, None, [None, a30, a30, a30, a30, a30, None, None]),
        (30, true, a30, [None; 8]),
        (14, true, a30, [None; 8]),
        (7, true, None, [None, None, None, a7, a7, a7, None, None]),
    ] {
        assert_eq!(
            days.map(|days| due_stage(days, first, auto_renew, sent)),
            expected,
            "{first} {auto_renew} {sent:?}"
        );
    }
    assert_eq!([4, 3, 2].map(|days| due_stage(days, 3, false, None)), [None, a3, a3]);
}

#[test]
fn what_needs_action() {
    let within = |days| Standing { days, ..Standing::default() };
    for (days, window, auto_renew, expected) in [
        (Some(30), 30, false, true),
        (Some(31), 30, false, false),
        (Some(8), 7, false, false),
        (Some(0), 30, true, false),
        (Some(-1), 30, true, true),
        (Some(-1), 7, false, true),
        (None, 30, false, false),
    ] {
        assert_eq!(needs_action(&within(days), window, auto_renew), expected, "{days:?} {window} {auto_renew}");
    }
}
