use super::super::CostTone;
use super::super::lookup::{Fault, Found};
use super::super::tests::{EMPTY, Env, REGISTRAR, TODAY, ZH, at, by_hand, domain, env, found, known, monthly};
use super::*;
use crate::backend::mock::{MockScenario, SHOWCASE_HOSTS, method};
use crate::backend::{Backend, BackendError};
use crate::testing::{seconds, set_clock, turn};
use CostFormChange as Change;
use jiff::civil::date;
use rokan_core::costs::{Expires, Phase};
use rokan_core::vault::open::VaultError;

impl Env {
    fn open(&self, start: CostFormStart) -> CostForm {
        self.costs().open_form(start);
        self.form()
    }

    fn edit(&self, name: &str) -> CostForm {
        self.open(CostFormStart::Edit { id: self.named(name).id })
    }

    fn renew(&self, name: &str) {
        self.costs().open_form(CostFormStart::Renew { id: self.named(name).id });
    }

    fn form(&self) -> CostForm {
        self.costs().form_in(ZH).unwrap()
    }

    fn change(&self, changes: impl IntoIterator<Item = Change>) -> CostForm {
        changes.into_iter().for_each(|change| self.costs().edit_form(change));
        self.form()
    }

    async fn submit(&self) {
        self.costs().save_form();
        self.settle().await;
    }

    async fn submitted(&self, name: &str) -> CostEntry {
        self.submit().await;
        assert_eq!(self.costs().form(), None);
        self.entry(name).await
    }

    async fn entry(&self, name: &str) -> CostEntry {
        self.mock.costs().await.unwrap().into_iter().find(|cost| cost.entry.name == name).unwrap().entry
    }

    fn mark(&self, name: &str) -> Option<Mark> {
        let id = Uuid::parse_str(&self.named(name).id).unwrap();
        self.costs().inner.lock().local.marks.get(&id).copied()
    }
}

fn ahead(due: Date, days: u16) -> Option<Mark> {
    Some(Mark {
        due: Some(due),
        stage: due::Stage::Ahead(days),
    })
}

fn problems(form: &CostForm) -> Vec<(CostField, &str)> {
    form.problems.iter().map(|problem| (problem.field, problem.text.as_str())).collect()
}

fn rows(form: &CostForm) -> Vec<String> {
    let row = |row: &CostResult| {
        let mut cells = vec![row.name.clone(), row.text.text.clone()];
        cells.extend(row.due.clone());
        cells.extend(row.date.as_ref().map(|date| format!("[{date}]")));
        cells.extend((row.text.tone == CostTone::Alert).then(|| "!".into()));
        cells.extend(row.busy.then(|| "…".into()));
        cells.extend(row.removable.then(|| "×".into()));
        cells.join(" ")
    };
    form.results.iter().map(row).collect()
}

fn every(count: u16, unit: CycleUnit) -> Cycle {
    Cycle::Every { count, unit }
}

fn starting(start: Date, entry: CostEntry) -> CostEntry {
    CostEntry {
        due: Some(Due { start, renewed: 0 }),
        ..entry
    }
}

