use super::lookup::Found;
use super::*;
use crate::backend::mock::costs::{seed, show};
use crate::backend::mock::{MockBackend, MockCostScene, MockScenario, SHOWCASE_HOSTS, method};
use crate::backend::{Backend, BackendError};
use crate::hosts::HostRow;
use crate::testing::{make, seconds, set_clock, start_prepared, system};
use jiff::civil::date;
use rokan_core::costs::{CostEntry, CostKind as Kind, Cycle, CycleUnit, Due, Expires, Phase, Price, Registry};
use rokan_core::vault::open::VaultError;
use std::time::Duration;

pub(super) type Env = crate::testing::Env<Arc<Costs>>;

pub(super) const TODAY: Date = date(2026, 12, 24);
pub(super) const ZH: &str = "zh-Hans";
pub(super) const EMPTY: MockScenario = MockScenario::Populated { connections: 0, groups: 0 };
pub(super) const REGISTRAR: &str = "Namecheap, Inc.";

pub(super) fn at(day: Date, hour: i8) -> u64 {
    let noon = day.at(hour, 0, 0, 0).to_zoned_datetime(zone::system()).unwrap();
    noon.timestamp().as_millisecond() as u64
}

pub(super) async fn env(scenario: MockScenario) -> Env {
    set_clock(at(TODAY, 12));
    env_with(MockBackend::new(scenario)).await
}

pub(super) async fn env_with(mock: Arc<MockBackend>) -> Env {
    let (app, rec) = start_prepared(mock.clone(), system("en-US"), seed).await;
    app.hosts().reload().await.unwrap();
    app.settings().set_cost_currency(CostCurrency::Code { code: "CNY".into() }).await.unwrap();
    let env = Env {
        fixture: app.costs(),
        app,
        mock,
        rec,
    };
    env.settle().await;
    env
}

pub(super) fn monthly(name: &str, hosts: &[Uuid]) -> CostEntry {
    CostEntry {
        kind: Kind::Host,
        name: name.into(),
        hosts: hosts.to_vec(),
        vendor: String::new(),
        price: Some(Price {
            minor: 500,
            currency: "USD".into(),
        }),
        cycle: Cycle::Every {
            count: 1,
            unit: CycleUnit::Month,
        },
        due: Some(Due { start: TODAY, renewed: 0 }),
        pinned: false,
        auto_renew: false,
        notes: String::new(),
        registry: None,
    }
}

pub(super) fn known(expires: Option<Date>, phase: Phase) -> Registry {
    Registry {
        expires: expires.map(Expires::On),
        registrar: expires.map(|_| REGISTRAR.into()),
        phase,
        held: None,
        confirmed: None,
    }
}

pub(super) fn found(expires: Date, phase: Phase) -> Found {
    Found::Registered {
        expires: Some(Expires::On(expires)),
        registrar: Some(REGISTRAR.into()),
        phase,
    }
}

pub(super) fn domain(name: &str, registry: Option<Registry>) -> CostEntry {
    CostEntry {
        kind: Kind::Domain,
        price: None,
        cycle: Cycle::Every {
            count: 1,
            unit: CycleUnit::Year,
        },
        due: None,
        registry,
        ..monthly(name, &[])
    }
}

pub(super) fn by_hand(due: Date, entry: CostEntry) -> CostEntry {
    CostEntry {
        due: Some(Due { start: due, renewed: 0 }),
        pinned: true,
        ..entry
    }
}

impl Env {
    pub(super) fn page(&self) -> CostsSnapshot {
        self.costs().state()
    }

    pub(super) fn costs(&self) -> &Costs {
        &self.fixture
    }

    pub(super) fn named(&self, name: &str) -> CostRow {
        rows(&self.page()).into_iter().find(|row| row.name == name).unwrap()
    }

    pub(super) fn detail(&self, name: &str) -> CostDetail {
        let id = self.named(name).id;
        self.costs().select(Some(id));
        self.costs().snapshot(ZH).detail.unwrap()
    }

    fn reads(&self) -> u32 {
        self.mock.calls().iter().filter(|call| *call == method::COSTS).count() as u32
    }

    pub(super) fn told(&self, before: usize, model: ModelId) -> usize {
        self.rec.changed()[before..].iter().filter(|changed| **changed == model).count()
    }

    pub(super) async fn lookups(&self, on: bool) {
        self.app.settings().set_cost_lookup(on).await.unwrap();
    }

    pub(super) fn asked(&self) -> Vec<String> {
        self.mock.asked_domains().into_iter().map(|(name, _)| name).collect()
    }

    pub(super) fn looked(&self, id: Uuid) -> Option<Looked> {
        self.costs().inner.lock().local.looked.get(&id).copied()
    }

    pub(super) async fn stored(&self, id: Uuid) -> CostEntry {
        self.mock.costs().await.unwrap().into_iter().find(|cost| cost.id == id).unwrap().entry
    }

