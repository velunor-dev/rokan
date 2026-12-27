//! Desktop performance probes. Frame time pairs the latest draw with its
//! window's present and ends at submission, before display. Keystroke latency starts at
//! Terminal::text, bypassing system input, and requires the echo in a newer generation at the
//! original cursor cell.
//!
//! Keep idle waits timer-driven so tracing and frame requests do not skew wakeups. Profiling
//! still has some overhead. Blink CPU is meaningful only with an active window. Hosts scrolling
//! must position even visible rows to avoid page jumps.
//!
//! shortcut: a present call that returns without a drawable is still counted, add a success signal
//! if the numbers look too good
//!
//! Spinner, transitions and pins-live count presents from the foreground journal, which also records
//! presents without a draw (a scene presented again); the paired frames still give frame timing.
//! Pins-live does not hide the main window; its counts show whether the main window drew.
//! Transitions time each switch to the terminal page from the call to its first presented frame.
//!
//! Windows has no wakeup counters; footprint is the private commit.
//! Wall-clock marks so an outside sampler can cut its timeline at the measured windows.

use crate::bridge::Store;
use crate::shell::Shell;
use crate::terminal::view::TerminalView;
use futures::channel::oneshot;
use futures::future::{Either, select};
use gpui_kit::{App, AsyncWindowContext, Entity, FrameEvent, FrameTimingCollector, Window, WindowId, px, set_trace_enabled, size};
use rokan_app::app::App as Core;
use rokan_app::app::AppPage;
use std::collections::HashMap;
use std::fmt;
use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

const MIB: f64 = 1048576.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PerfMode {
    Idle,
    IdleHidden,
    PinsLive,
    LiveIdle,
    LiveHidden,
    MonitorLive,
    ProcessesLive,
    ContainersLogs,
    ManageIdle,
    ManageHidden,
    ManageFollow,
    Transitions,
    Spinner,
    TerminalGrid,
    TerminalFull,
    Keystroke,
    TerminalIdle,
    HostsScroll,
    TransfersLive,
    FilesScroll,
    ForwardsLive,
}

const MODES: [(&str, PerfMode); 21] = [
    ("idle", PerfMode::Idle),
    ("pins-live", PerfMode::PinsLive),
    ("idle-hidden", PerfMode::IdleHidden),
    ("live-idle", PerfMode::LiveIdle),
    ("live-hidden", PerfMode::LiveHidden),
    ("monitor-live", PerfMode::MonitorLive),
    ("processes-live", PerfMode::ProcessesLive),
    ("containers-logs", PerfMode::ContainersLogs),
    ("manage-idle", PerfMode::ManageIdle),
    ("manage-hidden", PerfMode::ManageHidden),
    ("manage-follow", PerfMode::ManageFollow),
    ("transitions", PerfMode::Transitions),
    ("spinner", PerfMode::Spinner),
    ("terminal-grid", PerfMode::TerminalGrid),
    ("terminal-full", PerfMode::TerminalFull),
    ("keystroke", PerfMode::Keystroke),
    ("terminal-idle", PerfMode::TerminalIdle),
    ("hosts-scroll", PerfMode::HostsScroll),
    ("transfers-live", PerfMode::TransfersLive),
    ("files-scroll", PerfMode::FilesScroll),
    ("forwards-live", PerfMode::ForwardsLive),
];

impl PerfMode {
    pub fn parse(name: &str) -> Option<PerfMode> {
        MODES.iter().find(|(known, _)| *known == name).map(|(_, mode)| *mode)
    }

    pub fn name(self) -> &'static str {
        MODES.iter().find(|(_, mode)| *mode == self).map_or("", |(name, _)| name)
    }
}