#[tokio::test]
async fn host_form_follows_the_board() {
    let env = env(MockScenario::Showcase).await;
    let host = |n: usize, on| Change::Host {
        connection: SHOWCASE_HOSTS[n].to_string(),
        on,
    };
    let form = env.open(CostFormStart::Host { connection: None });
    assert_eq!(
        (form.kind, form.title.as_str(), form.save.as_str()),
        (CostFormKind::Host, "添加主机费用", "添加")
    );
    assert_eq!((form.can_save, form.currency.as_str(), form.auto_renew), (false, "USD", Some(false)));
    assert_eq!((form.due.as_deref(), form.vendor_hint, form.lookup_note), (Some(""), None, None));
    assert_eq!(form.vendors[..3], ["Namecheap", "Cloudflare", "阿里云"]);
    assert_eq!((form.hosts.len(), form.hosts.iter().any(|host| host.chosen)), (20, false));
    assert_eq!((form.currencies.len(), form.currencies[0].title.as_str()), (36, "人民币 CNY"));

    let called = |n: usize| env.app.hosts().row(SHOWCASE_HOSTS[n].to_string()).unwrap().name;
    let (version, told) = (env.costs().version(), env.rec.changed().len());
    env.change([Change::Notes { text: "typed".into() }, Change::Notes { text: String::new() }]);
    assert_eq!((env.costs().version(), env.told(told, ModelId::Costs)), (version, 2), "the page stays as it is");
    let unchanged = Change::Name { text: String::new() };
    assert_eq!(env.change([unchanged, host(8, true), host(0, true)]).name, called(8));
    assert_eq!(env.change([host(8, false)]).name, called(0));
    assert_eq!(env.change([host(0, false)]).name, "");
    let form = env.change([
        host(0, true),
        Change::Name { text: "生产\n环境".into() },
        host(8, true),
        host(1, true),
        host(0, false),
        host(0, true),
        Change::Vendor { text: "Hetzner".into() },
        Change::Amount { text: "38.70".into() },
        Change::Currency { code: "EUR".into() },
        Change::Cycle { cycle: CostCycle::Month },
        Change::Due { text: "2027-01-01".into() },
        Change::AutoRenew { on: true },
    ]);
    assert_eq!((form.name.as_str(), form.amount_label.as_str(), form.can_save), ("生产环境", "续费价格", true));
    let chosen: HashSet<_> = form.hosts.into_iter().filter(|host| host.chosen).map(|host| host.name).collect();
    assert_eq!(chosen, [0, 1, 8].map(called).into());
    assert_eq!((form.yearly, form.due_note, form.source), (None, None, None));
    env.submit().await;
    assert_eq!(env.costs().form(), None);
    let detail = env.costs().snapshot(ZH).detail.unwrap();
    assert_eq!((detail.name.as_str(), detail.hosts.len()), ("生产环境", 3));
    let saved = env.mock.costs().await.unwrap().pop().unwrap().entry;
    let expected = CostEntry {
        hosts: [8, 1, 0].map(|n| SHOWCASE_HOSTS[n]).to_vec(),
        vendor: "Hetzner".into(),
        price: Some(Price {
            minor: 3870,
            currency: "EUR".into(),
        }),
        auto_renew: true,
        ..starting(date(2027, 1, 1), monthly("生产环境", &[]))
    };
    assert!(saved == expected);

    env.open(CostFormStart::Host { connection: None });
    let form = env.change([
        Change::Name { text: "hk-backup".into() },
        Change::Vendor { text: "搬瓦工".into() },
        Change::Amount { text: "65.00".into() },
        Change::Cycle { cycle: CostCycle::Custom },
        Change::Every { text: "18".into() },
        Change::Due { text: "2028-02-10".into() },
    ]);
    assert_eq!(
        (form.unit, form.yearly.as_deref(), form.auto_renew),
        (CostUnit::Month, Some("折合 $43.33 / 年"), Some(false))
    );
    let saved = env.submitted("hk-backup").await;
    assert_eq!((saved.cycle, saved.due.unwrap().start), (every(18, CycleUnit::Month), date(2028, 2, 10)));

    env.edit("test-api-01");
    env.change([host(13, true)]);
    env.app.hosts().remove(vec![SHOWCASE_HOSTS[10].to_string()], vec![]).await.unwrap();
    assert_eq!(
        env.submitted("test-api-01").await.hosts,
        [SHOWCASE_HOSTS[13]],
        "a deleted host is not linked again"
    );

    let form = env.open(CostFormStart::Host {
        connection: Some(SHOWCASE_HOSTS[2].to_string()),
    });
    assert_eq!(form.name, called(2));
    let form = env.change([
        Change::Name { text: "gpu".into() },
        Change::Amount { text: "30.00".into() },
        Change::Due { text: "never".into() },
        Change::AutoRenew { on: true },
        Change::Cycle { cycle: CostCycle::Usage },
    ]);
    assert_eq!(
        (form.amount_label.as_str(), form.due, form.auto_renew, form.can_save),
        ("每月估算", None, None, true)
    );
    let saved = env.submitted("gpu").await;
    assert_eq!((saved.cycle, saved.due, saved.auto_renew), (Cycle::Usage, None, false));
}

