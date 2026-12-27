use super::local::{FILE, FaultKind, Local, Looked};
use super::lookup::{Fault, Found};
use super::tests::{EMPTY, Env, REGISTRAR, TODAY, ZH, at, by_hand, domain, env, env_with, facts, found, known, monthly};
use super::*;
use crate::backend::Backend;
use crate::backend::mock::{MockBackend, MockScenario, method};
use crate::testing::{seconds, set_clock, turn, until};
use jiff::civil::date;
use rokan_core::costs::{CostEntry, Cycle, Phase};
use std::fs;
use std::time::Duration;

const HOUR: u64 = 3600;

impl Env {
    fn set_looked(&self, id: Uuid, looked: Looked) {
        self.costs().inner.edit(|state| {
            state.local.looked.insert(id, looked);
            true
        });
    }

    async fn look_up(&self, id: Uuid) {
        self.costs().look_up(id.to_string());
        seconds(2).await;
    }
}

fn second(day: Date, hour: i8, minute: i64) -> i64 {
    at(day, hour) as i64 / 1000 + minute * 60
}

#[tokio::test(start_paused = true)]
async fn states_of_a_domain() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    let lost = date(2026, 11, 18);
    let entries = vec![
        domain("example.org", Some(known(Some(date(2027, 8, 30)), Phase::Active))),
        by_hand(date(2027, 5, 4), domain("example.de", Some(known(None, Phase::Active)))),
        domain("exmaple.org", None),
        domain("old-project.net", Some(known(Some(date(2027, 12, 22)), Phase::AutoRenewed))),
        domain("old-shop.net", Some(known(Some(lost), Phase::Redemption))),
        CostEntry {
            auto_renew: true,
            ..by_hand(date(2027, 6, 30), domain("example.com", Some(known(Some(date(2027, 8, 13)), Phase::Active))))
        },
    ];
    let saved = env.save(entries).await;
    let morning = second(TODAY, 9, 12);
    let good = Looked {
        at: morning,
        good: Some(morning),
        ..Looked::default()
    };
    for cost in &saved {
        env.set_looked(cost.id, good);
    }
    let week_ago = Some(second(date(2026, 12, 17), 10, 0));
    env.set_looked(
        saved[0].id,
        Looked {
            good: week_ago,
            fault: Some(FaultKind::Offline),
            failing_since: Some(morning),
            ..good
        },
    );
    env.set_looked(
        saved[2].id,
        Looked {
            good: None,
            fault: Some(FaultKind::NotFound),
            ..good
        },
    );

    use CostAction::{LookUp, Renew};
    let shown = |name: &str| {
        let detail = env.detail(name);
        let mut lines = vec![format!("{:?}", detail.actions)];
        lines.extend(detail.banner.map(|banner| {
            let note = banner.text.map_or_else(String::new, |text| format!(" / {text}"));
            format!("{:?} {}{note}", banner.tone, banner.title)
        }));
        lines.extend(facts(&detail.renewal));
        lines.push("注册局".into());
        lines.extend(facts(&detail.registry));
        lines
    };
    let registered = |expires: &str, status: &str, looked: &str| {
        vec![
            format!("到期日 {expires}"),
            format!("注册商 {REGISTRAR}"),
            format!("状态 {status}"),
            format!("上次查询 {looked}"),
        ]
    };
    let missing = |text: &str, status: &str| {
        vec![
            format!("到期日 {text}"),
            format!("注册商 {text}"),
            format!("状态 {status}"),
            "上次查询 今天 09:12".into(),
        ]
    };
    for (name, actions, top, registry) in [
        (
            "example.org",
            vec![LookUp],
            vec![
                "Muted 无法连接注册局。 / 上次成功查询 12 月 17 日",
                "到期 2027-08-30 · 249 天 Plain",
                "续费方式 手动续费",
            ],
            registered("2027-08-30", "正常", "12 月 17 日"),
        ),
        (
            "example.de",
            vec![Renew],
            vec![
                "Muted 注册局不公布到期日，请手动填写并在续费后更新。",
                "到期 2027-05-04 · 131 天 Plain",
                "续费方式 手动续费",
            ],
            missing("不公布", "正常"),
        ),
        (
            "exmaple.org",
            vec![LookUp],
            vec![
                "Warning 注册局没有此域名，请检查拼写。 / 填写注册的域名，不含子域名",
                "到期 未填",
                "续费方式 手动续费",
            ],
            missing("—", "未注册"),
        ),
        (
            "old-project.net",
            vec![Renew, LookUp],
            vec![
                "Warning 尚未确认是否已续费。 / 注册局已自动延期至 2027-12-22，未付款时仍会被收回",
                "到期 2026-12-22 · 已过期 2 天 Alert",
                "续费方式 手动续费",
            ],
            registered("2027-12-22", "自动续期宽限期", "今天 09:12"),
        ),
        (
            "old-shop.net",
            vec![LookUp],
            vec![
                "Alert 域名处于赎回期，即将被删除。 / 是否可以赎回及费用，请咨询注册商",
                "到期 2026-11-18 · 已过期 36 天 Alert",
                "续费方式 手动续费",
            ],
            registered("2026-11-18", "赎回期", "今天 09:12"),
        ),
        (
            "example.com",
            vec![LookUp],
            vec![
                "Muted 到期日为手动填写，注册局为 2027-08-13。",
                "到期 2027-06-30 · 188 天 Plain",
                "续费方式 自动续费",
            ],
            registered("2027-08-13", "正常", "今天 09:12"),
        ),
    ] {
        let mut expected = vec![format!("{actions:?}")];
        expected.extend(top.into_iter().map(str::to_owned));
        expected.push("注册局".into());
        expected.extend(registry);
        assert_eq!(shown(name), expected, "{name}");
    }

    let known = saved[0].id;
    for (fault, not_before, expected) in [
        (FaultKind::NotFound, None, "注册局没有此域名，请检查拼写。"),
        (FaultKind::Refused, None, "注册局拒绝查询，请手动填写并在续费后更新。"),
        (FaultKind::Unsupported, None, "没有这个后缀的查询服务，请手动填写并在续费后更新。"),
        (FaultKind::Unreadable, None, "无法识别注册局的回复，请手动填写。"),
        (FaultKind::Limited, None, "查询过于频繁，请稍后再试。"),
        (FaultKind::Offline, None, "无法连接注册局。"),
    ] {
        env.set_looked(
            known,
            Looked {
                fault: Some(fault),
                not_before,
                ..good
            },
        );
        let detail = env.detail("example.org");
        assert_eq!(detail.banner.unwrap().title, expected);
        assert_eq!(detail.registry[0].value, "2027-08-30");
        let status = if fault == FaultKind::NotFound { "未注册" } else { "正常" };
        assert_eq!(detail.registry[2].value, status);
    }
    env.lookups(true).await;
    for (fault, not_before, expected) in [
        (FaultKind::Offline, None, "无法连接注册局，稍后自动重试。"),
        (FaultKind::Limited, None, "查询过于频繁，将在 明天 09:12 后重试。"),
        (FaultKind::Limited, Some(second(TODAY, 15, 30)), "查询过于频繁，将在 今天 15:30 后重试。"),
    ] {
        env.set_looked(
            known,
            Looked {
                fault: Some(fault),
                not_before,
                ..good
            },
        );
        assert_eq!(env.detail("example.org").banner.unwrap().title, expected);
    }
}

