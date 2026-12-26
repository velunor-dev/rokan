//! Host model performance gate. Only release builds can pass. Expected rows depend on the
//! `Populated` fixture's numbering and default grouping. The concurrent query measurement
//! is informational.

use rokan_app::app::{App, BootState, Listener, ModelId, SystemInfo};
use rokan_app::backend::mock::MockScenario;
use rokan_app::hosts::Hosts;
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use tokio::runtime::{Builder, Runtime};

const CONNECTIONS: u32 = 5000;
const GROUPS: u32 = 200;
const WARMUP: usize = 20;
const LOAD_ROUNDS: usize = 5;
const ROUNDS: usize = 200;
const ROW_ROUNDS: usize = 1000;
const PAGE: u32 = 60;
const SEARCH_LIMIT: usize = 20;
const QUERIES: [&str; 5] = ["w", "we", "web", "web-", "web-1"];
const WAIT: Duration = Duration::from_secs(5);

struct Quiet;

impl Listener for Quiet {
    fn changed(&self, _model: ModelId) {}
    fn clipboard(&self, _session: String, _generation: u64, _text: String) {}
}

struct Item {
    name: String,
    samples: Vec<Duration>,
    p50: Option<Duration>,
    p99: Option<Duration>,
}

impl Item {
    fn new(name: impl Into<String>, mut samples: Vec<Duration>, p50: Option<Duration>, p99: Option<Duration>) -> Item {
        samples.sort();
        Item {
            name: name.into(),
            samples,
            p50,
            p99,
        }
    }

    fn pass(&self) -> bool {
        self.p50.is_none_or(|budget| percentile(&self.samples, 0.50) <= budget) && self.p99.is_none_or(|budget| percentile(&self.samples, 0.99) <= budget)
    }
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    sorted[((p * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len()) - 1]
}

fn ms(d: Duration) -> String {
    format!("{:.3} ms", d.as_secs_f64() * 1e3)
}

fn check(ok: bool, what: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what()) }
}

fn kind(n: u32) -> &'static str {
    ["web", "db", "cache"][(n % 3) as usize]
}

fn name(n: u32) -> String {
    format!("{}-{n}", kind(n))
}

fn expected_matches(token: &str) -> usize {
    (1..=CONNECTIONS)
        .filter(|&n| {
            let tier = if n % 2 == 0 { "prod" } else { "staging" };
            let fields = [
                name(n),
                format!("10.{}.{}.{}", n / 65536, n / 256 % 256, n % 256),
                "root".into(),
                format!("group-{}", n % GROUPS),
                kind(n).into(),
                tier.into(),
            ];
            fields.iter().any(|field| field.contains(token))
        })
        .count()
}

fn first_section() -> impl Iterator<Item = u32> {
    (1..=CONNECTIONS).filter(|n| n % GROUPS == 0)
}

fn first_by_name() -> String {
    first_section().min_by_key(|&n| (kind(n), n)).map(name).unwrap_or_default()
}

fn started_app() -> Result<Arc<App>, String> {
    let app = App::mock(
        MockScenario::Populated {
            connections: CONNECTIONS,
            groups: GROUPS,
        },
        Arc::new(Quiet),
    );
    app.start(SystemInfo {
        locale: "en-US".into(),
        preferred_scale: 100,
    });
    let deadline = Instant::now() + WAIT;
    loop {
        match app.state().boot {
            BootState::Ready => return Ok(app),
            BootState::Starting if Instant::now() < deadline => thread::sleep(Duration::from_millis(1)),
            other => return Err(format!("boot did not reach Ready: {other:?}")),
        }
    }
}

fn load_round(rt: &Runtime) -> Result<(Duration, Arc<App>), String> {
    let app = started_app()?;
    let hosts = app.hosts();
    let before = hosts.state().revision;
    let start = Instant::now();
    let deadline = start + WAIT;
    rt.block_on(hosts.reload()).map_err(|e| format!("reload: {e}"))?;
    loop {
        let state = hosts.state();
        if state.revision > before && !state.loading {
            let page = hosts.rows(0, PAGE);
            if page.revision == state.revision && page.rows.len() == PAGE as usize {
                return Ok((start.elapsed(), app));
            }
        }
        check(Instant::now() < deadline, || {
            format!("load: no {PAGE}-row page of a new revision within {WAIT:?}")
        })?;
    }
}