#[tokio::test]
async fn problems_appear_when_a_field_is_left() {
    let env = env(MockScenario::Showcase).await;
    let custom = |text: &str, unit| {
        vec![
            Change::Cycle { cycle: CostCycle::Custom },
            Change::Unit { unit },
            Change::Every { text: text.into() },
        ]
    };
    let amount = |text: &str, code: &str| vec![Change::Amount { text: text.into() }, Change::Currency { code: code.into() }];
    use CostField::*;
    for (field, changes, expected) in [
        (Name, vec![Change::Name { text: "  ".into() }], "请输入名称"),
        (Name, vec![Change::Name { text: "名".repeat(129) }], "名称过长"),
        (Amount, amount("ten", "USD"), "请输入有效的金额"),
        (Amount, amount("1000000000", "USD"), "金额过大"),
        (Amount, amount("1.234", "USD"), "USD 最多 2 位小数"),
        (Amount, amount("1.5", "JPY"), "JPY 最多 0 位小数"),
        (Every, custom("0", CostUnit::Day), "须为 1–3650"),
        (Every, custom("121", CostUnit::Month), "须为 1–120"),
        (Every, custom("", CostUnit::Year), "须为 1–10"),
        (Due, vec![Change::Due { text: "2027-02-30".into() }], "请输入有效的日期，例如 2027-01-01"),
        (Notes, vec![Change::Notes { text: "备".repeat(2001) }], "备注过长"),
    ] {
        env.open(CostFormStart::Host { connection: None });
        let fine = env.change([Change::Name { text: "a".into() }]);
        assert!(fine.can_save);
        let form = env.change(changes);
        assert_eq!((problems(&form), form.can_save), (vec![], false), "{expected}");
        let form = env.change([Change::Left { field }]);
        assert_eq!(problems(&form), [(field, expected)]);
    }
    env.open(CostFormStart::Host { connection: None });
    env.change([
        Change::Name { text: "名".repeat(128) },
        Change::Notes { text: "备".repeat(2000) },
        Change::Due { text: "x".into() },
        Change::Amount { text: "x".into() },
    ]);
    let written = env.mock.times(method::SAVE_COSTS);
    env.submit().await;
    let form = env.form();
    assert_eq!(problems(&form).iter().map(|(field, _)| *field).collect::<Vec<_>>(), [Amount, Due]);
    assert_eq!((form.saving, env.mock.times(method::SAVE_COSTS)), (false, written));

    env.open(CostFormStart::Domains);
    assert_eq!(problems(&env.form()), []);
    assert_eq!(problems(&env.change([Change::Left { field: Domains }])), [(Domains, "请输入至少一个域名")]);
}

#[test]
fn cycles_round_trip() {
    use CycleUnit::{Day, Month, Year};
    for (cycle, shown) in [
        (every(1, Month), CostCycle::Month),
        (every(3, Month), CostCycle::Quarter),
        (every(6, Month), CostCycle::HalfYear),
        (every(1, Year), CostCycle::Year),
        (every(2, Year), CostCycle::TwoYears),
        (every(3, Year), CostCycle::ThreeYears),
        (Cycle::Once, CostCycle::Once),
        (Cycle::Usage, CostCycle::Usage),
        (every(1, Day), CostCycle::Custom),
        (every(45, Day), CostCycle::Custom),
        (every(18, Month), CostCycle::Custom),
        (every(12, Month), CostCycle::Custom),
        (every(10, Year), CostCycle::Custom),
    ] {
        let mut form = Form::new(1, CostFormKind::Host, "USD");
        let (preset, count, unit) = split(cycle);
        assert_eq!(preset, shown);
        (form.cycle, form.every, form.unit) = (preset, count.to_string(), unit);
        assert_eq!(form.period(), Ok(cycle));
        let mut form = Form::new(1, CostFormKind::Host, "USD");
        form.choose(shown);
        assert_eq!(form.period().is_ok_and(|chosen| chosen == cycle), shown != CostCycle::Custom);
    }
    let mut form = Form::new(1, CostFormKind::Host, "USD");
    form.choose(CostCycle::Quarter);
    form.choose(CostCycle::Custom);
    assert_eq!(form.period(), Ok(every(3, Month)), "a custom cycle starts from the one before");
}

