//! `reach` lets the minute pass that ends at the given time.
use super::super::local::FILE;
use super::super::lookup::Found;
use super::super::tests::{EMPTY, Env, TODAY, ZH, at, domain, env, env_with, found, known, monthly};
use super::super::{Cost, CostFormStart, CostSection, CostTone};
use super::*;
use crate::app::{NoticeRoute, NoticeSource};
use crate::backend::mock::{MockBackend, method};
use crate::testing::{seconds, set_clock, turn};
use jiff::civil::date;
use rokan_core::costs::{CostEntry, Cycle, CycleUnit, Due, Phase};
use std::time::Duration;

impl Env {
    async fn reach(&self, day: Date, hour: i8, minute: u64) {
        set_clock(at(day, hour) + minute * 60_000 - 60_000);
        tokio::time::advance(Duration::from_secs(60)).await;
        turn().await;
        self.costs().inner.remind().await;
    }

    fn posted(&self) -> Option<String> {
        let posted = self.app.notice_diff(NoticeSource::Cost, false).post;
        let notice = self.costs().notice(ZH).filter(|_| !posted.is_empty())?;
        assert_eq!((posted.len(), posted[0].id.as_str(), posted[0].serial), (1, "cost-due", notice.serial));
        Some(format!("{}：{}", notice.title, notice.body))
    }

    async fn daily(&self, from: Date, to: Date) -> Vec<String> {
        let mut sent = Vec::new();
        let mut day = from;
        while day <= to {
            self.reach(day, 10, 0).await;
            sent.extend(self.posted().map(|text| format!("{day} {text}")));
            day = day.tomorrow().unwrap();
        }
        sent
    }
}

fn yearly(name: &str, due: Date) -> CostEntry {
    CostEntry {
        cycle: Cycle::Every {
            count: 1,
            unit: CycleUnit::Year,
        },
        price: Some(Price {
            minor: 9900,
            currency: "CNY".into(),
        }),
        due: Some(Due { start: due, renewed: 0 }),
        ..monthly(name, &[])
    }
}

fn automatic(entry: CostEntry) -> CostEntry {
    CostEntry { auto_renew: true, ..entry }
}

#[tokio::test(start_paused = true)]
async fn each_stage_is_sent_once() {
    let dir = tempfile::tempdir().unwrap();
    let cost = Cost {
        id: Uuid::from_u128(7),
        entry: yearly("vps-tokyo", date(2027, 3, 8)),
    };
    let start = async |day| {
        set_clock(at(day, 8));
        let mock = MockBackend::new(EMPTY);
        mock.set_data_dir(dir.path());
        mock.set_costs(vec![cost.clone()]);
        env_with(mock).await
    };
    let first = start(TODAY).await;
    assert_eq!(
        first.daily(date(2027, 2, 1), date(2027, 3, 2)).await,
        [
            "2027-02-06 vps-tokyo：将在 30 天后到期（2027-03-08），续费 ¥99.00",
            "2027-03-01 vps-tokyo：将在 7 天后到期（2027-03-08），续费 ¥99.00",
        ]
    );
    let stored = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
    assert!(stored.contains("2027-03-08") && !stored.contains("vps-tokyo"));
    first.app.shutdown();

    let second = start(date(2027, 3, 2)).await;
    assert_eq!(
        second.daily(date(2027, 3, 2), date(2027, 3, 20)).await,
        [
            "2027-03-07 vps-tokyo：明天到期（2027-03-08），续费 ¥99.00",
            "2027-03-08 vps-tokyo：今天到期，尚未续费",
        ]
    );
    second.app.shutdown();

    let other = {
        let mut stored: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.path().join(FILE)).unwrap()).unwrap();
        stored["vault"] = Uuid::from_u128(1).to_string().into();
        stored.to_string()
    };
    std::fs::write(dir.path().join(FILE), other).unwrap();
    let restored = start(date(2027, 3, 20)).await;
    let sent = restored.daily(date(2027, 3, 21), date(2027, 3, 23)).await;
    assert_eq!(
        sent,
        ["2027-03-21 vps-tokyo：已过期 13 天，尚未续费"],
        "the marks of another vault do not count"
    );
    restored.app.shutdown();
}