#[tokio::test(start_paused = true)]
async fn domains_are_asked_on_schedule() {
    let (far, near) = (date(2027, 8, 30), date(2027, 1, 22));
    let hours = |hours| Some(Duration::from_secs(hours * HOUR));
    let week = 7 * 24;
    for (case, answer, pinned, expected) in [
        ("far away", Ok(found(far, Phase::Active)), false, week),
        ("within 30 days", Ok(found(near, Phase::Active)), false, 24),
        ("overdue", Ok(found(date(2026, 12, 1), Phase::Active)), false, 24),
        ("not confirmed", Ok(found(far, Phase::AutoRenewed)), false, 24),
        ("by hand", Ok(found(far, Phase::Active)), true, week),
        ("no such domain", Ok(Found::NotFound), false, 24),
        ("offline", Err(Fault::Offline), false, 24),
        ("refused", Err(Fault::Refused), false, 24),
        ("unreadable", Err(Fault::Unreadable), false, 24),
        ("no server", Err(Fault::Unsupported), false, 24),
        ("limited", Err(Fault::Limited { after: None }), false, 24),
        ("limited for no time", Err(Fault::Limited { after: hours(0) }), false, 1),
        ("limited for an hour", Err(Fault::Limited { after: hours(1) }), false, 1),
        ("limited for days", Err(Fault::Limited { after: hours(72) }), false, 72),
    ] {
        let env = env(EMPTY).await;
        env.mock.set_registry("example.net", answer);
        let entry = domain("example.net", None);
        let entry = if pinned { by_hand(date(2027, 6, 30), entry) } else { entry };
        env.save(vec![entry]).await;
        turn().await;
        assert_eq!(env.asked(), ["example.net"], "{case}: at once");
        for round in ["first", "second"] {
            let mut passed = 0;
            while env.asked().is_empty() {
                assert!(passed < 2 * week, "{case}: asked again");
                tokio::time::advance(Duration::from_secs(HOUR)).await;
                turn().await;
                passed += 1;
            }
            assert_eq!(passed, expected, "{case}: {round}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn without_lookups_domains_are_asked_only_by_hand() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    let expires = date(2027, 8, 30);
    for name in ["example.net", "例子.中国"] {
        env.save(vec![domain(name, None)]).await;
    }
    env.save(vec![monthly("host", &[])]).await;
    for _ in 0..9 {
        tokio::time::advance(Duration::from_secs(24 * HOUR)).await;
        turn().await;
    }
    assert!(env.asked().is_empty());

    env.mock.set_registry("example.net", Ok(found(expires, Phase::Active)));
    let id = env.named("example.net").id;
    env.costs().look_up(id);
    assert!(env.page().refreshing);
    turn().await;
    assert_eq!(env.asked(), ["example.net"]);
    assert!(!env.page().refreshing);
    assert_eq!(env.named("example.net").due.text, expires.to_string());

    env.costs().look_up(env.named("host").id);
    assert!(!env.page().refreshing);
    seconds(1).await;
    env.costs().look_up_all();
    seconds(2).await;
    assert_eq!(env.asked(), ["example.net", "xn--fsqu00a.xn--fiqs8s"]);
}

#[tokio::test(start_paused = true)]
async fn one_question_at_a_time() {
    let env = env(EMPTY).await;
    let gate = env.mock.gate(method::LOOK_UP_DOMAIN, 1);
    let names = ["a.example", "b.example", "c.example", "d.example"];
    let saved = env.save(names.map(|name| domain(name, None)).to_vec()).await;
    gate.entered().await;
    env.costs().look_up(saved[3].id.to_string());
    env.costs().look_up(saved[2].id.to_string());
    env.costs().look_up(saved[3].id.to_string());
    seconds(3).await;
    let first = env.mock.asked_domains();
    assert_eq!(first.len(), 1, "one at a time");
    gate.release();
    let mut asked = first;
    for _ in 0..50 {
        tokio::time::advance(Duration::from_millis(100)).await;
        turn().await;
        asked.append(&mut env.mock.asked_domains());
    }
    let order: Vec<_> = asked.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(order, ["a.example", "d.example", "c.example", "b.example"]);
    for pair in asked.windows(2) {
        assert!(pair[1].1 - pair[0].1 >= 1000, "{asked:?}");
    }
    assert!(asked[3].1 - asked[1].1 <= 2200, "{asked:?}");
}

#[tokio::test(start_paused = true)]
async fn late_answers_are_dropped() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    env.app.set_password(None, "a".into()).await.unwrap();
    env.mock.set_registry("example.net", Ok(found(date(2027, 8, 30), Phase::Active)));
    let id = env.save(vec![domain("example.net", None)]).await[0].id;
    let saves = env.mock.times(method::SAVE_COSTS);
    let hold = || {
        let gate = env.mock.gate(method::LOOK_UP_DOMAIN, env.mock.times(method::LOOK_UP_DOMAIN) + 1);
        env.costs().look_up(id.to_string());
        gate
    };
    let untouched = async || {
        turn().await;
        assert_eq!(env.mock.times(method::SAVE_COSTS), saves);
        assert_eq!(env.looked(id), None);
    };

    let gate = hold();
    gate.entered().await;
    env.app.lock().await;
    env.app.unlock("a".into()).await;
    assert_eq!(env.page().total, 1);
    gate.release();
    untouched().await;
    assert_eq!(env.stored(id).await.registry, None);
    seconds(1).await;

    let gate = hold();
    gate.entered().await;
    let renamed = domain("example.org", None);
    env.mock.save_costs(vec![(Some(id), renamed.clone())]).await.unwrap();
    env.costs().reload().await;
    let gate_next = env.mock.gate(method::LOOK_UP_DOMAIN, env.mock.times(method::LOOK_UP_DOMAIN) + 1);
    gate.release();
    turn().await;
    assert_eq!((env.looked(id), env.stored(id).await == renamed), (None, true));

    seconds(1).await;
    gate_next.entered().await;
    assert_eq!(env.asked().last().unwrap(), "example.org", "the new name is asked for");
    env.costs().delete(id.to_string()).await.unwrap();
    gate_next.release();
    turn().await;
    assert_eq!(env.mock.times(method::SAVE_COSTS), saves + 1);
    assert!(env.mock.costs().await.unwrap().is_empty());
    assert!(env.costs().inner.lock().local.looked.is_empty());
    assert!(!env.page().refreshing);
}

#[tokio::test(start_paused = true)]
async fn the_registrar_becomes_the_vendor() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    env.mock.set_registry("example.net", Ok(found(date(2027, 8, 30), Phase::Active)));
    env.mock.set_registry("example.org", Ok(found(date(2027, 8, 30), Phase::Active)));
    let own = CostEntry {
        vendor: "GoDaddy".into(),
        ..domain("example.org", None)
    };
    let saved = env.save(vec![domain("example.net", None), own]).await;
    env.look_up(saved[0].id).await;
    env.look_up(saved[1].id).await;
    assert_eq!(env.stored(saved[0].id).await.vendor, REGISTRAR);
    assert_eq!(env.stored(saved[1].id).await.vendor, "GoDaddy");
    assert_eq!(env.named("example.net").vendor, REGISTRAR);

    let cleared = CostEntry {
        vendor: String::new(),
        ..env.stored(saved[0].id).await
    };
    env.mock.save_costs(vec![(Some(saved[0].id), cleared)]).await.unwrap();
    env.costs().reload().await;
    env.mock.set_registry("example.net", Ok(found(date(2028, 8, 30), Phase::Active)));
    env.look_up(saved[0].id).await;
    assert_eq!(env.named("example.net").due.text, "2028-08-30");
    assert_eq!(env.stored(saved[0].id).await.vendor, "");
}

#[tokio::test(start_paused = true)]
async fn an_unchanged_answer_writes_nothing() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    env.mock.set_registry("example.net", Ok(found(date(2027, 8, 30), Phase::Active)));
    let id = env.save(vec![domain("example.net", None)]).await[0].id;
    let saves = env.mock.times(method::SAVE_COSTS);
    env.look_up(id).await;
    assert_eq!(env.mock.times(method::SAVE_COSTS), saves + 1);
    let before = env.looked(id).unwrap().good;
    env.look_up(id).await;
    assert_eq!(env.mock.times(method::SAVE_COSTS), saves + 1);
    assert!(env.looked(id).unwrap().good > before);

    env.mock.set_registry("example.net", Ok(found(date(2028, 8, 30), Phase::Active)));
    env.mock.fail_next(method::SAVE_COSTS, BackendError::Unavailable);
    env.lookups(true).await;
    env.look_up(id).await;
    assert_eq!(env.named("example.net").due.text, "2027-08-30", "the vault did not take it");
    assert_eq!(env.asked().len(), 3, "not asked again at once");
    tokio::time::advance(Duration::from_secs(8 * 24 * HOUR)).await;
    turn().await;
    assert_eq!(env.named("example.net").due.text, "2028-08-30");
}