#[tokio::test]
async fn dates_are_typed_freely() {
    for (text, expected) in [
        ("2027-01-01", Some("2027-01-01")),
        (" 2027/1/1 ", Some("2027-01-01")),
        ("2027.12.31", Some("2027-12-31")),
        ("2028-2-29", Some("2028-02-29")),
        ("2000-01-01", Some("2000-01-01")),
        ("2100-12-31", Some("2100-12-31")),
        ("2027-02-29", None),
        ("1999-12-31", None),
        ("2101-01-01", None),
        ("27-01-01", None),
        ("01/02/2027", None),
        ("2027-01", None),
        ("2027-01-01-01", None),
        ("20270101", None),
        ("-2027-01-01", None),
    ] {
        assert_eq!(parse_date(text).map(|date| date.to_string()).as_deref(), expected, "{text}");
    }
    let env = env(EMPTY).await;
    env.open(CostFormStart::Host { connection: None });
    let form = env.change([Change::Name { text: "a".into() }, Change::Due { text: "2027/1/1".into() }]);
    assert_eq!(form.due.as_deref(), Some("2027/1/1"));
    assert_eq!(env.change([Change::Left { field: CostField::Due }]).due.as_deref(), Some("2027-01-01"));
    env.change([Change::Due { text: String::new() }]);
    assert_eq!(env.submitted("a").await.due, None);
    env.costs().show(super::super::CostScope::Undated);
    assert_eq!(env.named("a").due.text, "Not set");
}

#[tokio::test]
async fn editing_keeps_what_was_not_touched() {
    let env = env(EMPTY).await;
    set_clock(at(TODAY, 8));
    let rolling = CostEntry {
        auto_renew: true,
        ..starting(date(2024, 1, 31), monthly("rolling", &[]))
    };
    let paid = CostEntry {
        due: Some(Due {
            start: date(2026, 1, 31),
            renewed: 13,
        }),
        ..monthly("paid", &[])
    };
    env.save(vec![rolling.clone(), paid.clone()]).await;
    let form = env.edit("rolling");
    assert_eq!(
        (form.title.as_str(), form.save.as_str(), form.due.as_deref()),
        ("编辑「rolling」", "保存", Some("2026-12-31"))
    );
    assert_eq!((form.amount.as_str(), form.cycle, form.auto_renew), ("5.00", CostCycle::Month, Some(true)));

    let writes = env.mock.times(method::SAVE_COSTS);
    env.change([Change::Notes { text: "note".into() }]);
    let notes = |entry: &CostEntry| CostEntry {
        notes: "note".into(),
        ..entry.clone()
    };
    assert!(env.submitted("rolling").await == notes(&rolling));
    assert_eq!((env.mock.times(method::SAVE_COSTS), env.mark("rolling")), (writes + 1, None));
    env.edit("paid");
    env.change([Change::Notes { text: "note".into() }]);
    assert!(env.submitted("paid").await == notes(&paid));

    env.edit("rolling");
    env.change([Change::AutoRenew { on: false }]);
    let kept = env.submitted("rolling").await;
    assert_eq!((kept.due.unwrap().start, kept.due.unwrap().renewed), (date(2024, 1, 31), 35));
    assert_eq!(env.named("rolling").due.text, "2026-12-31");
    assert_eq!(due::renewed(&kept, TODAY), date(2027, 1, 31));

    env.edit("paid");
    env.change([Change::Cycle { cycle: CostCycle::Quarter }]);
    let restarted = env.submitted("paid").await;
    assert_eq!((restarted.due.unwrap().start, restarted.due.unwrap().renewed), (date(2027, 2, 28), 0));

    env.edit("rolling");
    env.change([Change::Due { text: "2026-12-27".into() }]);
    assert_eq!(env.submitted("rolling").await.due.unwrap().start, date(2026, 12, 27));
    assert_eq!(env.mark("rolling"), ahead(date(2026, 12, 27), 7), "reminded of up to now");

    let unknown = CostEntry {
        price: Some(Price {
            minor: 5000,
            currency: "XTS".into(),
        }),
        ..starting(date(2027, 1, 31), monthly("newer", &[]))
    };
    env.save(vec![unknown.clone()]).await;
    env.edit("newer");
    env.change([Change::Amount { text: String::new() }, Change::Notes { text: "note".into() }]);
    assert!(env.submitted("newer").await == notes(&unknown), "its currency is not known here");
    env.renew("newer");
    assert_eq!(env.submitted("newer").await.price, unknown.price);
    env.edit("newer");
    env.change([Change::Amount { text: "7".into() }]);
    assert_eq!(env.submitted("newer").await.price.unwrap().minor, 700);

    env.edit("rolling");
    env.change([Change::Cycle { cycle: CostCycle::Once }]);
    let once = env.submitted("rolling").await;
    assert_eq!((once.due, once.auto_renew, env.mark("rolling")), (None, false, None));
}