#[derive(Debug, PartialEq)]
pub struct Percentiles {
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

pub fn percentiles(samples: &[f64]) -> Option<Percentiles> {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = |percent: usize| sorted[(sorted.len() * percent).div_ceil(100) - 1];
    (!sorted.is_empty()).then(|| Percentiles {
        p50: rank(50),
        p95: rank(95),
        p99: rank(99),
        max: rank(100),
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub window: WindowId,
    pub start: Instant,
    pub drawn: Instant,
    pub end: Instant,
    pub refresh: Option<Duration>,
}

pub fn pair(events: &[FrameEvent]) -> Vec<Frame> {
    let mut drawn = HashMap::new();
    let mut frames = Vec::new();
    for event in events {
        match event {
            FrameEvent::Draw(draw) => {
                drawn.insert(draw.window_id, draw);
            }
            FrameEvent::Present(present) => frames.extend(drawn.remove(&present.window_id).map(|draw| Frame {
                window: present.window_id,
                start: draw.draw_start,
                drawn: draw.draw_end,
                end: present.present_end,
                refresh: draw.refresh_interval,
            })),
        }
    }
    frames
}

pub fn presented_since(events: &[FrameEvent], since: Instant) -> Option<Instant> {
    pair(events).iter().rev().find(|frame| frame.start >= since).map(|frame| frame.end)
}

pub fn over_and_long(times: &[f64], intervals: &[f64], refresh: Option<f64>) -> Option<(usize, usize)> {
    let above = |values: &[f64], limit: f64| values.iter().filter(|value| **value > limit).count();
    refresh.map(|refresh| (above(times, refresh), above(intervals, refresh * 1.5)))
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn timing(frames: &[Frame]) -> Outcome<String> {
    let times: Vec<f64> = frames.iter().map(|frame| ms(frame.end - frame.start)).collect();
    let intervals: Vec<f64> = frames.windows(2).map(|pair| ms(pair[1].end - pair[0].end)).collect();
    let draws: Vec<f64> = frames.iter().map(|frame| ms(frame.drawn - frame.start)).collect();
    let (Some(time), Some(interval), Some(draw)) = (percentiles(&times), percentiles(&intervals), percentiles(&draws)) else {
        return Err(format!("{} frames, too few to time", frames.len()));
    };
    let refresh = frames.iter().rev().find_map(|frame| frame.refresh).map(ms);
    let known = |value: Option<String>| value.unwrap_or("unknown".into());
    let counts = over_and_long(&times, &intervals, refresh);
    Ok(format!(
        "p50={:.2} p95={:.2} p99={:.2} max={:.2} over={} interval_p99={:.2} long={} refresh={} draw_p50={:.2} draw_p99={:.2}",
        time.p50,
        time.p95,
        time.p99,
        time.max,
        known(counts.map(|(over, _)| over.to_string())),
        interval.p99,
        known(counts.map(|(_, long)| long.to_string())),
        known(refresh.map(|refresh| format!("{refresh:.2}"))),
        draw.p50,
        draw.p99
    ))
}

fn trace() -> FrameTimingCollector {
    set_trace_enabled(true);
    FrameTimingCollector::new()
}

fn events(mut collector: FrameTimingCollector) -> Vec<FrameEvent> {
    let events = collector.collect_unseen();
    set_trace_enabled(false);
    events
}

fn traced(collector: FrameTimingCollector) -> Vec<Frame> {
    pair(&events(collector))
}

fn counted(mut journal: gpui_kit::profiler::journal::ForegroundJournalCollector) -> String {
    use gpui_kit::profiler::journal::{ForegroundEvent as Work, ForegroundJournalEntry as Entry, IntervalBoundary as Boundary};
    let (mut drawn, mut alone) = (0, 0);
    for entry in journal.collect_unseen().entries {
        match entry {
            Entry::Boundary(Boundary::Presented(_)) => drawn += 1,
            Entry::Event(Work::Present(_)) => alone += 1,
            _ => {}
        }
    }
    format!("drawn={drawn} presented_alone={alone}")
}

struct Usage {
    at: Instant,
    cpu: f64,
    idle_wakeups: u64,
    interrupt_wakeups: u64,
    footprint: u64,
}

#[cfg(target_os = "macos")]
fn usage() -> Outcome<Usage> {
    let mut times: libc::rusage = unsafe { std::mem::zeroed() };
    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    let failed = unsafe {
        libc::getrusage(libc::RUSAGE_SELF, &mut times) != 0 || libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V2, (&raw mut info).cast()) != 0
    };
    if failed {
        return Err("reading the process's resource usage failed".into());
    }
    let seconds = |time: libc::timeval| time.tv_sec as f64 + f64::from(time.tv_usec) / 1e6;
    Ok(Usage {
        at: Instant::now(),
        cpu: seconds(times.ru_utime) + seconds(times.ru_stime),
        idle_wakeups: info.ri_pkg_idle_wkups,
        interrupt_wakeups: info.ri_interrupt_wkups,
        footprint: info.ri_phys_footprint,
    })
}

/// The memory counted is what only this process holds, as on the other systems.
#[cfg(target_os = "linux")]
fn usage() -> Outcome<Usage> {
    let mut times: libc::rusage = unsafe { std::mem::zeroed() };
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let private: Vec<u64> = ["Private_Clean:", "Private_Dirty:"]
        .iter()
        .filter_map(|name| {
            rollup
                .lines()
                .find_map(|line| line.strip_prefix(name))?
                .trim()
                .strip_suffix(" kB")?
                .parse()
                .ok()
        })
        .collect();
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut times) } != 0 || private.len() != 2 {
        return Err("reading the process's resource usage failed".into());
    }
    let seconds = |time: libc::timeval| time.tv_sec as f64 + time.tv_usec as f64 / 1e6;
    Ok(Usage {
        at: Instant::now(),
        cpu: seconds(times.ru_utime) + seconds(times.ru_stime),
        idle_wakeups: 0,
        interrupt_wakeups: 0,
        footprint: private.iter().sum::<u64>() * 1024,
    })
}

#[cfg(windows)]
fn usage() -> Outcome<Usage> {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    if unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(), size) } == 0 {
        return Err("reading the process's memory counters failed".into());
    }
    Ok(Usage {
        at: Instant::now(),
        cpu: crate::process_times().1 as f64 / 1e7,
        idle_wakeups: 0,
        interrupt_wakeups: 0,
        footprint: counters.PrivateUsage as u64,
    })
}