#[tokio::test(start_paused = true)]
async fn missed_reminders_become_one() {
    let env = env(EMPTY).await;
    let opened = date(2027, 2, 2);
    set_clock(at(opened, 8));
    env.save(vec![yearly("hk-relay", date(2027, 1, 20))]).await;
    env.reach(opened, 8, 59).await;
    assert_eq!(env.posted(), None);
    env.reach(opened, 9, 0).await;
    assert_eq!(env.posted().as_deref(), Some("hk-relay：已过期 13 天，尚未续费"));
    assert_eq!(env.daily(opened, date(2027, 2, 20)).await, Vec::<String>::new());

    let unpriced = CostEntry {
        price: None,
        ..yearly("late", date(2027, 2, 25))
    };
    set_clock(at(date(2027, 2, 21), 8));
    env.save(vec![unpriced]).await;
    env.reach(date(2027, 2, 21), 9, 0).await;
    assert_eq!(env.posted().as_deref(), Some("late：将在 4 天后到期（2027-02-25）"));
}

#[tokio::test(start_paused = true)]
async fn several_become_one_notice() {
    let env = env(EMPTY).await;
    env.app.settings().set_cost_reminder(None).await.unwrap();
    let day = |n: i8| date(2027, 1, 1 + n);
    env.save(
        ["vps-tokyo", "hk-relay", "test-worker-01"]
            .into_iter()
            .zip([2, 1, 3])
            .map(|(name, n)| yearly(name, day(n)))
            .collect(),
    )
    .await;
    env.reach(TODAY, 12, 0).await;
    assert_eq!(env.posted(), None);
    assert_eq!(env.page().todo, 3, "counted without reminders");
    env.app.settings().set_cost_reminder(Some(30)).await.unwrap();
    env.reach(TODAY, 12, 1).await;
    assert_eq!(env.posted().as_deref(), Some("即将到期 3：hk-relay、vps-tokyo、test-worker-01"));

    env.save((4..10).map(|n| yearly(&format!("host-{n}"), day(n))).collect()).await;
    env.reach(TODAY, 12, 2).await;
    assert_eq!(env.posted().as_deref(), Some("即将到期 6：host-4、host-5、host-6 等 6"));
}

#[tokio::test(start_paused = true)]
async fn automatic_renewals_remind_once() {
    let env = env(EMPTY).await;
    let order = CostEntry {
        price: Some(Price {
            minor: 3870,
            currency: "EUR".into(),
        }),
        due: Some(Due {
            start: date(2027, 1, 1),
            renewed: 0,
        }),
        ..automatic(monthly("生产环境", &[]))
    };
    env.save(vec![order]).await;
    assert_eq!(
        env.daily(TODAY, date(2027, 1, 31)).await,
        [
            "2026-12-25 生产环境：将在 7 天后自动续费（2027-01-01），€38.70",
            "2027-01-25 生产环境：将在 7 天后自动续费（2027-02-01），€38.70",
        ]
    );
    assert_eq!(env.page().todo, 0);
    let today = automatic(CostEntry {
        price: None,
        ..yearly("today", date(2027, 1, 31))
    });
    env.save(vec![today]).await;
    env.reach(date(2027, 1, 31), 10, 1).await;
    assert_eq!(env.posted().as_deref(), Some("today：今天自动续费（2027-01-31）"));
}