    pub(super) async fn save(&self, costs: Vec<CostEntry>) -> Vec<Cost> {
        let saved = self.mock.save_costs(costs.into_iter().map(|entry| (None, entry)).collect()).await.unwrap();
        self.costs().reload().await;
        saved
    }
}

fn rows(page: &CostsSnapshot) -> Vec<CostRow> {
    page.sections.iter().flat_map(|group| group.rows.clone()).collect()
}

fn names(page: &CostsSnapshot) -> Vec<String> {
    rows(page).into_iter().map(|row| row.name).collect()
}

fn sums(page: &CostsSnapshot) -> Vec<String> {
    page.summary.iter().map(|sum| sum.value.clone()).collect()
}

pub(super) fn facts(facts: &[CostFact]) -> Vec<String> {
    let tail = |fact: &CostFact| fact.tail.as_ref().map_or_else(String::new, |tail| format!(" · {} {:?}", tail.text, tail.tone));
    facts.iter().map(|fact| format!("{} {}{}", fact.title, fact.value, tail(fact))).collect()
}

#[tokio::test]
async fn the_showcase_matches_the_board() {
    let env = env(MockScenario::Showcase).await;
    let page = env.costs().snapshot(ZH);
    let cell = |cell: &CostText| match cell.tone {
        CostTone::Plain => cell.text.clone(),
        tone => format!("{} {tone:?}", cell.text),
    };
    let mut shown = Vec::new();
    for group in &page.sections {
        shown.push(format!("{} {}", group.title, group.rows.len()));
        shown.extend(group.rows.iter().map(|row| {
            let action = row.action.map_or_else(String::new, |action| format!(" | {action:?}"));
            let name = row.hosts.as_ref().map_or_else(|| row.name.clone(), |hosts| format!("{} {hosts}", row.name));
            let [price, due, left] = [&row.price, &row.due, &row.left].map(cell);
            let cells = [&name, &row.vendor, &price, &row.monthly, &due, &left, &row.renewal].map(String::as_str);
            format!("{:?} {}{action}", row.kind, cells.join(" | "))
        }));
    }
    assert_eq!(
        shown,
        [
            "已过期 1",
            "Domain old-project.net | Namecheap | $14.98 / 年 | ¥8.37 | 2026-12-22 | 已过期 2 天 Alert | 手动 | LookUp",
            "30 天内 4",
            "Host hk-relay | 搬瓦工 | $49.99 / 年 | ¥27.92 | 2026-12-27 | 3 天 Warning | 手动 | Renew",
            "Host test-api-01 | Vultr | $12.00 / 月 | ¥80.44 | 2027-01-01 | 8 天 | 自动",
            "Host 生产环境 主机 3 | Hetzner | €38.70 / 月 | ¥277.00 | 2027-01-01 | 8 天 | 自动",
            "Domain example.dev | Cloudflare | $12.18 / 年 | ¥6.80 | 2027-01-19 | 26 天 | 自动",
            "之后 5",
            "Host vps-tokyo | 阿里云 | ¥99.00 / 年 | ¥8.25 | 2027-03-08 | 74 天 | 手动",
            "Host test-worker-01 | RackNerd | $21.99 / 年 | ¥12.28 | 2027-04-30 | 127 天 | 手动",
            "Domain example.com | Cloudflare | $10.44 / 年 | ¥5.83 | 2027-08-13 | 232 天 | 自动",
            "Domain example.org | Namecheap | 未填 Muted | — | 2027-08-30 | 249 天 | 手动",
            "Domain example.cn | 阿里云 | ¥38.00 / 年 | ¥3.17 | 2027-11-02 | 313 天 | 手动",
            "无到期日 2",
            "Host jp-lite | GreenCloud | $69.00 | — | 一次性 Muted | — Muted | —",
            "Host render-gpu | AWS | 约 $30.00 / 月 | ¥201.09 | 按量计费 Muted | — Muted | —",
        ]
    );

    let scopes: Vec<_> = page
        .scopes
        .iter()
        .map(|row| {
            format!(
                "{}{} {}",
                row.heading.as_ref().map_or_else(String::new, |heading| format!("{heading}: ")),
                row.title,
                row.count
            )
        })
        .collect();
    assert_eq!(
        scopes,
        [
            "全部 12",
            "主机 7",
            "域名 5",
            "商家: Namecheap 2",
            "Cloudflare 2",
            "阿里云 2",
            "搬瓦工 1",
            "Hetzner 1",
            "Vultr 1",
            "RackNerd 1",
            "AWS 1",
            "GreenCloud 1",
            "待补充: 未记录的主机 14",
        ]
    );
    assert_eq!(
        (page.title.as_str(), page.total, page.todo, page.loaded, page.error),
        ("全部费用", 12, 2, true, None)
    );

    let summary: Vec<_> = page
        .summary
        .iter()
        .map(|sum| (sum.title.as_str(), sum.value.as_str(), sum.note.as_deref(), sum.compact))
        .collect();
    assert_eq!(
        summary,
        [
            ("每年", "¥7,573.79", None, false),
            ("平均每月", "¥631.15", None, false),
            ("未来 30 天到期", "¥874.57", Some("含已过期 1"), false),
        ]
    );
    assert_eq!(page.note.rates.text, "汇率 2026-12-23 · 欧洲央行参考汇率，仅供估算");
    assert_eq!(page.note.skipped.as_deref(), Some("未计入：未填价格 1、一次性 1"));
    assert_eq!(page.note.currency, "折合为人民币");
    let choices: Vec<_> = page.note.choices.iter().map(|choice| (choice.title.as_str(), choice.chosen)).collect();
    assert_eq!(choices, [("人民币 CNY", true), ("美元 USD", false), ("欧元 EUR", false), ("不折合", false)]);
    let columns: Vec<_> = page.columns.iter().map(|column| column.title.as_str()).collect();
    assert_eq!(columns, ["名称", "商家", "续费价格", "折合每月", "到期", "剩余", "续费", ""]);

    let order = env.detail("生产环境");
    assert_eq!((order.actions, order.banner, order.registry), (vec![], None, vec![]));
    assert_eq!(order.notes, "同一个订单，价格为合计。扣款账户：公司信用卡。");
    assert_eq!(
        facts(&order.renewal),
        [
            "到期 2027-01-01 · 8 天 Plain",
            "续费方式 自动续费",
            "续费价格 €38.70 / 月",
            "折合 ¥277.00 / 月 · ¥3,323.94 / 年",
            "商家 Hetzner",
        ]
    );
    let hosts = env.mock.connections().await.unwrap();
    let linked = [0, 8, 1].map(|n: usize| hosts.iter().find(|host| host.id == SHOWCASE_HOSTS[n]).unwrap());
    assert_eq!(
        order.hosts.iter().map(|host| (&host.name, &host.address)).collect::<Vec<_>>(),
        linked.map(|host| (&host.name, &host.host))
    );
    let domain = env.detail("example.com");
    assert_eq!(domain.actions, [CostAction::LookUp]);
    assert_eq!(
        facts(&domain.registry),
        ["到期日 2027-08-13", "注册商 Cloudflare, Inc.", "状态 正常", "上次查询 今天 09:12"]
    );
    assert_eq!(env.detail("hk-relay").actions, [CostAction::Renew]);
    let offered = |name| env.named(name).actions;
    assert_eq!(
        (offered("hk-relay"), offered("example.com")),
        (vec![CostAction::Renew], vec![CostAction::LookUp])
    );
}