fn mark(label: &str) {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    println!("MARK {label} {ms}");
}

struct Load {
    seconds: f64,
    cpu: f64,
    idle_wakeups: f64,
    interrupt_wakeups: f64,
}

impl Load {
    fn between(from: &Usage, to: &Usage) -> Load {
        let seconds = (to.at - from.at).as_secs_f64();
        Load {
            seconds,
            cpu: (to.cpu - from.cpu) / seconds * 100.0,
            idle_wakeups: (to.idle_wakeups - from.idle_wakeups) as f64 / seconds,
            interrupt_wakeups: (to.interrupt_wakeups - from.interrupt_wakeups) as f64 / seconds,
        }
    }
}

impl fmt::Display for Load {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "cpu={:.2} idle_wkups={:.1} intr_wkups={:.1}",
            self.cpu, self.idle_wakeups, self.interrupt_wakeups
        )
    }
}

type Outcome<T = ()> = Result<T, String>;

struct Probe {
    store: Entity<Store>,
    shell: Entity<Shell>,
    core: Arc<Core>,
    cx: AsyncWindowContext,
}

pub fn start(mode: PerfMode, screen: &'static str, store: Entity<Store>, shell: Entity<Shell>, window: &mut Window, cx: &mut App) {
    let core = store.read(cx).core().clone();
    window
        .spawn(cx, async move |cx| {
            let mut probe = Probe {
                store: store.clone(),
                shell,
                core,
                cx: cx.clone(),
            };
            let outcome = if screen == "shell" {
                probe.run(mode).await
            } else {
                Err(format!("the first screen is {screen}, not the shell"))
            };
            if let Err(reason) = outcome.and_then(|()| probe.on(|_, cx| crate::quit(&store, cx))) {
                eprintln!("FAIL: {reason}");
                probe.core.shutdown();
                std::process::exit(1);
            }
        })
        .detach();
}

fn hide_idle(w: &mut Window, cx: &mut App) {
    crate::shell::hide(w, cx);
    #[cfg(all(target_os = "macos", not(test)))]
    cx.hide();
    // Hiding the app does nothing on Linux.
    #[cfg(all(target_os = "linux", not(test)))]
    w.minimize_window();
}

fn idle_hidden(w: &Window, store: &Store) -> bool {
    #[cfg(windows)]
    if !crate::os::tray::hidden(w) {
        return false;
    }
    !w.visibility().is_visible() && !store.visible
}

impl Probe {
    fn on<R>(&mut self, update: impl FnOnce(&mut Window, &mut App) -> R) -> Outcome<R> {
        self.cx.update(update).map_err(|error| format!("{error:#}"))
    }

    async fn sleep(&self, seconds: f64) {
        self.cx.background_executor().timer(Duration::from_secs_f64(seconds)).await;
    }

    async fn frame(&mut self) -> Outcome {
        let (done, tick) = oneshot::channel();
        self.on(|window, _| {
            window.on_next_frame(move |_, _| {
                let _ = done.send(());
            })
        })?;
        let late = pin!(self.cx.background_executor().timer(Duration::from_secs(2)));
        match select(tick, late).await {
            Either::Left((Ok(()), _)) => Ok(()),
            Either::Left((Err(_), _)) => Err("the window closed".into()),
            Either::Right(_) => Err("no frame for two seconds".into()),
        }
    }

    async fn until(&mut self, what: &str, seconds: f64, mut done: impl FnMut(&mut Window, &mut App) -> bool) -> Outcome {
        let deadline = Instant::now() + Duration::from_secs_f64(seconds);
        while !self.on(&mut done)? {
            if Instant::now() > deadline {
                return Err(format!("timed out waiting for {what}"));
            }
            self.sleep(0.01).await;
        }
        Ok(())
    }

    async fn measure(&self, seconds: f64) -> Outcome<Load> {
        let before = usage()?;
        mark("begin");
        self.sleep(seconds).await;
        mark("end");
        Ok(Load::between(&before, &usage()?))
    }

    fn view<R>(&mut self, view: &Entity<TerminalView>, read: impl FnOnce(&TerminalView) -> R) -> Outcome<R> {
        self.on(|_, cx| read(view.read(cx)))
    }

    async fn open_terminal(&mut self) -> Outcome<(String, Entity<TerminalView>)> {
        let session = self.core.sessions().open_local();
        let (shell, id) = (self.shell.clone(), session.clone());
        let shown = move |cx: &App| shell.read(cx).terminal().filter(|view| view.read(cx).session() == id).cloned();
        let drawn = shown.clone();
        self.until("the terminal's first frame", 5.0, move |_, cx| {
            drawn(cx).is_some_and(|view| view.read(cx).drawn_generation() > 0)
        })
        .await?;
        let view = self.on(move |_, cx| shown(cx))?.ok_or("the terminal went away")?;
        Ok((session, view))
    }