#[tokio::test(start_paused = true)]
async fn not_found_keeps_the_date() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    env.mock.set_registry("example.net", Ok(Found::NotFound));
    let entry = domain("example.net", Some(known(Some(date(2027, 8, 30)), Phase::Active)));
    let id = env.save(vec![entry.clone()]).await[0].id;
    env.look_up(id).await;
    assert!(env.stored(id).await == entry);
    assert_eq!(env.looked(id).unwrap().fault, Some(FaultKind::NotFound));
    assert_eq!(env.named("example.net").due.text, "2027-08-30");
}

#[tokio::test(start_paused = true)]
async fn an_expired_domain_in_its_grace_period_stays_overdue_until_it_is_lost() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    let (expired, extended) = (date(2026, 12, 22), date(2027, 12, 22));
    let id = env.save(vec![domain("example.net", None)]).await[0].id;
    for (expires, phase) in [
        (expired, Phase::Active),
        (extended, Phase::AutoRenewed),
        (extended, Phase::Redemption),
        (extended, Phase::PendingDelete),
    ] {
        env.mock.set_registry("example.net", Ok(found(expires, phase)));
        env.look_up(id).await;
        let row = env.named("example.net");
        assert_eq!((row.due.text.as_str(), row.left.tone), ("2026-12-22", CostTone::Alert), "{phase:?}");
        assert_eq!(env.page().todo, 1, "{phase:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_domain_without_a_date_is_overdue() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    let lost = |phase| {
        Ok(Found::Registered {
            expires: None,
            registrar: None,
            phase,
        })
    };
    let dated = domain("example.net", Some(known(Some(date(2026, 12, 22)), Phase::Active)));
    let saved = env.save(vec![dated, domain("example.org", None)]).await;
    env.mock.set_registry("example.net", lost(Phase::Redemption));
    env.mock.set_registry("example.org", lost(Phase::PendingDelete));
    for cost in &saved {
        env.look_up(cost.id).await;
    }
    let page = env.costs().snapshot(ZH);
    assert_eq!((page.todo, page.sections.len(), page.sections[0].section), (2, 1, CostSection::Expired));
    for (name, due, left) in [("example.net", "2026-12-22", "已过期 2 天"), ("example.org", "未填", "已过期")] {
        let row = page.sections[0].rows.iter().find(|row| row.name == name).unwrap();
        assert_eq!((row.due.text.as_str(), &row.left), (due, &view::alert(left.into())), "{name}");
        assert_eq!(
            (row.action, row.actions.as_slice()),
            (Some(CostAction::LookUp), &[CostAction::LookUp][..]),
            "{name}"
        );
        assert_eq!(env.detail(name).banner.unwrap().title, "域名处于赎回期，即将被删除。");
    }
    assert_eq!(page.summary[2].note.as_deref(), Some("含已过期 2"));
    let undated = page.scopes.iter().find(|row| row.scope == CostScope::Undated);
    assert!(undated.is_none_or(|row| row.count == 0));
}