#[tokio::test(start_paused = true)]
async fn a_domain_takes_its_date_from_the_registry_or_by_hand() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    let active = |expires| Some(known(expires, Phase::Active));
    let expires = date(2027, 8, 13);
    env.save(vec![domain("example.com", active(Some(expires))), domain("example.de", active(None))])
        .await;
    let form = env.edit("example.com");
    assert_eq!((form.kind, form.title.as_str()), (CostFormKind::Domain, "编辑「example.com」"));
    assert_eq!(
        (form.source, form.due.as_deref(), form.due_note),
        (Some(CostDueSource::Registry), Some("2027-08-13"), None)
    );
    let manual = Change::Source { source: CostDueSource::Manual };
    let form = env.change([manual.clone()]);
    assert_eq!(form.due.as_deref(), Some("2027-08-13"));
    assert_eq!(form.due_note.as_deref(), Some("注册局为 2027-08-13。手动填写后不再自动更新。"));
    assert!(!env.change([Change::Due { text: String::new() }]).can_save, "there is a date to fall back to");
    env.change([Change::Due { text: "2027/6/30".into() }]);
    let pinned = env.submitted("example.com").await;
    assert!(pinned == by_hand(date(2027, 6, 30), domain("example.com", active(Some(expires)))));

    let form = env.edit("example.com");
    assert_eq!((form.source, form.due.as_deref()), (Some(CostDueSource::Manual), Some("2027-06-30")));
    env.change([Change::Source {
        source: CostDueSource::Registry,
    }]);
    let back = env.submitted("example.com").await;
    assert_eq!((back.pinned, back.due.is_some()), (false, true));
    assert_eq!(env.named("example.com").due.text, "2027-08-13");

    let form = env.edit("example.de");
    assert_eq!((form.source, form.due.as_deref(), form.due_note.as_deref()), (None, Some(""), None));
    env.change([Change::Due { text: "2027-05-04".into() }]);
    let typed = env.submitted("example.de").await;
    assert_eq!((typed.pinned, typed.due.unwrap().start), (false, date(2027, 5, 4)));

    env.save(vec![domain("example.net", None)]).await;
    env.mock.set_registry("example.net", Ok(found(expires, Phase::Active)));
    env.edit("example.net");
    env.change([Change::Notes { text: "note".into() }]);
    env.costs().look_up(env.named("example.net").id);
    seconds(2).await;
    let saved = env.submitted("example.net").await;
    assert_eq!(
        (saved.vendor.as_str(), saved.registry),
        (REGISTRAR, active(Some(expires))),
        "answered while it was edited"
    );
}

#[tokio::test]
async fn renewing() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    let relay = CostEntry {
        price: Some(Price {
            minor: 4999,
            currency: "USD".into(),
        }),
        cycle: every(1, CycleUnit::Year),
        ..starting(date(2026, 12, 27), monthly("hk-relay", &[]))
    };
    let late = starting(date(2026, 8, 31), monthly("late", &[]));
    let grace = domain("grace.net", Some(known(Some(date(2027, 12, 22)), Phase::AutoRenewed)));
    let auto = CostEntry {
        auto_renew: true,
        ..monthly("auto", &[])
    };
    env.save(vec![relay, late, grace, auto]).await;

    env.renew("hk-relay");
    let form = env.form();
    assert_eq!(
        (form.kind, form.title.as_str(), form.save.as_str()),
        (CostFormKind::Renew, "标记「hk-relay」为已续费", "保存")
    );
    assert_eq!(
        (form.due.as_deref(), form.amount.as_str(), form.auto_renew, form.amount_label.as_str()),
        (Some("2027-12-27"), "49.99", None, "续费价格（USD）")
    );
    let note = "原到期日 2026-12-27，周期 1 年。价格有变化时在此修改，之后按新价格计算。";
    assert_eq!(form.due_note.as_deref(), Some(note));
    let renewed = env.submitted("hk-relay").await;
    assert_eq!((renewed.due.unwrap().start, renewed.due.unwrap().renewed), (date(2026, 12, 27), 1));

    env.renew("hk-relay");
    assert!(!env.change([Change::Due { text: String::new() }]).can_save);
    env.change([Change::Due { text: "2028-06-01".into() }, Change::Amount { text: "59".into() }]);
    let renewed = env.submitted("hk-relay").await;
    assert_eq!((renewed.due.unwrap().start, renewed.due.unwrap().renewed), (date(2028, 6, 1), 0));
    assert_eq!(renewed.price.unwrap().minor, 5900);

    for expected in ["2026-09-30", "2026-10-31"] {
        env.renew("late");
        assert_eq!(env.form().due.as_deref(), Some(expected), "one period at a time");
        env.submit().await;
        assert_eq!(env.named("late").due.text, expected);
    }
    env.renew("auto");
    assert_eq!(env.costs().form(), None, "it renews itself");

    env.mock.fail_next(method::SAVE_COSTS, BackendError::Vault(VaultError::RestoreStaged));
    env.renew("grace.net");
    assert_eq!(env.costs().form(), None, "there is nothing to enter");
    env.settle().await;
    let form = env.form();
    assert!(form.error.is_some() && form.can_save);
    assert_eq!((form.due, form.due_note), (None, None));
    let confirmed = env.submitted("grace.net").await;
    assert_eq!(confirmed.registry.unwrap().confirmed, Some(Expires::On(date(2027, 12, 22))));
    assert_eq!(env.named("grace.net").due.text, "2027-12-22");
    assert_eq!(env.detail("grace.net").actions, [CostAction::LookUp]);
}

