//! Compare upstream parsing with Terminal feed and concurrent frame acquisition. Flush
//! throttled output before stopping the timer and count search marks outside acquire timing.
//! Use the same clamped size for both paths. Only release builds qualify for the performance
//! gate.

use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rokan_term::Term;
use rokan_term::corpus::{MIXED_ANSI_SEED, mixed_ansi};
use rokan_term::event::VoidListener;
use rokan_term::frame::SEARCH_MATCH;
use rokan_term::palette::Palette;
use rokan_term::session::{TermSize, Terminal, outbound_channel};
use rokan_term::term::Config;
use rokan_term::vte::ansi::Processor;

const ROUNDS: usize = 20;
const CHUNK: usize = 64 << 10;
const SCROLLBACK: usize = 10_000;
const ACQUIRE_INTERVAL: Duration = Duration::from_millis(16);
const USAGE: &str = "usage: bench_feed --cols <n> --rows <n> [--search <regex>]";

fn value<'a>(args: &'a [String], name: &str) -> Option<&'a String> {
    args.iter()
        .position(|arg| arg == name)
        .map(|index| args.get(index + 1).unwrap_or_else(|| panic!("{USAGE} (missing value for {name})")))
}

fn arg(args: &[String], name: &str) -> u16 {
    value(args, name)
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("{USAGE} (missing or invalid {name})"))
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    sorted[((p * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len()) - 1]
}

fn stats(mut samples: Vec<Duration>) -> (usize, [Duration; 3]) {
    samples.sort();
    (samples.len(), [0.50, 0.95, 0.99].map(|p| percentile(&samples, p)))
}

fn mb_per_s(bytes: usize, elapsed: Duration) -> f64 {
    bytes as f64 / (1 << 20) as f64 / elapsed.as_secs_f64()
}

fn upstream(size: TermSize, corpus: &[u8]) -> Duration {
    let config = Config {
        kitty_keyboard: true,
        scrolling_history: SCROLLBACK,
        ..Default::default()
    };
    let mut term = Term::new(config, &size, VoidListener);
    let mut parser: Processor = Processor::new();
    let start = Instant::now();
    for _ in 0..ROUNDS {
        for chunk in corpus.chunks(CHUNK) {
            parser.advance(&mut term, chunk);
        }
    }
    start.elapsed()
}

fn terminal(size: TermSize, corpus: &[u8], search: Option<&str>) -> (Duration, Vec<Duration>, Vec<Duration>, Vec<usize>) {
    let (tx, _rx) = outbound_channel(64);
    let terminal = Terminal::new(size, Palette::default(), SCROLLBACK, tx, Box::new(|_| {}));
    if let Some(pattern) = search {
        terminal.search(pattern).expect("valid --search pattern");
        terminal.take_publish_timings();
    }
    let done = AtomicBool::new(false);
    let (elapsed, (acquires, marked)) = thread::scope(|scope| {
        let acquirer = scope.spawn(|| {
            let (mut samples, mut marked) = (Vec::new(), Vec::new());
            while !done.load(Ordering::SeqCst) {
                let start = Instant::now();
                let frame = terminal.acquire();
                samples.push(start.elapsed());
                if let Some(frame) = frame.filter(|_| search.is_some()) {
                    marked.push(frame.cells().iter().filter(|cell| cell.flags & SEARCH_MATCH != 0).count());
                }
                thread::sleep(ACQUIRE_INTERVAL);
            }
            (samples, marked)
        });
        let start = Instant::now();
        for _ in 0..ROUNDS {
            for chunk in corpus.chunks(CHUNK) {
                terminal.feed(chunk);
            }
        }
        terminal.flush_pending();
        let elapsed = start.elapsed();
        done.store(true, Ordering::SeqCst);
        (elapsed, acquirer.join().unwrap())
    });
    let publishes = terminal.take_publish_timings();
    terminal.close();
    (elapsed, publishes, acquires, marked)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let (cols, rows) = (arg(&args, "--cols").max(2), arg(&args, "--rows").max(1));
    let search = value(&args, "--search").map(String::as_str);
    let size = TermSize {
        cols,
        rows,
        cell_width: 8,
        cell_height: 16,
    };
    let corpus = mixed_ansi(MIXED_ANSI_SEED, 10 << 20);
    let bytes = corpus.len() * ROUNDS;
    let model = Command::new("sysctl")
        .args(["-n", "hw.model"])
        .output()
        .map_or_else(|_| "unknown".to_owned(), |output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
    let release = !cfg!(debug_assertions);
    let build = if release { "release" } else { "debug" };

    let reference = upstream(size, &corpus);
    let (elapsed, publishes, acquires, mut marked) = terminal(size, &corpus, search);
    marked.sort();
    let (reference_rate, rate) = (mb_per_s(bytes, reference), mb_per_s(bytes, elapsed));
    let ratio = rate / reference_rate;
    let (publish_count, publish) = stats(publishes);
    let (acquire_count, acquire) = stats(acquires);

    let standard = (cols, rows) == (120, 40);
    let publish_budget = Duration::from_millis(1);
    let acquire_budget = Duration::from_micros(20);

    println!("machine: {model}");
    println!("build: {build}");
    println!(
        "grid: {cols}x{rows}, scrollback {SCROLLBACK}, corpus {} MB x {ROUNDS} rounds, chunk {} KB",
        corpus.len() >> 20,
        CHUNK >> 10
    );
    match search {
        Some(pattern) => println!(
            "search: {pattern:?}, marked cells per acquired frame: median {}, max {} of {}",
            marked.get(marked.len() / 2).copied().unwrap_or_default(),
            marked.last().copied().unwrap_or_default(),
            usize::from(cols) * usize::from(rows)
        ),
        None => println!("search: off"),
    }
    println!();
    println!("| measurement | value |");
    println!("| --- | --- |");
    println!("| upstream Term only | {reference_rate:.1} MB/s |");
    println!("| Terminal parse + publish | {rate:.1} MB/s ({:.1}% of upstream) |", ratio * 100.0);
    println!(
        "| publish ({publish_count} samples) | p50 {:?}, p95 {:?}, p99 {:?} |",
        publish[0], publish[1], publish[2]
    );
    println!(
        "| acquire every 16 ms ({acquire_count} samples) | p50 {:?}, p95 {:?}, p99 {:?} |",
        acquire[0], acquire[1], acquire[2]
    );
    println!();

    let budgets = [
        (
            format!("throughput >= 70% of upstream at 120x40: {:.1}%", ratio * 100.0),
            !standard || ratio >= 0.70,
            standard,
        ),
        (
            format!("publish p99 <= {publish_budget:?}: {:?}", publish[2]),
            publish[2] <= publish_budget,
            true,
        ),
        (
            format!("acquire p99 <= {acquire_budget:?}: {:?}", acquire[2]),
            acquire[2] <= acquire_budget,
            true,
        ),
    ];
    println!("| budget | result |");
    println!("| --- | --- |");
    for (name, pass, gated) in &budgets {
        let result = match (gated, pass) {
            (false, _) => "not gated at this size",
            (true, true) => "pass",
            (true, false) => "FAIL",
        };
        println!("| {name} | {result} |");
    }
    if !release {
        println!();
        println!("debug build: not a gate run, budgets are only checked in release builds");
    }
    if release && budgets.iter().all(|(_, pass, _)| *pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