#[tokio::test(start_paused = true)]
async fn a_lost_domain_is_overdue_whatever_its_cycle() {
    for cycle in [Cycle::Once, Cycle::Usage] {
        let env = env(EMPTY).await;
        env.lookups(false).await;
        let lost = known(Some(date(2026, 12, 22)), Phase::Redemption);
        env.save(vec![CostEntry {
            cycle,
            ..domain("example.net", Some(lost))
        }])
        .await;
        let page = env.page();
        assert_eq!((page.todo, page.sections[0].section), (1, CostSection::Expired), "{cycle:?}");
        assert_eq!(page.sections[0].rows[0].due.text, "2026-12-22", "{cycle:?}");
        assert_eq!(env.detail("example.net").banner.unwrap().title, "域名处于赎回期，即将被删除。");
    }
}

#[tokio::test(start_paused = true)]
async fn a_lookup_ends_with_the_lock_or_the_setting() {
    let env = env(EMPTY).await;
    env.app.set_password(None, "a".into()).await.unwrap();
    env.lookups(false).await;
    env.save(vec![domain("a.example", None), domain("b.example", None)]).await;
    let hold = || env.mock.gate(method::LOOK_UP_DOMAIN, env.mock.times(method::LOOK_UP_DOMAIN) + 1);

    let gate = hold();
    env.lookups(true).await;
    gate.entered().await;
    assert_eq!(env.asked(), ["a.example"]);
    let next = hold();
    env.app.lock().await;
    env.app.unlock("a".into()).await;
    seconds(2).await;
    next.entered().await;
    assert_eq!(env.asked(), ["a.example"], "the next one does not wait for the one that was dropped");

    env.lookups(false).await;
    seconds(5).await;
    assert_eq!(env.asked(), Vec::<String>::new());
    let next = hold();
    env.lookups(true).await;
    seconds(2).await;
    next.entered().await;
    assert_eq!(env.asked(), ["a.example"]);
    env.lookups(false).await;

    let by_hand = hold();
    env.costs().look_up(env.named("b.example").id);
    seconds(2).await;
    by_hand.entered().await;
    env.lookups(true).await;
    env.lookups(false).await;
    by_hand.release();
    turn().await;
    assert_eq!(env.asked(), ["b.example"]);
    assert!(!env.page().refreshing, "what was asked by hand is answered");
}