    async fn run(&mut self, mode: PerfMode) -> Outcome {
        match mode {
            PerfMode::Idle => {
                self.sleep(10.0).await;
                println!("PERF footprint mib={:.1}", usage()?.footprint as f64 / MIB);
                println!("PERF idle {}", self.measure(60.0).await?);
            }
            PerfMode::PinsLive => {
                let store = self.store.clone();
                self.until("pin catalog", 10., move |_, cx| {
                    !store.read(cx).hosts().loading && store.read(cx).hosts().total > 0
                })
                .await?;
                crate::shot::seed_pins(&self.core, 2).await.map_err(|e| e.to_string())?;
                let store = self.store.clone();
                self.until("pin readings", 15., move |_, cx| crate::tray::readings(store.read(cx), cx, 2))
                    .await?;
                let (before, journal) = (crate::tray::draws(), self.on(|_, cx| cx.foreground_journal().collector())?);
                let load = self.measure(30.).await?;
                println!("PERF pins-live {load} redraws={} {}", crate::tray::draws() - before, counted(journal));
            }
            PerfMode::IdleHidden => {
                self.on(hide_idle)?;
                self.sleep(10.0).await;
                let store = self.store.clone();
                if !self.on(|w, cx| idle_hidden(w, store.read(cx)))? {
                    return Err("idle-hidden requires a hidden window".into());
                }
                println!("PERF idle-hidden {}", self.measure(60.0).await?);
            }
            PerfMode::LiveIdle | PerfMode::LiveHidden | PerfMode::MonitorLive | PerfMode::ProcessesLive | PerfMode::TransfersLive => {
                if mode == PerfMode::ProcessesLive {
                    let id = crate::processes::shot::setup(&self.core).await?;
                    let shell = self.shell.clone();
                    let store = self.store.clone();
                    self.on(|w, cx| crate::processes::shot::show(&shell, w, cx))?;
                    self.until("process readings", 10., move |_, cx| crate::processes::shot::ready(store.read(cx), &id, cx))
                        .await?;
                } else {
                    if !self.core.mock_overview().await {
                        return Err("mock overview failed".into());
                    }
                    let store = self.store.clone();
                    self.until("overview sessions", 8., move |_, cx| !store.read(cx).sessions().tabs.is_empty())
                        .await?;
                    let shell = self.shell.clone();
                    let page = if mode == PerfMode::TransfersLive {
                        let store = self.store.clone();
                        self.until("two running transfers", 8., move |_, cx| {
                            store.read(cx).features.transfers.read(cx).header.running == 2
                        })
                        .await?;
                        AppPage::Transfers
                    } else if mode == PerfMode::MonitorLive {
                        AppPage::Terminal
                    } else {
                        AppPage::Overview
                    };
                    self.on(|w, cx| shell.update(cx, |s, cx| s.show(Some(page), w, cx)))?;
                    if mode == PerfMode::MonitorLive {
                        let store = self.store.clone();
                        self.until("monitor readings", 10., move |_, cx| store.read(cx).features.monitor.read(cx).points.len() > 1)
                            .await?;
                    }
                    if mode == PerfMode::LiveHidden {
                        self.on(|w, _| w.minimize_window())?;
                    }
                }
                self.sleep(10.).await;
                let collector = trace();
                let load = self.measure(30.).await?;
                let frames = traced(collector);
                println!("PERF {} {load} frames={}", mode.name(), frames.len());
            }
            PerfMode::ManageIdle | PerfMode::ManageHidden | PerfMode::ManageFollow => {
                use crate::shot::ShotPage;
                let shell = self.shell.clone();
                let store = self.store.clone();
                let follow = mode == PerfMode::ManageFollow;
                self.on(|w, cx| crate::manage::shot::setup(if follow { ShotPage::ManageLogs } else { ShotPage::Manage }, &shell, w, cx))?;
                self.until("management lists", 12., move |_, cx| {
                    let s = store.read(cx).features.manage.read(cx);
                    if !crate::manage::shot::ready(s) {
                        return false;
                    }
                    if follow && !s.snapshot.following {
                        s.model.set_following(true);
                        return false;
                    }
                    true
                })
                .await?;
                if mode == PerfMode::ManageHidden {
                    self.on(|w, _| w.minimize_window())?;
                }
                self.sleep(10.).await;
                let collector = trace();
                let load = self.measure(30.).await?;
                println!("PERF {} {load} frames={}", mode.name(), traced(collector).len());
            }
            PerfMode::ContainersLogs => {
                let shell = self.shell.clone();
                let store = self.store.clone();
                if !self.on(|w, cx| crate::containers::shot::setup(crate::shot::ShotPage::ContainerLogs, &shell, w, cx))? {
                    return Err("missing mock Docker host".into());
                }
                self.until("container logs", 8., move |_, cx| crate::containers::shot::logs_ready(store.read(cx), cx))
                    .await?;
                self.sleep(10.).await;
                let collector = trace();
                let load = self.measure(30.).await?;
                println!("PERF containers-logs {load} frames={}", traced(collector).len());
            }
            PerfMode::ForwardsLive => {
                let shell = self.shell.clone();
                self.on(|w, cx| shell.update(cx, |s, cx| s.show(Some(AppPage::Forwards), w, cx)))?;
                let traffic = crate::forwards::shot::traffic(self.core.clone(), 40, None, &self.cx);
                let measure = async {
                    self.sleep(10.).await;
                    let collector = trace();
                    let load = self.measure(30.).await?;
                    let frames = traced(collector);
                    println!("PERF forwards-live {load} frames={}", frames.len());
                    Ok(())
                };
                futures::try_join!(traffic, measure)?;
            }
            PerfMode::Transitions => {
                self.open_terminal().await?;
                let (shell, before, collector) = (self.shell.clone(), usage()?, trace());
                let journal = self.on(|_, cx| cx.foreground_journal().collector())?;
                let mut shown = Vec::new();
                for turn in 0..20 {
                    let page = if turn % 2 == 0 { AppPage::Overview } else { AppPage::Terminal };
                    let at = Instant::now();
                    self.on(|window, cx| shell.update(cx, |shell, cx| shell.show(Some(page), window, cx)))?;
                    if page == AppPage::Terminal {
                        shown.push(at);
                    }
                    self.sleep(0.5).await;
                }
                let cpu = Load::between(&before, &usage()?).cpu;
                let events = events(collector);
                let frames = pair(&events);
                let show: Vec<f64> = shown
                    .iter()
                    .filter_map(|&at| frames.iter().find(|frame| frame.start >= at).map(|frame| ms(frame.end - at)))
                    .collect();
                let show = percentiles(&show).ok_or("no terminal frames")?;
                println!(
                    "PERF transitions cpu={cpu:.2} {} show_p50={:.2} show_max={:.2} {}",
                    counted(journal),
                    show.p50,
                    show.max,
                    timing(&frames)?
                );
            }
            PerfMode::Spinner => {
                let (shell, before) = (self.shell.clone(), usage()?);
                self.on(|_, cx| shell.update(cx, |shell, cx| shell.spin(true, cx)))?;
                let (collector, journal) = (trace(), self.on(|_, cx| cx.foreground_journal().collector())?);
                self.sleep(10.).await;
                println!(
                    "PERF spinner cpu={:.2} frames={} {}",
                    Load::between(&before, &usage()?).cpu,
                    traced(collector).len(),
                    counted(journal)
                );
            }
            PerfMode::TerminalGrid | PerfMode::TerminalFull => self.flood(mode).await?,
            PerfMode::Keystroke => self.keystroke().await?,
            PerfMode::TerminalIdle => {
                let (session, _) = self.open_terminal().await?;
                let fed = self.core.mock_feed(session.clone(), b"\x1b[2 q".into());
                self.sleep(10.0).await;
                let steady = self.measure(60.0).await?;
                if !(fed && self.core.mock_feed(session, b"\x1b[1 q".into())) {
                    return Err("the session took no input".into());
                }
                self.sleep(2.0).await;
                let (before, mut active) = (usage()?, true);
                mark("blink-begin");
                for _ in 0..60 {
                    active &= self.on(|window, _| window.is_window_active())?;
                    self.sleep(1.0).await;
                }
                mark("blink-end");
                let blinking = Load::between(&before, &usage()?);
                println!("PERF terminal-idle {steady} blink_cpu={:.2} active={}", blinking.cpu, u8::from(active));
            }
            PerfMode::FilesScroll => self.files_scroll().await?,
            PerfMode::HostsScroll => self.hosts_scroll().await?,
        }
        Ok(())
    }

