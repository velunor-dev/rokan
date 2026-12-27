//! The costs of the board. Their dates move with the day the mock was made, so the days left stay those of the board,
//! whose day is BOARD_DAY. `seed` adds what is not in the vault: the rates and the last answers of the registries.
//!
//! `States` has domains in every state, old rates that cannot be updated and a currency without one. `Adding` is the
//! board with registries for the window that adds domains. Without an answer of its own a domain gets what its record
//! has, and the bank gives the rates of the board.
//!
//! The registry of SILENT never answers in the scene of the window that adds domains. The lookups come one after another,
//! so the picture of the board needs that domain to be entered after the others were answered.

use super::{BResult, BackendError, BoxFuture, MockBackend, SHOWCASE_HOSTS, State, method, showcase::showcase};
use crate::app::App;
use crate::costs::lookup::{Fault, Found};
use crate::costs::{FaultKind, Looked, today};
use crate::monitor::now;
use jiff::civil::{Date, date};
use rokan_core::costs::{Cost, CostEntry, CostKind, Cycle, CycleUnit, Due, Expires, Phase, Price, Registry};
use rokan_core::zone;
use std::collections::HashMap;
use uuid::Uuid;

const BOARD_DAY: Date = date(2026, 12, 24);

const MONTH: Cycle = Cycle::Every {
    count: 1,
    unit: CycleUnit::Month,
};
const YEAR: Cycle = Cycle::Every {
    count: 1,
    unit: CycleUnit::Year,
};

const SILENT: &str = "example.io";
const CLOUDFLARE: &str = "Cloudflare, Inc.";
const NAMECHEAP: &str = "Namecheap, Inc.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockCostScene {
    Board,
    States,
    Empty,
    Failed,
    Adding,
}

fn moved(day: Date) -> Date {
    today(&zone::system()).saturating_add(day.duration_since(BOARD_DAY))
}

fn price(minor: i64, currency: &str) -> Option<Price> {
    Some(Price {
        minor,
        currency: currency.into(),
    })
}

fn starting(day: Date) -> Option<Due> {
    Some(Due { start: moved(day), renewed: 0 })
}

fn host(name: &str, vendor: &str, price: Option<Price>, cycle: Cycle, start: Option<Date>, auto_renew: bool, hosts: &[usize]) -> CostEntry {
    CostEntry {
        kind: CostKind::Host,
        name: name.into(),
        hosts: hosts.iter().map(|n| SHOWCASE_HOSTS[*n]).collect(),
        vendor: vendor.into(),
        price,
        cycle,
        due: start.and_then(starting),
        pinned: false,
        auto_renew,
        notes: String::new(),
        registry: None,
    }
}

fn domain(name: &str, vendor: &str, registrar: &str, price: Option<Price>, day: Date, auto_renew: bool) -> CostEntry {
    CostEntry {
        kind: CostKind::Domain,
        registry: Some(Registry {
            expires: Some(Expires::On(moved(day))),
            registrar: Some(registrar.into()),
            phase: Phase::Active,
            held: None,
            confirmed: None,
        }),
        ..host(name, vendor, price, YEAR, None, auto_renew, &[])
    }
}

fn phase(phase: Phase, mut entry: CostEntry) -> CostEntry {
    if let Some(registry) = &mut entry.registry {
        registry.phase = phase;
    }
    entry
}

fn numbered(entries: impl IntoIterator<Item = CostEntry>) -> Vec<Cost> {
    let entries = entries.into_iter().enumerate();
    entries
        .map(|(n, entry)| Cost {
            id: showcase(0x5c08, n as u16),
            entry,
        })
        .collect()
}