#[tokio::test]
async fn scopes_filters_and_sums_agree() {
    let env = env(MockScenario::Showcase).await;
    let costs = env.costs();
    costs.show(CostScope::Vendor { name: "Namecheap".into() });
    let page = env.page();
    assert_eq!(
        (page.title.as_str(), names(&page)),
        ("Namecheap", vec!["old-project.net".into(), "example.org".into()])
    );
    assert_eq!(sums(&page), ["CN¥100.41", "CN¥8.37", "CN¥100.41"]);
    assert_eq!(page.note.skipped.as_deref(), Some("Not included: no price 1"));
    assert_eq!((page.total, page.todo), (12, 2));

    costs.show(CostScope::All);
    costs.set_todo(true);
    assert_eq!(names(&env.page()), ["old-project.net", "hk-relay"]);
    assert_eq!(env.page().note.skipped, None);
    costs.set_todo(false);
    for (filter, expected) in [
        ("EXAMPLE.D", vec!["example.dev"]),
        ("cloudflare", vec!["example.dev", "example.com"]),
        ("  vultr ", vec!["test-api-01"]),
    ] {
        costs.set_filter(filter.into());
        let page = env.page();
        assert_eq!(
            (names(&page), page.empty),
            (expected.into_iter().map(str::to_owned).collect(), None),
            "{filter}"
        );
    }
    costs.set_filter("nothing".into());
    let page = env.page();
    assert_eq!(
        page.empty,
        Some(CostEmpty::NoMatch {
            title: "No matching costs".into()
        })
    );
    assert_eq!((sums(&page), page.sections), (vec!["CN¥0.00".to_owned(); 3], vec![]));

    costs.show(CostScope::Unrecorded);
    let page = env.page();
    assert_eq!(
        (page.unrecorded.len(), page.empty),
        (
            0,
            Some(CostEmpty::NoMatch {
                title: "No matching costs".into()
            })
        )
    );
    costs.clear_filter();
    let page = env.page();
    assert_eq!((page.scope, page.filter.as_str()), (CostScope::Unrecorded, ""));
    assert_eq!((page.unrecorded.len(), page.empty, page.summary, page.sections), (14, None, vec![], vec![]));
    assert!(!page.unrecorded.iter().any(|host| host.connection == SHOWCASE_HOSTS[0].to_string()));
    costs.set_filter(page.unrecorded[0].name.to_uppercase());
    assert_eq!(env.page().unrecorded, page.unrecorded[..1]);
    assert!(env.page().scopes.iter().any(|row| (&row.scope, row.count) == (&CostScope::Unrecorded, 14)));

    costs.show(CostScope::Undated);
    costs.clear_filter();
    assert_eq!(env.page().scope, CostScope::All, "nothing is without a date");
    costs.toggle(CostSection::Later);
    let collapsed = |page: CostsSnapshot| {
        page.sections
            .into_iter()
            .filter(|group| group.collapsed)
            .map(|group| group.section)
            .collect::<Vec<_>>()
    };
    assert_eq!(collapsed(env.page()), [CostSection::Later]);
    costs.toggle(CostSection::Later);
    assert_eq!(collapsed(env.page()), []);
}