    async fn fit(&mut self, view: &Entity<TerminalView>, cols: u16, rows: u16) -> Outcome {
        let mut grid = (0, 0);
        for _ in 0..=10 {
            let (now, cell, pad) = self.view(view, |view| (view.grid(), view.cell(), view.pad()))?;
            grid = now;
            if grid == (cols, rows) {
                return Ok(());
            }
            let bounds = self.view(view, |v| v.bounds())?.ok_or("terminal has no bounds")?;
            let viewport = self.on(|w, _| w.viewport_size())?;
            let wanted = size(
                viewport.width - bounds.size.width + px(f32::from(cols) * cell.width + 2.0 * pad + 1.0),
                viewport.height - bounds.size.height + px(f32::from(rows) * cell.height + 2.0 * pad + 1.0),
            );
            self.on(|window, _| window.resize(wanted))?;
            self.sleep(0.2).await;
        }
        Err(format!("the grid is {}x{}, not {cols}x{rows}", grid.0, grid.1))
    }

    async fn fullscreen(&mut self) -> Outcome {
        self.on(|window, _| window.toggle_fullscreen())?;
        let (deadline, mut last, mut since) = (Instant::now() + Duration::from_secs(15), None, Instant::now());
        loop {
            self.sleep(0.1).await;
            let (full, viewport) = self.on(|window, _| (window.is_fullscreen(), window.viewport_size()))?;
            if last != Some(viewport) {
                (last, since) = (Some(viewport), Instant::now());
            }
            if full && since.elapsed() >= Duration::from_secs(1) {
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err("timed out waiting for full screen".into());
            }
        }
    }