fn registered(registrar: &str, expires: Option<Date>) -> Found {
    Found::Registered {
        expires: expires.map(Expires::On),
        registrar: Some(registrar.into()),
        phase: Phase::Active,
    }
}

const PASTED: &str = "example.net\nexample.app\n https://www.example.cn/path \n\nexample.de\nshop.example.net\nEXAMPLE.net";

#[tokio::test(start_paused = true)]
async fn pasted_domains_become_rows() {
    let env = env(MockScenario::Showcase).await;
    let cloudflare = "Cloudflare, Inc.";
    env.mock.set_registry("example.net", Ok(registered(cloudflare, Some(date(2027, 10, 5)))));
    env.mock.set_registry("example.app", Ok(registered(cloudflare, Some(date(2027, 3, 21)))));
    env.mock.set_registry("example.de", Ok(registered("DENIC", None)));
    env.mock.set_registry("example.io", Ok(registered("NIC.IO", Some(date(2027, 5, 1)))));
    let form = env.open(CostFormStart::Domains);
    assert_eq!((form.title.as_str(), form.save.as_str(), form.can_save), ("添加域名", "添加", false));
    assert_eq!((form.cycle, form.vendor_hint.as_deref()), (CostCycle::Year, Some("默认使用注册商")));
    let note = "查询时，域名会发送给对应的注册局，部分注册局的查询不加密。可在「设置 · 费用」中关闭自动查询。";
    assert_eq!(form.lookup_note.as_deref(), Some(note));

    env.change([Change::Domains { text: "example".into() }]);
    tokio::time::advance(Duration::from_millis(500)).await;
    turn().await;
    env.change([Change::Domains { text: PASTED.into() }]);
    tokio::time::advance(Duration::from_millis(500)).await;
    turn().await;
    assert_eq!(rows(&env.form()), Vec::<String>::new(), "not while typing");
    let gate = env.mock.gate(method::LOOK_UP_DOMAIN, 1);
    tokio::time::advance(Duration::from_millis(100)).await;
    turn().await;
    gate.entered().await;
    let recorded = "example.cn 已有费用记录，不重复添加 ×";
    let before = [
        "example.net 查询中 …",
        "example.app 等待查询",
        recorded,
        "example.de 等待查询",
        "shop.example.net 等待查询",
    ];
    assert_eq!(rows(&env.form()), before);
    gate.release();
    seconds(4).await;
    let last = env.mock.gate(method::LOOK_UP_DOMAIN, 5);
    env.change([
        Change::Domains {
            text: PASTED.replace("shop", "example.io\nshop"),
        },
        Change::Left { field: CostField::Domains },
    ]);
    last.entered().await;
    let board = [
        "example.net Cloudflare, Inc. 2027-10-05",
        "example.app Cloudflare, Inc. 2027-03-21",
        recorded,
        "example.de 注册局不公布到期日 []",
        "example.io 查询中 …",
        "shop.example.net 注册局没有此域名，请填写注册的域名 ! ×",
    ];
    assert_eq!(rows(&env.form()), board);
    let form = env.change([
        Change::Amount { text: "12.18".into() },
        Change::ResultDate {
            name: "example.de".into(),
            text: "2027-13-01".into(),
        },
    ]);
    assert_eq!((form.save.as_str(), form.can_save, problems(&form)), ("添加 4", false, vec![]));
    let form = env.change([Change::Left { field: CostField::Due }]);
    assert_eq!(rows(&form)[3], "example.de 请输入有效的日期，例如 2027-01-01 [2027-13-01] !");
    env.change([Change::ResultDate {
        name: "example.de".into(),
        text: "2027/5/4".into(),
    }]);

    let writes = env.mock.times(method::SAVE_COSTS);
    env.submit().await;
    assert_eq!((env.costs().form(), env.mock.times(method::SAVE_COSTS)), (None, writes + 1));
    let page = env.page();
    assert_eq!((page.total, page.detail.unwrap().name.as_str()), (16, "example.net"));
    let net = env.entry("example.net").await;
    assert_eq!(
        (net.kind, net.vendor.as_str(), net.cycle),
        (core::CostKind::Domain, cloudflare, every(1, CycleUnit::Year))
    );
    assert_eq!(
        (net.price.unwrap().minor, net.registry),
        (
            1218,
            Some(Registry {
                registrar: Some(cloudflare.into()),
                ..known(Some(date(2027, 10, 5)), Phase::Active)
            })
        )
    );
    assert_eq!(env.entry("example.de").await.due.unwrap().start, date(2027, 5, 4));
    assert_eq!(env.entry("example.io").await.registry, None);
    last.release();
    turn().await;
    assert_eq!(env.named("example.io").due.text, "2027-05-01", "the answer goes to the record");
    assert_eq!(env.entry("example.io").await.vendor, "NIC.IO");
    env.asked();
    seconds(5).await;
    assert_eq!(env.asked(), Vec::<String>::new(), "nothing is asked twice");
}