#[tokio::test]
async fn the_order_is_kept_and_empty_cells_stay_last() {
    let env = env(MockScenario::Showcase).await;
    let costs = env.costs();
    let later = |env: &Env| {
        let group = env.page().sections.into_iter().find(|group| group.section == CostSection::Later).unwrap();
        group.rows.into_iter().map(|row| row.name).collect::<Vec<_>>()
    };
    for (column, ascending, expected) in [
        ("name", true, ["example.cn", "example.com", "example.org", "test-worker-01", "vps-tokyo"]),
        ("left", false, ["example.cn", "example.org", "example.com", "test-worker-01", "vps-tokyo"]),
        ("price", true, ["example.cn", "example.com", "vps-tokyo", "test-worker-01", "example.org"]),
        ("monthly", false, ["test-worker-01", "vps-tokyo", "example.com", "example.cn", "example.org"]),
        ("actions", true, ["test-worker-01", "vps-tokyo", "example.com", "example.cn", "example.org"]),
    ] {
        costs.set_sort(column.into(), ascending);
        assert_eq!(later(&env), expected, "{column}");
    }
    let sort = SortState {
        column: "monthly".into(),
        ascending: false,
    };
    assert_eq!(env.page().sort.as_ref(), Some(&sort));
    assert_eq!(env.app.settings().table(TABLE.into()).unwrap().sort, Some(sort));
}