    async fn flood(&mut self, mode: PerfMode) -> Outcome {
        self.core.settings().set_scrollback(10000).await.map_err(|error| error.to_string())?;
        let (session, view) = self.open_terminal().await?;
        if mode == PerfMode::TerminalGrid {
            self.fit(&view, 120, 40).await?;
        } else {
            self.fullscreen().await?;
        }
        if !self.core.mock_flood(session, 0) {
            return Err("the session took no flood".into());
        }
        self.sleep(2.0).await;
        let (before, fed, generations) = (usage()?, self.core.mock_flooded(), self.view(&view, TerminalView::generation_draws)?);
        let collector = trace();
        mark("begin");
        self.sleep(10.0).await;
        mark("end");
        let (after, flooded) = (usage()?, self.core.mock_flooded());
        let frames = traced(collector);
        let load = Load::between(&before, &after);
        let fed = (flooded - fed) as f64 / MIB / load.seconds;
        let (new, grid) = self.view(&view, |view| (view.generation_draws() - generations, view.grid()))?;
        if new == 0 || fed == 0.0 {
            return Err(format!("{} frames, {new} new generations, {fed:.1} MiB/s fed", frames.len()));
        }
        println!(
            "PERF {} frames={} new_gen={new} elapsed={:.2} {} cols={} rows={} fed={fed:.1} cpu={:.1}",
            mode.name(),
            frames.len(),
            load.seconds,
            timing(&frames)?,
            grid.0,
            grid.1,
            load.cpu
        );
        if mode == PerfMode::TerminalGrid && grid != (120, 40) {
            return Err(format!("the grid is {}x{}, not 120x40", grid.0, grid.1));
        }
        Ok(())
    }

    async fn shown(
        &mut self,
        collector: &mut FrameTimingCollector,
        view: &Entity<TerminalView>,
        since: Instant,
        done: impl Fn(&TerminalView) -> bool,
    ) -> Outcome<Instant> {
        let mut events = Vec::new();
        loop {
            self.frame().await?;
            events.extend(collector.collect_unseen());
            if let (true, Some(presented)) = (self.view(view, &done)?, presented_since(&events, since)) {
                return Ok(presented);
            }
            if since.elapsed() > Duration::from_secs(2) {
                return Err("timed out waiting for the terminal to show the input".into());
            }
        }
    }

    async fn keystroke(&mut self) -> Outcome {
        let (session, view) = self.open_terminal().await?;
        let terminal = self.core.sessions().terminal(&session).ok_or("the session has no terminal")?;
        let mut collector = trace();
        let mut samples = Vec::new();
        for letter in ('a'..='z').cycle().take(200) {
            let slot = Instant::now() + Duration::from_millis(50);
            let state = |view: &TerminalView| (view.grid(), view.cursor_cell(), view.drawn_generation());
            let ((cols, rows), (col, row), generation) = self.view(&view, state)?;
            if col + 1 >= cols {
                let sent = Instant::now();
                terminal.text("\r");
                let home = move |view: &TerminalView| view.drawn_generation() > generation && view.cursor_cell().0 == 0;
                self.shown(&mut collector, &view, sent, home).await?;
                let (generation, sent) = (self.view(&view, TerminalView::drawn_generation)?, Instant::now());
                terminal.text("\n");
                let below = move |view: &TerminalView| view.drawn_generation() > generation && view.cursor_cell().1 == (row + 1).min(rows - 1);
                self.shown(&mut collector, &view, sent, below).await?;
            }
            let (_, (col, row), generation) = self.view(&view, state)?;
            if self.view(&view, |view| view.char_at(col, row))? == Some(letter) {
                return Err(format!("the cursor cell already shows {letter}"));
            }
            let sent = Instant::now();
            terminal.text(letter.encode_utf8(&mut [0; 4]));
            let echoed = move |view: &TerminalView| view.drawn_generation() > generation && view.char_at(col, row) == Some(letter);
            let presented = self.shown(&mut collector, &view, sent, echoed).await?;
            samples.push(ms(presented - sent));
            self.cx.background_executor().timer(slot.saturating_duration_since(Instant::now())).await;
        }
        drop(traced(collector));
        let commit = percentiles(&samples).ok_or("no samples")?;
        println!(
            "PERF keystroke samples={} commit_p50={:.2} commit_p99={:.2}",
            samples.len(),
            commit.p50,
            commit.p99
        );
        Ok(())
    }