fn filter(hosts: &Hosts, query: &str) -> Result<Item, String> {
    let expected = expected_matches(query);
    let mut samples = Vec::with_capacity(ROUNDS);
    for i in 0..WARMUP + ROUNDS {
        hosts.set_query(String::new());
        let start = Instant::now();
        hosts.set_query(query.into());
        let page = hosts.rows(0, PAGE);
        let elapsed = start.elapsed();
        check(page.rows.len() == expected.min(PAGE as usize), || {
            format!("filter {query:?}: page has {} rows, expected {}", page.rows.len(), expected.min(PAGE as usize))
        })?;
        if i >= WARMUP {
            samples.push(elapsed);
        }
    }
    let shown = hosts.state().shown as usize;
    check(shown == expected, || format!("filter {query:?}: {shown} shown, expected {expected}"))?;
    Ok(Item::new(
        format!("filter {query:?} ({expected} matches)"),
        samples,
        Some(Duration::from_millis(3)),
        Some(Duration::from_millis(6)),
    ))
}

fn sort(rt: &Runtime, hosts: &Hosts, column: &str, first: impl Fn(bool) -> String) -> Result<Item, String> {
    let mut samples = Vec::with_capacity(ROUNDS);
    for i in 0..WARMUP + ROUNDS {
        let ascending = i % 2 == 0;
        let before = hosts.state().revision;
        let start = Instant::now();
        rt.block_on(hosts.set_sort(column.into(), ascending))
            .map_err(|e| format!("set_sort {column}: {e}"))?;
        let page = hosts.rows(0, PAGE);
        let elapsed = start.elapsed();
        let revision = hosts.state().revision;
        check(page.revision == before + 1 && revision == before + 1, || {
            format!("sort {column}: revision {before} became {revision} (page {}), expected one more", page.revision)
        })?;
        let (got, want) = (page.rows.first().map(|row| row.name.as_str()).unwrap_or_default(), first(ascending));
        check(got == want, || {
            format!("sort {column} ascending={ascending}: first row {got:?}, expected {want:?}")
        })?;
        if i >= WARMUP {
            samples.push(elapsed);
        }
    }
    Ok(Item::new(
        format!("sort {column}"),
        samples,
        Some(Duration::from_millis(3)),
        Some(Duration::from_millis(6)),
    ))
}

fn rows(hosts: &Hosts, offset: u32) -> Result<Item, String> {
    let mut samples = Vec::with_capacity(ROW_ROUNDS);
    for i in 0..WARMUP + ROW_ROUNDS {
        let start = Instant::now();
        let page = hosts.rows(offset, PAGE);
        let elapsed = start.elapsed();
        check(page.rows.len() == PAGE as usize, || format!("rows({offset}, {PAGE}): {} rows", page.rows.len()))?;
        if i >= WARMUP {
            samples.push(elapsed);
        }
    }
    Ok(Item::new(format!("rows({offset}, {PAGE})"), samples, None, Some(Duration::from_micros(200))))
}

fn rows_while_filtering(hosts: &Arc<Hosts>) -> Result<Item, String> {
    let done = AtomicBool::new(false);
    let (samples, updater) = thread::scope(|scope| {
        let updater = scope.spawn(|| {
            let (begin, mut updates) = (Instant::now(), 0u32);
            let mut deadline = begin;
            for query in QUERIES.iter().chain([&""]).cycle() {
                if done.load(Ordering::SeqCst) {
                    break;
                }
                hosts.set_query((*query).into());
                updates += 1;
                deadline += Duration::from_millis(1);
                if let Some(wait) = deadline.checked_duration_since(Instant::now()) {
                    thread::sleep(wait);
                }
            }
            (updates, begin.elapsed())
        });
        let mut samples = Vec::with_capacity(ROW_ROUNDS);
        for i in 0..WARMUP + ROW_ROUNDS {
            let start = Instant::now();
            let page = hosts.rows(0, PAGE);
            let elapsed = start.elapsed();
            drop(page);
            if i >= WARMUP {
                samples.push(elapsed);
            }
            thread::sleep(Duration::from_micros(250));
        }
        done.store(true, Ordering::SeqCst);
        (samples, updater.join())
    });
    let (updates, span) = updater.map_err(|_| "query update thread panicked".to_owned())?;
    hosts.set_query(String::new());
    Ok(Item::new(
        format!("rows(0, {PAGE}) while the query changes every 1 ms ({updates} updates in {})", ms(span)),
        samples,
        None,
        None,
    ))
}