#[tokio::test]
async fn amounts_without_a_rate_are_ordered_by_currency() {
    let env = env(EMPTY).await;
    let priced = |name, minor, currency: &str| CostEntry {
        price: Some(Price {
            minor,
            currency: currency.into(),
        }),
        ..monthly(name, &[])
    };
    env.save(vec![
        priced("10 dollars", 1000, "USD"),
        priced("2 dollars", 200, "USD"),
        priced("1500 yen", 1500, "JPY"),
        priced("9000 yen", 9000, "JPY"),
        priced("400 rubles", 40_000, "RUB"),
        priced("5 rubles", 500, "RUB"),
        CostEntry {
            price: None,
            ..monthly("free", &[])
        },
    ])
    .await;
    let code = |code: &str| CostCurrency::Code { code: code.into() };
    let (dollars, yen, rubles) = (["2 dollars", "10 dollars"], ["1500 yen", "9000 yen"], ["5 rubles", "400 rubles"]);
    let down = |pair: [&'static str; 2]| [pair[1], pair[0]];
    for (currency, ascending, expected) in [
        (code("CNY"), true, [["2 dollars", "1500 yen"], ["10 dollars", "9000 yen"], rubles]),
        (code("CNY"), false, [["9000 yen", "10 dollars"], ["1500 yen", "2 dollars"], down(rubles)]),
        (CostCurrency::None, true, [dollars, yen, rubles]),
        (CostCurrency::None, false, [down(dollars), down(yen), down(rubles)]),
    ] {
        env.app.settings().set_cost_currency(currency.clone()).await.unwrap();
        for column in ["price", "monthly"] {
            env.costs().set_sort(column.into(), ascending);
            let expected = [expected.concat(), vec!["free"]].concat();
            assert_eq!(names(&env.page()), expected, "{currency:?} {column} {ascending}");
        }
    }
}

#[tokio::test]
async fn amounts_stay_in_their_own_currency_without_rates_or_a_target() {
    let env = env(MockScenario::Showcase).await;
    let own = |page: CostsSnapshot| {
        assert_eq!(page.note.rates.text, "按原币种显示");
        assert_eq!(page.note.currency, "不折合");
        assert!(page.summary.iter().all(|sum| sum.compact));
        assert_eq!(sums(&page), ["¥137.00 + $613.58 + €464.40", "¥11.42 + $51.13 + €38.70", "$89.15 + €38.70"]);
        assert_eq!(rows(&page)[0].monthly, "$1.25");
    };
    env.app.settings().set_cost_currency(CostCurrency::None).await.unwrap();
    own(env.costs().snapshot(ZH));
    assert!(!facts(&env.detail("生产环境").renewal).iter().any(|fact| fact.starts_with("折合")));
    env.app.settings().set_cost_currency(CostCurrency::Region).await.unwrap();
    env.costs().inner.edit(|state| state.local.rates.take().is_some());
    own(env.costs().snapshot(ZH));

    seed(&env.app);
    let ruble = CostEntry {
        price: Some(Price {
            minor: 50_000,
            currency: "RUB".into(),
        }),
        ..monthly("vds", &[])
    };
    env.save(vec![ruble]).await;
    let skipped = env.costs().snapshot(ZH).note.skipped.unwrap();
    assert_eq!(skipped, "未计入：₽6,000.00 / 年（无汇率）、未填价格 1、一次性 1");
}

#[tokio::test]
async fn prices_name_their_cycle() {
    let every = |count, unit| Cycle::Every { count, unit };
    for (cycle, expected) in [
        (every(1, CycleUnit::Month), "$1.00 / 月"),
        (every(3, CycleUnit::Month), "$1.00 / 季"),
        (every(6, CycleUnit::Month), "$1.00 / 半年"),
        (every(18, CycleUnit::Month), "$1.00 / 18 个月"),
        (every(1, CycleUnit::Year), "$1.00 / 年"),
        (every(2, CycleUnit::Year), "$1.00 / 2 年"),
        (every(45, CycleUnit::Day), "$1.00 / 45 天"),
        (Cycle::Usage, "约 $1.00 / 月"),
        (Cycle::Once, "$1.00"),
    ] {
        assert_eq!(view::per_cycle(&cycle, "$1.00".into(), ZH), expected);
    }
}

#[tokio::test]
async fn a_domain_says_what_its_registry_does() {
    let env = env(MockScenario::Showcase).await;
    let domain = |name: &str, expires: Option<Date>, phase| CostEntry {
        kind: Kind::Domain,
        cycle: Cycle::Every {
            count: 1,
            unit: CycleUnit::Year,
        },
        due: None,
        registry: Some(Registry {
            expires: expires.map(Expires::On),
            registrar: None,
            phase,
            held: None,
            confirmed: None,
        }),
        ..monthly(name, &[])
    };
    let manual = |entry: CostEntry| CostEntry {
        due: Some(Due {
            start: date(2027, 6, 30),
            renewed: 0,
        }),
        pinned: true,
        ..entry
    };
    env.save(vec![
        domain("grace.net", Some(date(2027, 12, 22)), Phase::AutoRenewed),
        domain("gone.net", Some(date(2026, 11, 18)), Phase::PendingDelete),
        domain("blank.de", None, Phase::Active),
        manual(domain("same.com", Some(date(2027, 6, 30)), Phase::Active)),
    ])
    .await;
    use CostAction::{LookUp, Renew};
    use CostTone::{Alert, Muted, Warning};
    let lost = ("域名处于赎回期，即将被删除。", Some("是否可以赎回及费用，请咨询注册商"), Alert);
    let hidden = ("注册局不公布到期日，请手动填写并在续费后更新。", None, Muted);
    for (name, banner, actions, status) in [
        (
            "grace.net",
            Some(("尚未确认是否已续费。", Some("注册局已自动延期至 2027-12-22，未付款时仍会被收回"), Warning)),
            vec![Renew, LookUp],
            "自动续期宽限期",
        ),
        ("gone.net", Some(lost), vec![LookUp], "等待删除"),
        ("blank.de", Some(hidden), vec![], "正常"),
        ("same.com", None, vec![Renew, LookUp], "正常"),
    ] {
        let detail = env.detail(name);
        let shown = detail
            .banner
            .as_ref()
            .map(|banner| (banner.title.as_str(), banner.text.as_deref(), banner.tone));
        assert_eq!((shown, detail.actions), (banner, actions), "{name}");
        assert_eq!(detail.registry[2].value, status, "{name}");
        let tone = if name == "gone.net" { Alert } else { CostTone::Plain };
        assert_eq!(detail.registry[2].tone, tone, "{name}");
    }
    assert_eq!(
        (env.named("grace.net").due.text.as_str(), env.named("grace.net").action),
        ("2026-12-22", Some(LookUp))
    );

    env.costs().show(CostScope::Undated);
    let page = env.page();
    assert_eq!(names(&page), ["blank.de"]);
    assert_eq!(rows(&page)[0].due.text, "Not set");
    assert_eq!(page.scopes.last().unwrap().count, 1);
}

#[tokio::test]
async fn the_badge_is_known_without_opening_the_page() {
    let (app, mock, _rec) = make(MockScenario::Showcase).await;
    assert_eq!((app.costs().state().todo, app.costs().state().loaded), (2, true));

    app.set_password(None, "a".into()).await.unwrap();
    app.lock().await;
    let locked = app.costs().state();
    assert_eq!((locked.todo, locked.loaded), (0, false));
    app.unlock("a".into()).await;
    assert_eq!(app.costs().state().todo, 2);
    assert_eq!(mock.calls().iter().filter(|call| *call == method::COSTS).count(), 2);
}

#[tokio::test]
async fn a_new_day_updates_the_page() {
    let env = env(MockScenario::Showcase).await;
    let midnight = || env.app.core.notify_many(&env.costs().refresh());
    set_clock(at(date(2027, 2, 5), 23));
    midnight();
    let (page, before) = (env.page(), env.rec.changed().len());
    assert_eq!((env.named("vps-tokyo").left.text.as_str(), page.todo), ("31 days", 3));
    midnight();
    assert_eq!(env.rec.changed().len(), before);

    set_clock(at(date(2027, 2, 6), 0));
    midnight();
    assert_eq!((env.named("vps-tokyo").left.text.as_str(), env.page().todo), ("30 days", 4));
    assert_ne!(env.page().version, page.version);
    assert_eq!((env.told(before, ModelId::Costs), env.told(before, ModelId::Hosts)), (1, 1));
    midnight();
    assert_eq!(env.told(before, ModelId::Costs), 1);
}

#[tokio::test]
async fn an_automatic_payment_moves_on_without_being_written() {
    let env = env(MockScenario::Showcase).await;
    let entry = CostEntry {
        due: Some(Due {
            start: date(2024, 1, 31),
            renewed: 0,
        }),
        auto_renew: true,
        ..monthly("rolling", &[])
    };
    env.save(vec![entry]).await;
    let row = env.named("rolling");
    assert_eq!((row.due.text.as_str(), row.left.tone, row.action), ("2026-12-31", CostTone::Plain, None));
    set_clock(at(date(2027, 2, 1), 9));
    env.costs().refresh();
    assert_eq!(env.named("rolling").due.text, "2027-02-28");
    assert_eq!(env.mock.calls().iter().filter(|call| *call == method::SAVE_COSTS).count(), 1);
}

#[tokio::test]
async fn locking_forgets_costs() {
    let env = env(MockScenario::Showcase).await;
    env.app.set_password(None, "a".into()).await.unwrap();
    let id = env.named("hk-relay").id;
    env.costs().select(Some(id.clone()));
    env.costs().set_filter("hk".into());
    let gate = env.mock.gate_after(method::COSTS, env.reads() + 1);
    let reading = tokio::spawn({
        let costs = env.app.costs();
        async move { costs.reload().await }
    });
    gate.entered().await;
    env.app.lock().await;
    let empty = |env: &Env| {
        let page = env.page();
        assert_eq!((page.loaded, page.total, page.todo, page.error.as_deref()), (false, 0, 0, None));
        assert_eq!((page.sections, page.detail, page.filter.as_str(), page.empty), (vec![], None, "", None));
        assert!(page.scopes.iter().all(|row| row.count == 0));
        assert_eq!(env.costs().for_host(SHOWCASE_HOSTS[0].to_string()), None);
        assert_eq!(env.costs().deletion(id.clone()), None);
        assert!(env.costs().inner.lock().costs.is_empty());
    };
    empty(&env);
    gate.release();
    reading.await.unwrap();
    empty(&env);
    env.costs().reload().await;
    empty(&env);
    env.costs().refresh();
    assert_eq!(env.costs().refresh(), [], "nothing changes while it is locked");
    env.app.unlock("a".into()).await;
    assert_eq!((env.page().total, env.page().detail), (12, None));

    let gate = env.mock.gate_after(method::COSTS, env.reads() + 1);
    let reading = tokio::spawn({
        let costs = env.app.costs();
        async move { costs.reload().await }
    });
    gate.entered().await;
    env.app.lock().await;
    let unlocking = tokio::spawn({
        let app = env.app.clone();
        async move { app.unlock("a".into()).await }
    });
    gate.release();
    reading.await.unwrap();
    unlocking.await.unwrap();
    assert_eq!(env.page().total, 12);

    let (read, started) = tokio::sync::oneshot::channel();
    let (release, resume) = std::sync::mpsc::channel();
    let costs = env.app.costs();
    let reading = tokio::task::spawn_blocking(move || {
        crate::testing::AFTER_SNAPSHOT_READ.set(Some(Box::new(move || {
            read.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(10)).unwrap();
        })));
        costs.state()
    });
    started.await.unwrap();
    env.app.lock().await;
    release.send(()).unwrap();
    let page = reading.await.unwrap();
    assert_eq!((page.total, page.todo, page.sections.len()), (0, 0, 0));
}