pub(super) fn board() -> Vec<Cost> {
    let (cloudflare, namecheap) = (CLOUDFLARE, NAMECHEAP);
    numbered([
        domain("old-project.net", "Namecheap", namecheap, price(1498, "USD"), date(2026, 12, 22), false),
        host("hk-relay", "搬瓦工", price(4999, "USD"), YEAR, Some(date(2026, 12, 27)), false, &[]),
        CostEntry {
            notes: "同一个订单，价格为合计。扣款账户：公司信用卡。".into(),
            ..host("生产环境", "Hetzner", price(3870, "EUR"), MONTH, Some(date(2027, 1, 1)), true, &[0, 8, 1])
        },
        host("test-api-01", "Vultr", price(1200, "USD"), MONTH, Some(date(2027, 1, 1)), true, &[10]),
        domain("example.dev", "Cloudflare", cloudflare, price(1218, "USD"), date(2027, 1, 19), true),
        host("vps-tokyo", "阿里云", price(9900, "CNY"), YEAR, Some(date(2027, 3, 8)), false, &[6]),
        host("test-worker-01", "RackNerd", price(2199, "USD"), YEAR, Some(date(2027, 4, 30)), false, &[4]),
        domain("example.com", "Cloudflare", cloudflare, price(1044, "USD"), date(2027, 8, 13), true),
        domain("example.org", "Namecheap", namecheap, None, date(2027, 8, 30), false),
        domain("example.cn", "阿里云", "阿里云计算有限公司", price(3800, "CNY"), date(2027, 11, 2), false),
        host("render-gpu", "AWS", price(3000, "USD"), Cycle::Usage, None, false, &[]),
        host("jp-lite", "GreenCloud", price(6900, "USD"), Cycle::Once, None, false, &[]),
    ])
}

fn states() -> Vec<Cost> {
    let unpublished = |mut entry: CostEntry| {
        if let Some(registry) = &mut entry.registry {
            (registry.expires, registry.registrar) = (None, None);
        }
        entry
    };
    let namecheap = |name, day| domain(name, "Namecheap", NAMECHEAP, price(1498, "USD"), day, false);
    numbered([
        host("hk-relay", "搬瓦工", price(4999, "USD"), YEAR, Some(date(2026, 12, 27)), false, &[]),
        domain("example.org", "Namecheap", NAMECHEAP, None, date(2027, 8, 30), false),
        CostEntry {
            due: starting(date(2027, 5, 4)),
            ..unpublished(domain("example.de", "Hetzner", "", price(1190, "EUR"), date(2027, 5, 4), false))
        },
        CostEntry {
            registry: None,
            ..namecheap("exmaple.org", date(2027, 8, 30))
        },
        phase(Phase::AutoRenewed, namecheap("old-project.net", date(2027, 12, 22))),
        phase(Phase::Redemption, namecheap("old-shop.net", date(2026, 11, 18))),
        CostEntry {
            due: starting(date(2027, 6, 30)),
            pinned: true,
            ..domain("example.com", "Cloudflare", CLOUDFLARE, price(1044, "USD"), date(2027, 8, 13), true)
        },
        host("ru-relay", "Timeweb", price(50_000, "RUB"), MONTH, Some(date(2027, 1, 20)), true, &[]),
        host("jp-lite", "GreenCloud", price(6900, "USD"), Cycle::Once, None, false, &[]),
    ])
}

fn looked(scene: MockCostScene, cost: &Cost) -> Option<(Uuid, Looked)> {
    if cost.entry.kind != CostKind::Domain {
        return None;
    }
    let zone = zone::system();
    let at = |day: Date, hour, minute| {
        day.at(hour, minute, 0, 0)
            .to_zoned_datetime(zone.clone())
            .map_or(0, |at| at.timestamp().as_second())
    };
    let morning = at(today(&zone), 9, 12);
    let good = Looked {
        at: morning,
        good: Some(morning),
        ..Looked::default()
    };
    let looked = match cost.entry.name.as_str() {
        "exmaple.org" => Looked {
            good: None,
            fault: Some(FaultKind::NotFound),
            ..good
        },
        "example.org" if scene == MockCostScene::States => Looked {
            good: Some(at(moved(date(2026, 12, 17)), 10, 0)),
            fault: Some(FaultKind::Offline),
            failing_since: Some(morning),
            ..good
        },
        _ => good,
    };
    Some((cost.id, looked))
}

pub(crate) fn seed(app: &App) {
    app.costs().seed(
        &rates(date(2026, 12, 23)),
        false,
        board().iter().filter_map(|cost| looked(MockCostScene::Board, cost)),
    );
}

fn rates(day: Date) -> Vec<u8> {
    let xml = include_str!("../../costs/ecb.xml");
    xml.replace("2026-12-23", &moved(day).to_string()).into_bytes()
}

fn registries() -> HashMap<String, Result<Found, Fault>> {
    let found = |day: Option<Date>| {
        Ok(Found::Registered {
            expires: day.map(|day| Expires::On(moved(day))),
            registrar: day.map(|_| CLOUDFLARE.into()),
            phase: Phase::Active,
        })
    };
    [
        ("example.net", found(Some(date(2027, 10, 5)))),
        ("example.app", found(Some(date(2027, 3, 21)))),
        ("example.de", found(None)),
    ]
    .map(|(name, answer)| (name.to_owned(), answer))
    .into()
}