#[tokio::test(start_paused = true)]
async fn a_new_date_starts_over() {
    let env = env(EMPTY).await;
    env.save(vec![yearly("hk-relay", date(2026, 12, 24)), yearly("vps", date(2026, 12, 25))]).await;
    env.reach(TODAY, 12, 0).await;
    assert_eq!(env.posted().as_deref(), Some("即将到期 2：hk-relay、vps"));
    let renew = async |name: &str| {
        env.costs().open_form(CostFormStart::Renew { id: env.named(name).id });
        env.costs().save_form();
        env.settle().await;
    };
    let withdrawn = || env.app.notice_diff(NoticeSource::Cost, false).withdraw;
    renew("hk-relay").await;
    assert_eq!(withdrawn(), Vec::<String>::new(), "one is still open");
    renew("vps").await;
    assert_eq!(withdrawn(), ["cost-due"]);
    let next = env.daily(date(2027, 11, 20), date(2027, 11, 25)).await;
    assert_eq!(
        next,
        [
            "2027-11-24 hk-relay：将在 30 天后到期（2027-12-24），续费 ¥99.00",
            "2027-11-25 vps：将在 30 天后到期（2027-12-25），续费 ¥99.00",
        ]
    );
    env.costs().delete(env.named("vps").id).await.unwrap();
    assert_eq!(withdrawn(), ["cost-due"]);
}

#[tokio::test(start_paused = true)]
async fn a_record_just_saved_does_not_remind() {
    use super::super::CostFormChange as Change;
    let env = env(EMPTY).await;
    env.costs().open_form(CostFormStart::Host { connection: None });
    env.costs().edit_form(Change::Name { text: "new".into() });
    env.costs().edit_form(Change::Due { text: "2026-12-30".into() });
    env.costs().save_form();
    env.settle().await;
    assert_eq!(env.named("new").left.tone, CostTone::Warning);
    assert_eq!(
        env.daily(TODAY, date(2027, 1, 2)).await,
        ["2026-12-29 new：明天到期（2026-12-30）", "2026-12-30 new：今天到期，尚未续费"]
    );
}

#[tokio::test(start_paused = true)]
async fn nothing_is_sent_while_locked() {
    let env = env(EMPTY).await;
    env.app.set_password(None, "a".into()).await.unwrap();
    env.reach(TODAY, 8, 0).await;
    env.save(vec![yearly("hk-relay", date(2026, 12, 30))]).await;
    env.app.lock().await;
    env.reach(TODAY, 10, 0).await;
    assert_eq!((env.posted(), env.costs().notice(ZH).is_none()), (None, true));
    assert_eq!(env.app.notice_route("cost-due".into()), NoticeRoute::Raise);
    env.app.unlock("a".into()).await;
    turn().await;
    let sent = "hk-relay：将在 6 天后到期（2026-12-30），续费 ¥99.00";
    assert_eq!(env.posted().as_deref(), Some(sent), "at once after unlocking");

    env.app.lock().await;
    assert_eq!(env.app.notice_diff(NoticeSource::Cost, false).withdraw, ["cost-due"]);
    env.app.unlock("a".into()).await;
    env.reach(TODAY, 11, 0).await;
    assert_eq!(env.posted(), None, "not again");
    env.reach(date(2026, 12, 29), 9, 0).await;
    assert!(env.posted().is_some(), "with a serial of its own");
}

#[tokio::test(start_paused = true)]
async fn a_domain_is_asked_for_before_its_reminder() {
    let env = env(EMPTY).await;
    let soon = date(2026, 12, 25);
    let mut saved = known(Some(soon), Phase::Active);
    saved.registrar = None;
    env.lookups(false).await;
    env.reach(TODAY, 8, 0).await;
    env.save(vec![domain("example.net", Some(saved.clone())), domain("example.org", Some(saved))])
        .await;
    env.mock.set_registry("example.net", Ok(found(date(2027, 12, 25), Phase::Active)));
    env.mock.set_registry("example.org", Ok(Found::NotFound));
    let gate = env.mock.gate(method::LOOK_UP_DOMAIN, 1);
    env.lookups(true).await;
    gate.entered().await;
    env.reach(TODAY, 9, 0).await;
    assert_eq!(env.posted(), None);
    gate.release();
    seconds(3).await;
    env.reach(TODAY, 9, 5).await;
    assert_eq!(env.posted().as_deref(), Some("example.org：明天到期（2026-12-25）"));
}