#[tokio::test]
async fn a_failed_read_can_be_retried() {
    set_clock(at(TODAY, 12));
    let mock = MockBackend::new(MockScenario::Showcase);
    mock.fail_next(method::COSTS, BackendError::Vault(VaultError::RestoreStaged));
    let (app, _rec) = crate::testing::start(mock.clone(), "en-US").await;
    let costs = app.costs();
    let failed = Some("The vault could not be read. The records were not changed.");
    let page = costs.state();
    assert_eq!((page.loaded, page.error.as_deref(), page.empty), (false, failed, None));
    costs.reload().await;
    assert_eq!((costs.state().total, costs.state().error), (12, None));

    mock.fail_next(method::COSTS, BackendError::Vault(VaultError::RestoreStaged));
    costs.reload().await;
    let page = costs.state();
    assert_eq!((page.total, page.error.as_deref()), (12, failed));
}

#[tokio::test]
async fn the_details_go_with_the_row() {
    let env = env(MockScenario::Showcase).await;
    let costs = env.costs();
    let shown = || env.page().detail.map(|detail| detail.name);
    costs.select(Some(env.named("hk-relay").id));
    let there = Some("hk-relay".to_owned());
    assert_eq!(shown(), there);
    for scope in [CostScope::Domains, CostScope::Unrecorded] {
        costs.show(scope);
        assert_eq!(shown(), None);
    }
    costs.show(CostScope::Hosts);
    assert_eq!(shown(), there);
    costs.set_filter("vultr".into());
    assert_eq!(shown(), None);
    costs.set_filter(String::new());
    costs.toggle(CostSection::Soon);
    assert_eq!(shown(), None);
    costs.toggle(CostSection::Soon);
    assert_eq!(shown(), there);
}