    async fn hosts_scroll(&mut self) -> Outcome {
        self.on(|window, _| window.resize(crate::frame::outer_size(1440., 900.)))?;
        let store = self.store.clone();
        let shell = self.shell.clone();
        self.until("the host list", 30.0, move |_, cx| {
            let hosts = store.read(cx).hosts();
            hosts.total > 0 && !hosts.loading && !shell.read(cx).hosts().read(cx).rendered().is_empty()
        })
        .await?;
        self.sleep(2.0).await;
        let (store, shell) = (self.store.clone(), self.shell.clone());
        let hosts = self.on(|_, cx| shell.read(cx).hosts().clone())?;
        let (shown, count) = self.on(|_, cx| (store.read(cx).hosts().shown, store.read(cx).hosts().display_count))?;
        let id = |index: u32| self.core.hosts().rows(index, 1).rows.pop().map(|row| row.id);
        let last = id(shown.saturating_sub(1)).ok_or("no last host")?;
        let ends = |cx: &App| {
            let rendered = hosts.read(cx).rendered();
            (rendered.first().cloned(), rendered.last().cloned())
        };
        let head = self.on(|_, cx| ends(cx).0)?.ok_or("the host list shows no row")?;
        let result = self
            .scroll_list(
                count,
                |cx| {
                    let (first, end) = ends(cx);
                    (first.as_ref() == Some(&head), end.as_ref() == Some(&last))
                },
                |row, cx| crate::overview::HostsView::scroll_to(&hosts, row, cx),
            )
            .await?;
        let blocks = self.on(|_, cx| hosts.read(cx).fetched().len())?;
        println!("PERF hosts-scroll {result} rows={shown} blocks={blocks}");
        Ok(())
    }
    async fn seed_files(core: &Core, count: u32) -> Outcome {
        use rokan_app::{backend::mock::MockEntry, sessions::SessionTarget};
        if !core.mock_overview().await {
            return Err("mock overview failed".into());
        }
        let state = core.sessions().state();
        let session = state.sessions.first().ok_or("missing session")?;
        let SessionTarget::Ssh { connection, .. } = &session.target else {
            return Err("expected SSH".into());
        };
        let dir = "/root/big";
        core.sessions().focus(session.id.clone());
        if !core.mock_put(connection.clone(), dir.into(), MockEntry::Folder) {
            return Err("mock directory failed".into());
        }
        for i in 0..count {
            if !core.mock_put(
                connection.clone(),
                format!("{dir}/{i:04}.txt"),
                MockEntry::File {
                    size: i.into(),
                    modified: 1,
                    mode: 0o644,
                },
            ) {
                return Err("mock file failed".into());
            }
        }
        core.files().go(session.id.clone(), dir.into()).await.map_err(|e| e.to_string())?;
        Ok(())
    }

    fn scroll_file(files: &Entity<crate::files::store::FilesStore>, row: u32, cx: &mut App) {
        files.read(cx).scroll.scroll_to_item_strict(row as usize, gpui_kit::ScrollStrategy::Top);
        cx.notify(files.entity_id());
    }

    async fn files_scroll(&mut self) -> Outcome {
        const COUNT: u32 = 5000;
        Self::seed_files(&self.core, COUNT).await?;
        let (store, shell) = (self.store.clone(), self.shell.clone());
        let files = self.on(|w, cx| {
            w.resize(crate::frame::outer_size(1440., 900.));
            shell.update(cx, |s, cx| s.show(Some(AppPage::Terminal), w, cx));
            store.read(cx).features.files.clone()
        })?;
        self.until("the file list", 30., |_, cx| {
            let f = files.read(cx);
            f.browser.snapshot.shown == COUNT && !f.rendered.take().is_empty()
        })
        .await?;
        self.sleep(2.).await;
        let result = self
            .scroll_list(
                COUNT,
                |cx| {
                    let f = files.read(cx);
                    let visible = f.rendered.take();
                    let ends = (visible.contains(&0), visible.end == COUNT as usize);
                    f.rendered.set(visible);
                    ends
                },
                |row, cx| Self::scroll_file(&files, row, cx),
            )
            .await?;
        println!("PERF files-scroll {result} rows={COUNT}");
        Ok(())
    }
    async fn scroll_list(&mut self, count: u32, ends: impl Fn(&App) -> (bool, bool), scroll: impl Fn(u32, &mut App)) -> Outcome<String> {
        let (collector, start) = (trace(), Instant::now());
        mark("begin");
        let (mut bottom, mut turned, mut done) = (false, false, false);
        let top = loop {
            self.frame().await?;
            let elapsed = start.elapsed().as_secs_f64();
            let (first, end) = self.on(|_, cx| ends(cx))?;
            bottom |= end;
            if done {
                break bottom && first;
            }
            done = elapsed >= 20.0;
            let end = f64::from(count.saturating_sub(1));
            let row = if done {
                0.0
            } else if elapsed >= 10.0 && !turned {
                turned = true;
                end
            } else {
                end * if elapsed < 10.0 { elapsed / 10.0 } else { 2.0 - elapsed / 10.0 }
            };
            self.on(|_, cx| scroll(row.round() as u32, cx))?;
        };
        mark("end");
        let (frames, elapsed) = (traced(collector), start.elapsed().as_secs_f64());
        let result = format!(
            "frames={} {} bottom={} top={} elapsed={elapsed:.2}",
            frames.len(),
            timing(&frames)?,
            u8::from(bottom),
            u8::from(top)
        );
        if bottom && top {
            Ok(result)
        } else {
            Err("the scroll did not reach both ends".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{DrawPhases, FrameTiming, PresentTiming};

    #[gpui_kit::test]
    fn idle_hidden_uses_tray_hide(cx: &mut gpui_kit::TestAppContext) {
        use crate::shell::tests::{open, shutdown};
        let (store, shell, cx) = open(cx, rokan_app::backend::mock::MockScenario::Showcase);
        cx.update(|w, cx| {
            use gpui_kit::AppContext as _;
            assert!(crate::sheet::present(cx.new(|_| gpui_kit::Empty).into(), w, cx));
            assert!(!idle_hidden(w, store.read(cx)));
            hide_idle(w, cx);
            assert!(shell.read(cx).sheet.is_none());
        });
        #[cfg(not(windows))]
        {
            cx.simulate_visibility_change(gpui_kit::WindowVisibility::Hidden);
            cx.update(|w, cx| assert!(idle_hidden(w, store.read(cx))));
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn files_scroll_reaches_both_ends(cx: &mut gpui_kit::TestAppContext) {
        use crate::{
            bridge::{draw, wait_until},
            shell::tests::{open, shutdown},
        };
        const COUNT: u32 = 500;
        let (store, shell, cx) = open(cx, rokan_app::backend::mock::MockScenario::Overview);
        let (core, files) = store.read_with(cx, |s, _| (s.core().clone(), s.features.files.clone()));
        futures::executor::block_on(Probe::seed_files(&core, COUNT)).unwrap();
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Terminal), w, cx));
        wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.snapshot.shown == COUNT));
        draw(cx);
        for row in [COUNT - 1, 0] {
            cx.update(|_, cx| Probe::scroll_file(&files, row, cx));
            draw(cx);
            let visible = files.read_with(cx, |f, _| f.rendered.take());
            assert!(visible.contains(&(row as usize)), "{row} outside {visible:?}");
        }
        shutdown(&store, cx)
    }