fn search(app: &App, query: &str) -> Result<Item, String> {
    let expected = expected_matches(query).min(SEARCH_LIMIT);
    let mut samples = Vec::with_capacity(ROUNDS);
    for i in 0..WARMUP + ROUNDS {
        let start = Instant::now();
        let results = app.global_search(query.into(), None);
        let elapsed = start.elapsed();
        check(results.len() == expected, || {
            format!("search {query:?}: {} results, expected {expected}", results.len())
        })?;
        if i >= WARMUP {
            samples.push(elapsed);
        }
    }
    Ok(Item::new(
        format!("search {query:?}"),
        samples,
        Some(Duration::from_millis(3)),
        Some(Duration::from_millis(6)),
    ))
}

fn run() -> Result<Vec<Item>, String> {
    let rt = Builder::new_current_thread().enable_all().build().map_err(|e| format!("runtime: {e}"))?;
    let mut items = Vec::new();

    let mut loads = Vec::with_capacity(LOAD_ROUNDS);
    let mut app = None;
    for i in 0..WARMUP + LOAD_ROUNDS {
        let (elapsed, built) = load_round(&rt)?;
        if i >= WARMUP {
            loads.push(elapsed);
        }
        app = Some(built);
    }
    items.push(Item::new(
        "load (fresh App, reload to 60-row page)",
        loads,
        Some(Duration::from_millis(30)),
        None,
    ));
    let app = app.ok_or("no load round ran")?;
    let hosts = app.hosts();
    let total = hosts.state().total;
    check(total == CONNECTIONS, || format!("total {total}, expected {CONNECTIONS}"))?;
    let first = hosts.rows(0, 1).rows.first().map(|row| row.name.clone()).unwrap_or_default();
    check(first == first_by_name(), || {
        format!("first row by name {first:?}, expected {:?}", first_by_name())
    })?;

    for query in QUERIES {
        items.push(filter(&hosts, query)?);
    }
    hosts.set_query(String::new());

    let (low, high) = (first_section().min().unwrap_or_default(), first_section().max().unwrap_or_default());
    items.push(sort(&rt, &hosts, "host", |ascending| name(if ascending { low } else { high }))?);
    items.push(sort(&rt, &hosts, "last_used", |ascending| name(if ascending { high } else { low }))?);

    items.push(rows(&hosts, 0)?);
    items.push(rows(&hosts, 4900)?);
    items.push(search(&app, "web-1")?);
    items.push(rows_while_filtering(&hosts)?);
    Ok(items)
}

fn main() -> ExitCode {
    let model = Command::new("sysctl")
        .args(["-n", "hw.model"])
        .output()
        .map_or_else(|_| "unknown".to_owned(), |output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
    let release = !cfg!(debug_assertions);
    println!("machine: {model}");
    println!("build: {}", if release { "release" } else { "debug" });
    println!("data: mock, {CONNECTIONS} connections in {GROUPS} groups, 2 tags each; {WARMUP} warm-up iterations per measurement");
    println!();
    let items = match run() {
        Ok(items) => items,
        Err(e) => {
            eprintln!("error: {e}");
            println!("FAIL");
            return ExitCode::FAILURE;
        }
    };
    println!("| measurement | samples | p50 | p99 | budget | result |");
    println!("| --- | --- | --- | --- | --- | --- |");
    for item in &items {
        let budget = match (item.p50, item.p99) {
            (None, None) => "report only".to_owned(),
            (p50, p99) => [p50.map(|d| format!("p50 <= {}", ms(d))), p99.map(|d| format!("p99 <= {}", ms(d)))]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(", "),
        };
        let result = match (item.p50.is_some() || item.p99.is_some(), item.pass()) {
            (false, _) => "-",
            (true, true) => "pass",
            (true, false) => "FAIL",
        };
        println!(
            "| {} | {} | {} | {} | {budget} | {result} |",
            item.name,
            item.samples.len(),
            ms(percentile(&item.samples, 0.50)),
            ms(percentile(&item.samples, 0.99))
        );
    }
    println!();
    if !release {
        println!("debug build: not a gate run, budgets are only checked in release builds");
    }
    if release && items.iter().all(Item::pass) {
        println!("PASS");
        ExitCode::SUCCESS
    } else {
        println!("FAIL");
        ExitCode::FAILURE
    }
}