#[tokio::test]
async fn deleting_a_host_updates_its_costs() {
    let env = env(MockScenario::Showcase).await;
    let before = env.reads();
    env.app.hosts().remove(vec![SHOWCASE_HOSTS[8].to_string()], vec![]).await.unwrap();
    assert_eq!(env.named("生产环境").hosts.as_deref(), Some("Hosts 2"));
    assert_eq!(env.detail("生产环境").hosts.len(), 2);
    assert_eq!(env.reads(), before + 1);
    env.app.hosts().remove(vec![SHOWCASE_HOSTS[14].to_string()], vec![]).await.unwrap();
    assert_eq!(env.reads(), before + 1);
}

#[tokio::test]
async fn deleting_a_cost_leaves_its_hosts() {
    let env = env(MockScenario::Showcase).await;
    let costs = env.costs();
    let [host, domain] = ["test-api-01", "example.cn"].map(|name| env.named(name).id);
    let deletion = |id: &str| view::deletion(&costs.inner.lock(), id, ZH).unwrap();
    assert_eq!(deletion(&host).title, "删除「test-api-01」的费用记录？");
    assert_eq!(deletion(&host).text, "价格、到期日和备注将被删除，并停止提醒。关联的主机不受影响。");
    assert_eq!(deletion(&domain).text, "价格、到期日和备注将被删除，并停止提醒和查询。域名本身不受影响。");
    costs.select(Some(host.clone()));
    costs.show(CostScope::Vendor { name: "Vultr".into() });
    costs.delete(host.clone()).await.unwrap();
    let page = env.page();
    assert_eq!((page.total, page.detail, page.scope), (11, None, CostScope::All));
    assert_eq!(costs.deletion(host), None);
    assert_eq!(env.mock.costs().await.unwrap().len(), 11);
    assert_eq!(costs.for_host(SHOWCASE_HOSTS[10].to_string()).unwrap().meta, "Not recorded");
}

#[tokio::test]
async fn the_overview_shows_the_earliest() {
    let env = env(MockScenario::Showcase).await;
    let row = |n: usize| -> HostRow { env.app.hosts().row(SHOWCASE_HOSTS[n].to_string()).unwrap() };
    let text = |text: &str, tone| Some(CostText { text: text.into(), tone });
    assert_eq!((row(0).expires, row(2).expires), (text("8 days", CostTone::Plain), None));
    let revision = env.app.hosts().state().revision;
    let second = CostEntry {
        due: Some(Due {
            start: date(2026, 12, 22),
            renewed: 0,
        }),
        ..monthly("address", &[SHOWCASE_HOSTS[0]])
    };
    let once = CostEntry {
        cycle: Cycle::Once,
        ..monthly("setup", &[SHOWCASE_HOSTS[2]])
    };
    env.save(vec![second, once]).await;
    assert_eq!(row(0).expires, text("2 days overdue", CostTone::Alert));
    assert_eq!((row(1).expires, row(2).expires), (text("8 days", CostTone::Plain), None));
    let changed = env.app.hosts().state().revision;
    assert_ne!(changed, revision);
    env.costs().set_filter("x".into());
    env.costs().reload().await;
    assert_eq!(env.app.hosts().state().revision, changed);
}