#[tokio::test(start_paused = true)]
async fn a_lost_domain_is_reported_once() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    let lost = |name, expires| automatic(domain(name, Some(known(expires, Phase::Redemption))));
    env.save(vec![lost("example.net", None)]).await;
    let sent = env.daily(TODAY, date(2026, 12, 27)).await;
    assert_eq!(sent, ["2026-12-24 example.net：域名处于赎回期，即将被删除。"]);
    env.mock.set_registry("example.net", Ok(found(date(2026, 11, 20), Phase::Redemption)));
    env.costs().look_up(env.named("example.net").id);
    seconds(2).await;
    assert_eq!(env.named("example.net").due.text, "2026-11-20");
    assert!(env.costs().notice(ZH).is_some(), "the date takes nothing back");
    assert_eq!(env.daily(date(2026, 12, 28), date(2026, 12, 28)).await, Vec::<String>::new());
    env.reach(date(2026, 12, 29), 8, 0).await;
    env.save(vec![CostEntry {
        cycle: Cycle::Once,
        ..lost("example.org", Some(date(2026, 12, 20)))
    }])
    .await;
    let sent = env.daily(date(2026, 12, 29), date(2026, 12, 31)).await;
    assert_eq!(sent, ["2026-12-29 example.org：已过期 9 天，尚未续费"]);
}

#[tokio::test(start_paused = true)]
async fn the_notice_opens_the_page() {
    let env = env(EMPTY).await;
    env.save(vec![
        yearly("hk-relay", date(2026, 12, 30)),
        CostEntry {
            vendor: "Vultr".into(),
            ..yearly("later", date(2027, 6, 1))
        },
    ])
    .await;
    env.reach(TODAY, 12, 0).await;
    let open = || {
        env.costs().show(CostScope::Vendor { name: "Vultr".into() });
        env.costs().set_filter("x".into());
        env.costs().inner.lock().collapsed.insert(CostSection::Soon);
        env.costs().select(None);
        assert_eq!(env.app.notice_route("cost-due".into()), NoticeRoute::Cost);
        let page = env.page();
        assert_eq!((page.scope, page.filter.as_str()), (CostScope::All, ""));
        (page.todo_only, page.detail.map(|detail| detail.name))
    };
    assert_eq!(open(), (true, Some("hk-relay".into())));
    env.save(vec![yearly("a", date(2026, 12, 31)), yearly("b", date(2026, 12, 31))]).await;
    env.reach(TODAY, 12, 1).await;
    assert_eq!(open(), (true, None));
    env.save(vec![automatic(yearly("auto", date(2026, 12, 31)))]).await;
    env.reach(TODAY, 12, 2).await;
    assert_eq!(open(), (false, Some("auto".into())), "it does not need action");
}

#[tokio::test(start_paused = true)]
async fn a_lock_while_the_marks_are_written_takes_them_back() {
    let dir = tempfile::tempdir().unwrap();
    set_clock(at(TODAY, 8));
    let mock = MockBackend::new(EMPTY);
    mock.set_data_dir(dir.path());
    let env = env_with(mock).await;
    env.app.set_password(None, "a".into()).await.unwrap();
    env.save(vec![yearly("hk-relay", date(2026, 12, 30))]).await;
    turn().await;
    set_clock(at(TODAY, 10));
    let costs = env.app.costs();
    let mut reminding = std::pin::pin!(costs.inner.remind());
    let begun = std::future::poll_fn(|cx| std::task::Poll::Ready(reminding.as_mut().poll(cx).is_pending())).await;
    assert!(begun);
    env.app.lock().await;
    reminding.await;
    assert!(costs.inner.lock().local.marks.is_empty());
    env.app.unlock("a".into()).await;
    costs.inner.remind().await;
    assert!(env.posted().is_some());
    env.app.shutdown();
}