#[tokio::test(start_paused = true)]
async fn the_window_goes_before_what_is_due() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    env.save(vec![domain("a.example", None), domain("b.example", None)]).await;
    let gate = env.mock.gate(method::LOOK_UP_DOMAIN, 1);
    env.lookups(true).await;
    gate.entered().await;
    env.open(CostFormStart::Domains);
    env.change([
        Change::Domains {
            text: "例子.中国\nd.example\ne.example\nbad_name\nf.example".into(),
        },
        Change::Left { field: CostField::Domains },
    ]);
    gate.release();
    seconds(2).await;
    assert_eq!(env.asked(), ["a.example", "xn--fsqu00a.xn--fiqs8s", "d.example"]);
    assert_eq!(rows(&env.form())[3], "bad_name 不是有效的域名 ! ×");
    env.mock.set_registry("e.example", Err(Fault::Offline));
    env.mock.set_registry("f.example", Err(Fault::Refused));
    seconds(2).await;
    assert_eq!(
        rows(&env.form()),
        [
            "例子.中国 注册局没有此域名，请填写注册的域名 ! ×",
            "d.example 注册局没有此域名，请填写注册的域名 ! ×",
            "e.example 查询失败，稍后自动重试 []",
            "bad_name 不是有效的域名 ! ×",
            "f.example 注册局拒绝查询 []",
        ]
    );
    let form = env.change([Change::Remove { name: "例子.中国".into() }, Change::Remove { name: "bad_name".into() }]);
    assert_eq!((form.domains.as_str(), form.results.len()), ("d.example\ne.example\nf.example", 3));
    env.change([
        Change::Domains {
            text: "g.example\nh.example".into(),
        },
        Change::Left { field: CostField::Domains },
    ]);
    seconds(1).await;
    env.asked();
    env.change([Change::Domains { text: "i.example".into() }]);
    env.costs().inner.asking.notify_one();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(env.asked(), Vec::<String>::new(), "h.example is gone from the text");
    env.costs().close_form();
    seconds(5).await;
    assert_eq!(env.asked(), ["b.example"], "not asked after the window was closed");
    assert_eq!(env.page().total, 2);

    env.open(CostFormStart::Domains);
    let many: Vec<_> = (0..130).map(|n| format!("d{}.example", n % 120)).collect();
    let form = env.change([Change::Domains { text: many.join("\r\n") }, Change::Left { field: CostField::Domains }]);
    assert_eq!((form.results.len(), form.save.as_str(), form.can_save), (100, "添加 100", true));
    assert_eq!(problems(&form), [(CostField::Domains, "一次最多添加 100 个域名，其余未列出")]);
}