#[tokio::test(start_paused = true)]
async fn a_limit_holds_for_every_domain_of_the_suffix() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    let names = ["a.example", "b.example", "c.example", "a.test"];
    let saved = env.save(names.map(|name| domain(name, None)).to_vec()).await;
    let wait = Duration::from_secs(5 * HOUR);
    env.mock.set_registry("a.example", Err(Fault::Limited { after: Some(wait) }));
    env.costs().look_up_all();
    seconds(6).await;
    assert_eq!(env.asked(), ["a.example", "a.test"]);
    assert!(!env.page().refreshing);
    let looked = env.looked(saved[2].id).unwrap();
    assert_eq!((looked.fault, looked.good), (Some(FaultKind::Limited), None));

    env.costs().open_form(CostFormStart::Domains);
    env.lookups(true).await;
    env.costs().edit_form(CostFormChange::Domains { text: "d.example".into() });
    env.costs().edit_form(CostFormChange::Left { field: CostField::Domains });
    seconds(4).await;
    assert_eq!(env.asked(), Vec::<String>::new());
    env.costs().close_form();
    env.lookups(false).await;

    tokio::time::advance(wait).await;
    env.mock.set_registry("a.example", Ok(Found::NotFound));
    env.costs().look_up_all();
    seconds(6).await;
    assert_eq!(env.asked(), names);

    env.mock.set_registry("b.example", Err(Fault::Limited { after: None }));
    env.look_up(saved[1].id).await;
    env.look_up(saved[2].id).await;
    assert_eq!(env.asked(), ["b.example"]);
    tokio::time::advance(Duration::from_secs(23 * HOUR)).await;
    env.look_up(saved[2].id).await;
    assert_eq!(env.asked(), Vec::<String>::new());
    tokio::time::advance(Duration::from_secs(HOUR)).await;
    env.look_up(saved[2].id).await;
    assert_eq!(env.asked(), ["c.example"], "a day without a time of the registry");
}