    #[test]
    fn percentiles_nearest_rank() {
        let samples: Vec<f64> = (1..=100).rev().map(f64::from).collect();
        assert_eq!(
            percentiles(&samples),
            Some(Percentiles {
                p50: 50.0,
                p95: 95.0,
                p99: 99.0,
                max: 100.0
            })
        );
        assert_eq!(percentiles(&[7.0]).unwrap().p99, 7.0);
        assert_eq!(percentiles(&[]), None);
    }

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    fn drawn(base: Instant, window: u64, ms: u64) -> FrameEvent {
        FrameEvent::Draw(FrameTiming {
            window_id: WindowId::from(window),
            dirty_at: None,
            invalidations: 1,
            draw_start: at(base, ms),
            draw_end: at(base, ms + 1),
            refresh_interval: Some(Duration::from_micros(16_667)),
            signal_at: None,
            phases: DrawPhases::default(),
        })
    }

    fn presented(base: Instant, window: u64, ms: u64) -> FrameEvent {
        FrameEvent::Present(PresentTiming {
            window_id: WindowId::from(window),
            present_start: at(base, ms),
            present_end: at(base, ms + 1),
            animation_interval: None,
        })
    }

    #[test]
    fn pairs_draw_with_present() {
        let base = Instant::now();
        let one = [
            drawn(base, 1, 0),
            presented(base, 1, 2),
            drawn(base, 1, 10),
            drawn(base, 1, 20),
            presented(base, 1, 22),
            presented(base, 1, 30),
        ];
        let spans = |events: &[FrameEvent]| pair(events).iter().map(|frame| (frame.start, frame.end)).collect::<Vec<_>>();
        assert_eq!(spans(&one), [(at(base, 0), at(base, 3)), (at(base, 20), at(base, 23))]);
        assert_eq!(pair(&one)[0].refresh, Some(Duration::from_micros(16_667)));
        assert_eq!(pair(&one)[1].drawn, at(base, 21));
        let two = [drawn(base, 1, 0), drawn(base, 2, 1), presented(base, 2, 3), presented(base, 1, 5)];
        assert_eq!(spans(&two), [(at(base, 1), at(base, 4)), (at(base, 0), at(base, 6))]);
        assert_eq!(
            pair(&two).iter().map(|frame| frame.window).collect::<Vec<_>>(),
            [WindowId::from(2), WindowId::from(1)]
        );
    }

    #[test]
    fn presented_since_needs_a_frame_drawn_after() {
        let base = Instant::now();
        let mut events = vec![drawn(base, 1, 0), presented(base, 1, 6)];
        assert_eq!(presented_since(&events, at(base, 5)), None);
        events.push(drawn(base, 1, 10));
        assert_eq!(presented_since(&events, at(base, 5)), None);
        events.push(presented(base, 1, 12));
        assert_eq!(presented_since(&events, at(base, 5)), Some(at(base, 13)));
        assert_eq!(presented_since(&events, at(base, 11)), None);
    }

    #[test]
    fn over_and_long_counts() {
        assert_eq!(over_and_long(&[5.0, 17.0, 20.0], &[16.7, 33.4, 50.0], Some(16.67)), Some((2, 2)));
        assert_eq!(over_and_long(&[5.0, 17.0, 20.0], &[16.7, 33.4, 50.0], None), None);
    }
}