#[tokio::test]
async fn host_section_texts() {
    let env = env(MockScenario::Showcase).await;
    let shown = |n: usize| {
        let costs = env.costs().host_costs(&SHOWCASE_HOSTS[n].to_string(), ZH).unwrap();
        let entries: Vec<_> = costs.entries.iter().map(|entry| (entry.name.clone(), facts(&entry.facts))).collect();
        (costs.meta, entries)
    };
    assert_eq!(shown(2), ("未记录".into(), vec![]));
    let lines = |lines: &[&str]| lines.iter().map(|line| line.to_string()).collect::<Vec<_>>();
    let tokyo = lines(&["到期 2027-03-08 · 74 天 Plain", "续费价格 ¥99.00 / 年", "商家 阿里云"]);
    assert_eq!(shown(6), (String::new(), vec![(String::new(), tokyo.clone())]));
    let order = lines(&["到期 2027-01-01 · 8 天 Plain", "续费价格 €38.70 / 月", "商家 Hetzner"]);
    assert_eq!(shown(0), ("生产环境 · 共用主机 3".into(), vec![(String::new(), order)]));

    env.save(vec![monthly("IPv4", &[SHOWCASE_HOSTS[6]])]).await;
    let address = lines(&["到期 2026-12-24 · 今天到期 Warning", "续费价格 $5.00 / 月"]);
    assert_eq!(shown(6), ("2".into(), vec![("IPv4".into(), address), ("vps-tokyo".into(), tokyo)]));
}

#[tokio::test]
async fn an_empty_page_says_what_to_do() {
    let env = env(MockScenario::Populated { connections: 2, groups: 0 }).await;
    let page = env.costs().snapshot(ZH);
    let first = CostEmpty::First {
        title: "暂无费用记录".into(),
        text: "记录主机和域名的续费价格与到期日，到期前会发送通知。".into(),
    };
    assert_eq!((page.empty, page.total), (Some(first), 0));
    assert_eq!(page.scopes.last().unwrap().count, 2);
    let hosts: Vec<Uuid> = env.mock.connections().await.unwrap().iter().map(|host| host.id).collect();
    env.save(vec![monthly("both", &hosts)]).await;
    env.costs().show(CostScope::Unrecorded);
    let page = env.costs().snapshot(ZH);
    assert_eq!(
        page.empty,
        Some(CostEmpty::Recorded {
            title: "全部主机已有费用记录".into()
        })
    );
    assert_eq!(page.scopes.last().unwrap().scope, CostScope::Domains);
}

#[tokio::test]
async fn the_reminder_setting_decides_what_needs_action() {
    let env = env(MockScenario::Showcase).await;
    set_clock(at(date(2027, 2, 6), 0));
    env.costs().refresh();
    for (days, todo) in [(Some(30), 4), (Some(14), 3), (None, 4)] {
        env.app.settings().set_cost_reminder(days).await.unwrap();
        assert_eq!(env.page().todo, todo, "{days:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_scenes_of_the_pictures() {
    let env = env(MockScenario::Showcase).await;
    assert!(show(&env.app, &env.mock, MockCostScene::States).await);
    for (name, expected) in [
        ("hk-relay", None),
        ("example.org", Some("无法连接注册局，稍后自动重试。")),
        ("example.de", Some("注册局不公布到期日，请手动填写并在续费后更新。")),
        ("exmaple.org", Some("注册局没有此域名，请检查拼写。")),
        ("old-project.net", Some("尚未确认是否已续费。")),
        ("old-shop.net", Some("域名处于赎回期，即将被删除。")),
    ] {
        assert_eq!(env.detail(name).banner.map(|banner| banner.title).as_deref(), expected, "{name}");
    }
    assert!(env.detail("example.com").banner.unwrap().title.starts_with("到期日为手动填写"));
    let note = env.costs().snapshot(ZH).note;
    assert_eq!(
        (note.rates.text.as_str(), note.skipped.as_deref()),
        ("汇率 2026-12-11，暂时无法更新", Some("未计入：₽6,000.00 / 年（无汇率）、未填价格 1、一次性 1"))
    );

    assert!(show(&env.app, &env.mock, MockCostScene::Empty).await);
    assert!(matches!(env.page().empty, Some(CostEmpty::First { .. })));
    assert!(show(&env.app, &env.mock, MockCostScene::Failed).await);
    assert!(!env.page().loaded && env.page().error.is_some());
    env.costs().reload().await;
    assert_eq!((env.page().total, env.page().error), (12, None));

    assert!(show(&env.app, &env.mock, MockCostScene::Adding).await);
    env.costs().open_form(CostFormStart::Domains);
    for text in ["example.net\nexample.app\nexample.cn\nexample.de\nshop.example.net", "example.net\nexample.io"] {
        env.costs().edit_form(CostFormChange::Domains { text: text.into() });
        seconds(10).await;
    }
    let row = env.costs().form_in(ZH).unwrap().results.pop().unwrap();
    assert_eq!((row.name.as_str(), row.busy), ("example.io", true));
}