#[tokio::test(start_paused = true)]
async fn a_limit_is_stored_without_a_record() {
    for closed_first in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        set_clock(at(TODAY, 12));
        let mock = MockBackend::new(EMPTY);
        mock.set_data_dir(dir.path());
        mock.set_registry("d.example", Err(Fault::Limited { after: None }));
        let env = env_with(mock).await;
        let gate = env.mock.gate(method::LOOK_UP_DOMAIN, 1);
        env.costs().open_form(CostFormStart::Domains);
        env.costs().edit_form(CostFormChange::Domains { text: "d.example".into() });
        env.costs().edit_form(CostFormChange::Left { field: CostField::Domains });
        gate.entered().await;
        if closed_first {
            env.costs().close_form();
        }
        gate.release();
        let path = dir.path().join(FILE);
        let stored = || {
            let read = fs::read(&path).ok().and_then(|bytes| serde_json::from_slice::<Local>(&bytes).ok());
            read.is_some_and(|local| local.limited.contains_key("example"))
        };
        until("the limit is stored", stored).await;
        env.app.shutdown();
    }
}

#[test]
fn a_clock_that_was_ahead_blocks_nothing() {
    let now = second(TODAY, 12, 0);
    let ahead = now + 365 * local::DAY;
    let longest = Some(Duration::from_secs(7 * 24 * HOUR));
    let mut local = Local::default();
    local.limit("a.example", now, longest);
    assert_eq!(local.limited("b.example", now), longest);
    for wait in [None, longest] {
        local.limit("a.example", ahead, wait);
        assert!(local.limited("b.example", ahead).is_some());
        assert_eq!(local.limited("b.example", now), None, "{wait:?}");
        let answers = [
            Ok(found(date(2027, 8, 30), Phase::Active)),
            Err(Fault::Offline),
            Err(Fault::Limited { after: wait }),
        ];
        for (n, answer) in answers.iter().enumerate() {
            let looked = Looked::default().answered(ahead, answer);
            assert!(!looked.is_due(ahead, true) && looked.is_due(now, false), "{wait:?} {n}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn fourteen_days_of_failures_are_marked() {
    let env = env(EMPTY).await;
    env.mock.set_registry("example.net", Err(Fault::Offline));
    env.mock.set_registry("example.org", Ok(Found::NotFound));
    let far = Some(known(Some(date(2027, 8, 30)), Phase::Active));
    let by_hand = by_hand(date(2027, 8, 30), domain("example.ch", None));
    let undated = domain("example.li", None);
    for name in ["example.ch", "example.li"] {
        env.mock.set_registry(name, Err(Fault::Refused));
    }
    env.save(vec![domain("example.net", far.clone()), domain("example.org", far), by_hand, undated])
        .await;
    seconds(5).await;
    let days = async |days: u32| {
        for _ in 0..days {
            tokio::time::advance(Duration::from_secs(24 * HOUR)).await;
            seconds(5).await;
        }
    };
    let mark = |name: &str| env.named(name).mark;
    days(13).await;
    assert_eq!(mark("example.net"), None);
    days(1).await;
    let expected = "The registry cannot be reached. It will be tried again later.";
    assert_eq!((mark("example.net").as_deref(), mark("example.org")), (Some(expected), None));
    assert_eq!(
        (mark("example.ch"), mark("example.li").is_some()),
        (None, true),
        "only a date by hand needs no lookups"
    );
    env.mock.set_registry("example.net", Ok(found(date(2027, 8, 30), Phase::Active)));
    days(1).await;
    assert_eq!(mark("example.net"), None);
    env.mock.set_registry("example.net", Err(Fault::Refused));
    days(8).await;
    assert_eq!(mark("example.net"), None, "counted from the first failure");
}

fn rates(day: &str) -> Vec<u8> {
    include_str!("ecb.xml").replace("2026-12-23", day).into_bytes()
}

#[tokio::test(start_paused = true)]
async fn rates_are_fetched_once_a_day() {
    let env = env(MockScenario::Showcase).await;
    env.lookups(false).await;
    let fetched = || env.mock.times(method::EXCHANGE_RATES);
    let line = || env.costs().snapshot(ZH).note.rates;
    let wait = async |hours: u64| {
        for _ in 0..hours {
            tokio::time::advance(Duration::from_secs(HOUR)).await;
            turn().await;
        }
    };
    env.mock.set_exchange_rates(&rates("2026-12-24"));
    wait(11).await;
    assert_eq!(fetched(), 0, "the seeded rates are of today");
    wait(2).await;
    assert_eq!((fetched(), line().text.as_str()), (1, "汇率 2026-12-24 · 欧洲央行参考汇率，仅供估算"));
    wait(22).await;
    assert_eq!(fetched(), 1);

    env.mock.set_exchange_rates(b"<html>");
    wait(1).await;
    assert_eq!(fetched(), 2);
    let stale = CostText {
        text: "汇率 2026-12-24，暂时无法更新".into(),
        tone: CostTone::Warning,
    };
    assert_eq!(line(), stale);
    assert_eq!(env.costs().snapshot(ZH).summary[0].value, "¥7,573.79");
    env.mock.fail_next(method::EXCHANGE_RATES, BackendError::Unavailable);
    wait(1).await;
    assert_eq!((fetched(), line()), (3, stale), "an hour later");
    env.mock.set_exchange_rates(&rates("2026-12-25"));
    wait(1).await;
    assert_eq!((fetched(), line().text.as_str()), (4, "汇率 2026-12-25 · 欧洲央行参考汇率，仅供估算"));

    env.app.settings().set_cost_currency(CostCurrency::None).await.unwrap();
    wait(48).await;
    assert_eq!((fetched(), line().text.as_str()), (4, "按原币种显示"));
    env.app.settings().set_cost_currency(CostCurrency::Region).await.unwrap();
    turn().await;
    assert_eq!(fetched(), 5, "at once when they are wanted again");
}

#[tokio::test(start_paused = true)]
async fn without_rates_or_records_there_is_nothing_to_convert() {
    set_clock(at(TODAY, 12));
    let mock = MockBackend::new(EMPTY);
    mock.set_exchange_rates(b"");
    let (app, _rec) = crate::testing::start(mock.clone(), "en-US").await;
    seconds(120).await;
    assert_eq!(mock.times(method::EXCHANGE_RATES), 0, "no records");
    mock.save_costs(vec![(None, monthly("host", &[]))]).await.unwrap();
    app.costs().reload().await;
    turn().await;
    assert_eq!(mock.times(method::EXCHANGE_RATES), 1);
    let note = app.costs().snapshot(ZH).note;
    assert_eq!((note.rates.text.as_str(), note.rates.tone), ("按原币种显示", CostTone::Muted));
}

#[tokio::test]
async fn local_state_belongs_to_its_vault() {
    let dir = tempfile::tempdir().unwrap();
    let (path, id) = (dir.path().join(FILE), Uuid::from_u128(7));
    let start = async |lookups: bool| {
        set_clock(at(TODAY, 12));
        let mock = MockBackend::new(EMPTY);
        mock.set_data_dir(dir.path());
        mock.set_settings((!lookups).then(|| br#"{"format":1,"cost_lookup":false}"#.to_vec()));
        mock.set_registry("example.net", Ok(found(date(2027, 8, 30), Phase::Active)));
        mock.set_costs(vec![Cost {
            id,
            entry: domain("example.net", None),
        }]);
        env_with(mock).await
    };
    let read = || serde_json::from_slice::<serde_json::Value>(&fs::read(&path).unwrap()).unwrap();
    let wait = async |what: &str, done: &dyn Fn() -> bool| {
        let limit = std::time::Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(std::time::Instant::now() < limit, "{what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };

    let first = start(true).await;
    let known = || path.exists() && !read()["looked"][id.to_string()].is_null() && !read()["rates"].is_null();
    wait("the answers are stored", &known).await;
    assert_eq!(first.asked(), ["example.net"]);
    assert!(!fs::read_to_string(&path).unwrap().contains("example"));
    let written = fs::read(&path).unwrap();
    first.app.shutdown();

    let foreign = {
        let mut other = read();
        other["vault"] = Uuid::from_u128(1).to_string().into();
        other.to_string().into_bytes()
    };
    let restored = |seconds: i64| {
        let at = second(TODAY, 12, 0) + seconds;
        let record = serde_json::json!({"device": null, "created": 1, "at": at, "undo": null});
        fs::write(dir.path().join(rokan_core::vault::restore::RECORD), record.to_string()).unwrap();
    };
    for (case, content, record, asked, fetched) in [
        ("own", &written[..], None, false, false),
        ("another vault", &foreign, None, true, true),
        ("damaged", b"{", None, true, true),
        ("asked since the restore", &written, Some(-1), false, false),
        ("restored since", &written, Some(3600), true, false),
    ] {
        fs::write(&path, content).unwrap();
        if let Some(seconds) = record {
            restored(seconds)
        }
        let env = start(true).await;
        if asked {
            wait(case, &|| env.mock.times(method::LOOK_UP_DOMAIN) > 0 && env.looked(id).is_some()).await;
            wait(case, &known).await;
        }
        turn().await;
        assert_eq!(env.mock.times(method::LOOK_UP_DOMAIN), u32::from(asked), "{case}");
        assert_eq!(env.mock.times(method::EXCHANGE_RATES), u32::from(fetched), "{case}");
        env.app.shutdown();
    }

    fs::write(&path, &written).unwrap();
    let env = start(false).await;
    let gone = || read()["looked"][id.to_string()].is_null();
    wait("the file forgets what was asked before the restore", &gone).await;
    assert_eq!(env.asked(), Vec::<String>::new());
    env.app.shutdown();
}

#[test]
fn deleted_records_leave_no_marks() {
    let ids = [1, 2].map(Uuid::from_u128);
    let mark = local::Mark {
        due: Some(TODAY),
        stage: due::Stage::Ahead(7),
    };
    let mut local = Local {
        marks: ids.map(|id| (id, mark)).into(),
        looked: ids.map(|id| (id, Looked::default())).into(),
        ..Local::default()
    };
    let read: Local = serde_json::from_slice(&serde_json::to_vec(&local).unwrap()).unwrap();
    assert!(read == local);
    let cost = Cost {
        id: ids[1],
        entry: monthly("host", &[]),
    };
    local.retain(&[cost]);
    assert!(local.marks.keys().eq([&ids[1]]) && local.looked.keys().eq([&ids[1]]));
}