#[tokio::test(start_paused = true)]
async fn without_lookups_every_row_has_a_date() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    let form = env.open(CostFormStart::Domains);
    assert_eq!(form.lookup_note, None);
    let form = env.change([
        Change::Domains {
            text: "例子.中国\nexample.net".into(),
        },
        Change::Vendor { text: "GoDaddy".into() },
        Change::Left { field: CostField::Domains },
        Change::ResultDate {
            name: "例子.中国".into(),
            text: "2026.12.30".into(),
        },
    ]);
    assert_eq!(rows(&form), ["例子.中国 未查询 [2026.12.30]", "example.net 未查询 []"]);
    env.submit().await;
    seconds(5).await;
    assert_eq!(env.asked(), Vec::<String>::new());
    let [first, second] = ["例子.中国", "example.net"].map(|name| env.named(name));
    assert_eq!(
        (first.due.text.as_str(), first.vendor.as_str(), second.due.text.as_str()),
        ("2026-12-30", "GoDaddy", "Not set")
    );
    assert_eq!(env.mark("例子.中国"), ahead(date(2026, 12, 30), 7));

    env.open(CostFormStart::Domains);
    env.change([Change::Domains { text: "example.org".into() }]);
    env.submit().await;
    assert_eq!(env.page().total, 3, "saved before the text was read");
}

#[tokio::test(start_paused = true)]
async fn a_failed_save_keeps_the_form() {
    let env = env(EMPTY).await;
    env.lookups(false).await;
    env.open(CostFormStart::Domains);
    env.change([
        Change::Domains {
            text: "example.net\nexample.org".into(),
        },
        Change::Left { field: CostField::Domains },
    ]);
    env.mock.fail_next(method::SAVE_COSTS, BackendError::Vault(VaultError::RestoreStaged));
    let gate = env.mock.gate(method::SAVE_COSTS, 1);
    env.costs().save_form();
    gate.entered().await;
    let form = env.change([Change::Vendor { text: "late".into() }]);
    assert_eq!((form.saving, form.can_save, form.vendor.as_str()), (true, false, ""));
    env.costs().save_form();
    env.costs().close_form();
    env.costs().open_form(CostFormStart::Host { connection: None });
    assert_eq!(env.form().kind, CostFormKind::Domains);
    gate.release();
    env.settle().await;
    let form = env.form();
    assert_eq!((form.saving, form.can_save, form.results.len(), env.page().total), (false, true, 2, 0));
    assert_eq!(
        form.error,
        Some(crate::errors::error_text(&BackendError::Vault(VaultError::RestoreStaged)).render(ZH))
    );
    env.submit().await;
    assert_eq!((env.costs().form(), env.page().total), (None, 2));
    assert_eq!(env.mock.times(method::SAVE_COSTS), 2);
}

#[tokio::test(start_paused = true)]
async fn locking_closes_the_form() {
    let env = env(EMPTY).await;
    env.app.set_password(None, "a".into()).await.unwrap();
    env.save(vec![monthly("host", &[])]).await;
    let id = env.named("host").id;
    let saves = env.mock.times(method::SAVE_COSTS);
    env.edit("host");
    env.change([Change::Notes { text: "note".into() }]);
    let gate = env.mock.gate(method::SAVE_COSTS, saves + 1);
    env.costs().save_form();
    gate.entered().await;
    env.app.lock().await;
    assert_eq!(env.costs().form(), None);
    env.costs().open_form(CostFormStart::Host { connection: None });
    env.costs().open_form(CostFormStart::Edit { id });
    assert!(env.costs().inner.lock().form.is_none());
    gate.release();
    env.settle().await;
    assert_eq!((env.costs().form(), env.page().total), (None, 0));
    env.app.unlock("a".into()).await;
    assert_eq!((env.costs().form(), env.page().total), (None, 1));

    env.edit("host");
    env.costs().delete(env.named("host").id).await.unwrap();
    assert_eq!(env.costs().form(), None, "its record is gone");
}