pub(crate) async fn show(app: &App, mock: &MockBackend, scene: MockCostScene) -> bool {
    let costs = match scene {
        MockCostScene::Board | MockCostScene::Adding | MockCostScene::Failed => board(),
        MockCostScene::States => states(),
        MockCostScene::Empty => Vec::new(),
    };
    let old = scene == MockCostScene::States;
    let day = if old { date(2026, 12, 11) } else { date(2026, 12, 23) };
    app.costs().seed(&rates(day), old, costs.iter().filter_map(|cost| looked(scene, cost)));
    {
        let mut state = mock.lock();
        state.costs = costs;
        state.registries.adding = scene == MockCostScene::Adding;
        state.registries.answers = if state.registries.adding { registries() } else { HashMap::new() };
    }
    if scene == MockCostScene::Failed {
        app.costs().forget();
        mock.fail_next(method::COSTS, BackendError::Unavailable);
    }
    app.costs().reload().await;
    app.costs().state().loaded != (scene == MockCostScene::Failed)
}

#[derive(Default)]
pub(super) struct Registries {
    answers: HashMap<String, Result<Found, Fault>>,
    asked: Vec<(String, u64)>,
    rates: Option<Vec<u8>>,
    adding: bool,
}

#[cfg(test)]
impl MockBackend {
    pub(crate) fn set_costs(&self, costs: Vec<Cost>) {
        self.lock().costs = costs;
    }

    pub(crate) fn set_registry(&self, name: &str, answer: Result<Found, Fault>) {
        self.lock().registries.answers.insert(name.to_owned(), answer);
    }

    pub(crate) fn set_exchange_rates(&self, xml: &[u8]) {
        self.lock().registries.rates = Some(xml.to_vec());
    }

    pub(crate) fn asked_domains(&self) -> Vec<(String, u64)> {
        std::mem::take(&mut self.lock().registries.asked)
    }

    pub(crate) fn times(&self, op: &str) -> u32 {
        self.lock().counts.get(op).copied().unwrap_or_default()
    }
}

impl MockBackend {
    pub(super) fn ask_registry(&self, name: String) -> BoxFuture<'_, Result<Found, Fault>> {
        let silent = {
            let registries = &mut self.lock().registries;
            registries.asked.push((name.clone(), now()));
            registries.adding && name == SILENT
        };
        if silent {
            return Box::pin(std::future::pending());
        }
        let answer = self.finish(self.quiet(method::LOOK_UP_DOMAIN), move |state| Ok(state.registry(&name)));
        Box::pin(async move { answer.await.unwrap_or(Err(Fault::Offline)) })
    }
}

impl State {
    fn registry(&self, name: &str) -> Result<Found, Fault> {
        if let Some(answer) = self.registries.answers.get(name) {
            return answer.clone();
        }
        let registry = self
            .costs
            .iter()
            .find(|cost| cost.entry.name == name)
            .and_then(|cost| cost.entry.registry.clone());
        Ok(registry.map_or(Found::NotFound, |registry| Found::Registered {
            expires: registry.expires,
            registrar: registry.registrar,
            phase: registry.phase,
        }))
    }

    pub(super) fn exchange_rates(&self) -> BResult<Vec<u8>> {
        Ok(self.registries.rates.clone().unwrap_or_else(|| rates(date(2026, 12, 23))))
    }

    pub(super) fn save_costs(&mut self, costs: Vec<(Option<Uuid>, CostEntry)>) -> BResult<Vec<Cost>> {
        let known = |id: &Uuid| self.costs.iter().any(|cost| cost.id == *id);
        if !costs.iter().all(|(id, _)| id.as_ref().is_none_or(known)) {
            return Err(BackendError::Unavailable);
        }
        let saved: Vec<Cost> = costs
            .into_iter()
            .map(|(id, entry)| Cost {
                id: id.unwrap_or_else(|| self.next_id()),
                entry,
            })
            .collect();
        for cost in &saved {
            match self.costs.iter_mut().find(|known| known.id == cost.id) {
                Some(known) => *known = cost.clone(),
                None => self.costs.push(cost.clone()),
            }
        }
        Ok(saved)
    }
}
