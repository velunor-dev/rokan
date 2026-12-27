//! Windows and Linux desktop shell with bundled terminal fonts. Interface fonts come from the OS.
//! shortcut: preferred scale starts at 100, revisit when Windows scaling preferences are wired.

extern crate gpui_kit as gpui;
pub mod ai;
pub mod backup;
pub mod bench;
pub mod boot;
pub mod bridge;
pub mod cloud;
pub mod containers;
pub mod costs;
pub mod dock;
pub mod document;
pub mod editor;
pub mod files;
pub mod forwards;
mod frame;
pub mod gallery;
pub mod global_search;
pub mod icons;
pub mod import;
pub mod language_picker;
pub mod latency;
mod launch;
pub mod lock;
mod main_window;
pub mod manage;
pub mod monitor;
#[cfg(any(not(target_os = "macos"), test))]
mod notices;
pub mod os;
pub mod overview;
pub mod plugins;
pub mod probe;
pub mod processes;
mod quit;
pub mod route;
pub mod settings;
pub mod sheet;
pub mod shell;
pub mod shortcuts;
pub mod shot;
pub mod sidebar;
#[cfg(windows)]
mod smoke_real;
#[cfg(any(windows, test))]
mod smoke_terminal;
pub mod status_bar;
pub mod terminal;
pub mod theme;
pub mod titlebar;
pub mod top_bar;
mod topology;
pub mod transfers;
mod tray;
mod tunnels;
pub mod ui;
mod update;
pub mod welcome;

pub mod prompts;

use bridge::Store;
use gpui_kit::Entity;
use probe::PerfMode;
use rokan_app::app::{BootState, SystemInfo};
use rokan_app::backend::mock::MockScenario;
use shell::Shell;
use std::borrow::Cow;
use std::path::PathBuf;
use std::time::Duration;

const FONTS: [&[u8]; 4] = [
    include_bytes!("../../apple/RokanKit/Sources/RokanTerminal/Fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../../apple/RokanKit/Sources/RokanTerminal/Fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../../apple/RokanKit/Sources/RokanTerminal/Fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../../apple/RokanKit/Sources/RokanTerminal/Fonts/JetBrainsMono-BoldItalic.ttf"),
];

const GLYPHS: &str = concat!(
    "abc中文字\r\n",
    "e\u{301}a\u{308}\u{323}x\r\n",
    "👨\u{200d}👩\u{200d}👧 😀\r\n",
    "\x1b[38;2;250;128;0mtrue\x1b[0m \x1b[1mbold\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4munder\x1b[0m \x1b[7minverse\x1b[0m\r\n",
    "a->b=>c!=d===e",
);

#[derive(Debug, PartialEq)]
pub enum Mode {
    Real,
    Mock(MockScenario),
    SmokeReal { cli: Option<PathBuf>, backup_out: Option<PathBuf> },
}

#[derive(PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Args {
    pub mode: Mode,
    pub hidden: bool,
    pub quit: bool,
    pub callback: Option<String>,
    pub lang: Option<String>,
    pub shot: Option<shot::ShotPage>,
    pub smoke: bool,
    pub glyphs: bool,
    pub gallery: bool,
    pub perf: Option<PerfMode>,
}

const HIDDEN: &str = "--hidden";

pub fn parse_args(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut argv = args.collect::<Vec<_>>();
    let hidden = argv.iter().any(|s| s == HIDDEN);
    let quit = argv.iter().any(|s| s == launch::QUIT);
    if quit && argv.len() != 1 {
        return Err("--quit must be the only argument".into());
    }
    let callback = if argv.iter().any(|a| a.starts_with("rokan://")) {
        if argv.len() != 1 {
            return Err("a callback URL must be the only argument".into());
        }
        argv.pop()
    } else {
        None
    };
    let mut args = argv.into_iter();
    let (mut mock, mut smoke, mut glyphs, mut perf) = (None, false, false, None);
    let mut gallery = false;
    let (mut lang, mut shot) = (None, None);
    let (mut real, mut cli, mut backup_out) = (false, None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            HIDDEN | launch::QUIT => {}
            "--mock" => {
                let name = args.next().ok_or("--mock <scenario> is required")?;
                mock = Some(match name.as_str() {
                    "welcome-empty" => MockScenario::Populated { connections: 0, groups: 0 },
                    "one-group" => MockScenario::Populated { connections: 5000, groups: 1 },
                    "root-missing" => MockScenario::RootMissing,
                    "root-missing-recoverable" => MockScenario::RootMissingRecoverable,
                    "locked" => MockScenario::Locked,
                    "password-needed" => MockScenario::PasswordNeeded,
                    "keystore-denied" => MockScenario::KeyStoreDenied,
                    "keystore-unavailable" => MockScenario::KeyStoreUnavailable,
                    "keystore-waiting" => MockScenario::KeyStoreWaiting,
                    "user-themes" => MockScenario::UserThemes,
                    "themes-unreadable" => MockScenario::ThemesUnreadable,
                    "management" => MockScenario::Management,
                    "overview" => MockScenario::Overview,
                    "first-run" => MockScenario::FirstRun,
                    "populated" => MockScenario::Populated { connections: 3, groups: 1 },
                    "large" => MockScenario::Populated {
                        connections: 5000,
                        groups: 200,
                    },
                    "showcase" => MockScenario::Showcase,
                    _ => return Err(format!("unknown --mock scenario: {name}")),
                });
            }
            "--lang" => lang = Some(args.next().filter(|s| !s.starts_with("--")).ok_or("--lang <tag> is required")?),
            "--shot" => {
                let page = args.next().ok_or("--shot <page> is required")?;
                shot = Some(shot::ShotPage::parse(&page).ok_or_else(|| format!("unknown --shot page: {page}"))?);
            }
            "--smoke" => smoke = true,
            "--smoke-real" => real = true,
            "--cli" | "--backup-out" => {
                let value = args
                    .next()
                    .filter(|s| !s.starts_with("--"))
                    .ok_or_else(|| format!("{arg} <path> is required"))?;
                if arg == "--cli" {
                    cli = Some(PathBuf::from(value));
                } else {
                    backup_out = Some(PathBuf::from(value));
                }
            }
            "--gallery" => gallery = true,
            "--glyphs" => glyphs = true,
            "--perf" => {
                let name = args.next().ok_or("--perf <mode> is required")?;
                perf = Some(PerfMode::parse(&name).ok_or(format!("unknown --perf mode: {name}"))?);
            }
            _ => return Err(format!("unknown argument: {arg}")),
        }
    }
    if hidden && (real || shot.is_some() || smoke || perf.is_some() || gallery || glyphs) {
        return Err("--hidden cannot be combined with probes".into());
    }
    if shot.is_some() && (mock.is_none() || smoke || perf.is_some() || gallery || glyphs) {
        return Err("--shot requires --mock without other probes".into());
    }
    let mode = if real {
        if mock.is_some() || smoke || glyphs || gallery || perf.is_some() {
            return Err("--smoke-real cannot be combined with mock modes".into());
        }
        Mode::SmokeReal { cli, backup_out }
    } else {
        if cli.is_some() || backup_out.is_some() {
            return Err("--cli and --backup-out require --smoke-real".into());
        }
        match mock {
            Some(_)
                if matches!(
                    perf,
                    Some(
                        PerfMode::LiveIdle
                            | PerfMode::LiveHidden
                            | PerfMode::TransfersLive
                            | PerfMode::FilesScroll
                            | PerfMode::MonitorLive
                            | PerfMode::ProcessesLive
                    )
                ) =>
            {
                Mode::Mock(MockScenario::Overview)
            }
            Some(_) if matches!(perf, Some(PerfMode::ManageIdle | PerfMode::ManageHidden | PerfMode::ManageFollow)) => Mode::Mock(MockScenario::Management),
            Some(_) if matches!(perf, Some(PerfMode::ContainersLogs | PerfMode::ForwardsLive | PerfMode::PinsLive)) => Mode::Mock(MockScenario::Showcase),
            Some(s) => Mode::Mock(s),
            None if glyphs || gallery || perf.is_some() => return Err("--mock <scenario> is required".into()),
            None if !cfg!(target_os = "macos") || (cfg!(test) && (callback.is_some() || hidden || quit)) => Mode::Real,
            None => return Err("real backend runs on Windows and Linux".into()),
        }
    };
    Ok(Args {
        hidden,
        quit,
        callback,
        mode,
        lang,
        shot,
        smoke,
        glyphs,
        gallery,
        perf,
    })
}

impl Args {
    fn single_instance(&self) -> bool {
        matches!(self.mode, Mode::Real | Mode::Mock(_)) && self.shot.is_none() && !(self.smoke || self.perf.is_some() || self.glyphs || self.gallery)
    }
}

#[test]
fn probes_run_independently() {
    for option in ["", "--smoke", "--perf idle", "--glyphs", "--gallery"] {
        let args = parse_args(format!("--mock showcase {option}").split_whitespace().map(String::from)).unwrap();
        assert_eq!(args.single_instance(), option.is_empty(), "{option}");
    }
}

#[cfg(any(not(target_os = "macos"), test))]
#[derive(PartialEq, Debug)]
enum Activation {
    Raise,
    Ignore,
    Quit,
}

#[cfg(any(not(target_os = "macos"), test))]
fn activation(args: &[String]) -> Activation {
    match args {
        [arg] if arg == launch::QUIT => Activation::Quit,
        _ if args.iter().any(|arg| arg == HIDDEN) => Activation::Ignore,
        _ => Activation::Raise,
    }
}

#[cfg(not(target_os = "macos"))]
fn agents() -> PathBuf {
    let agents = std::env::current_exe().expect("executable path").with_file_name("agents");
    #[cfg(target_os = "linux")]
    if !agents.is_dir()
        && let Some(dir) = std::env::var_os("ROKAN_AGENTS_DIR")
    {
        return dir.into(); // a development build has none beside it
    }
    agents
}

pub fn run(args: Args) {
    let single_instance = args.single_instance();
    let source = match args.mode {
        Mode::Mock(mock) => bridge::Source::Mock(mock),
        #[cfg(not(target_os = "macos"))]
        Mode::Real => bridge::Source::Real {
            development: cfg!(debug_assertions),
            home: os::home(),
            agents: agents(),
        },
        #[cfg(target_os = "macos")]
        Mode::Real => {
            eprintln!("real backend runs on Windows and Linux");
            std::process::exit(2)
        }
        #[cfg(windows)]
        Mode::SmokeReal { cli, backup_out } => std::process::exit(smoke_real::run(cli, backup_out)),
        #[cfg(not(windows))]
        Mode::SmokeReal { .. } => {
            eprintln!("--smoke-real is Windows only");
            std::process::exit(2);
        }
    };
    #[cfg(not(target_os = "macos"))]
    let (activate, mut activations) = futures::channel::mpsc::unbounded();
    #[cfg(not(target_os = "macos"))]
    let _guard = if single_instance {
        match os::instance::claim(move |args| {
            let _ = activate.unbounded_send(args);
        }) {
            Ok(os::instance::Claim::First(guard)) => Some(guard),
            Ok(os::instance::Claim::Forwarded) => return,
            Err(error) => {
                eprintln!("Cannot claim the single instance: {error}");
                std::process::exit(1);
            }
        }
    } else {
        drop(activate);
        None
    };
    if args.quit {
        return;
    }
    #[cfg(windows)]
    if matches!(source, bridge::Source::Real { .. }) {
        os::toast::identify();
    }
    gpui_kit::application().with_assets(icons::Assets).run(move |cx| {
        gpui_kit::base::init(cx);
        if let Err(error) = cx.text_system().add_fonts(FONTS.map(Cow::Borrowed).into()) {
            eprintln!("terminal fonts: {error:#}");
        }

        let system = SystemInfo {
            locale: args.lang.unwrap_or_else(|| {
                if args.gallery {
                    "zh-Hans".into()
                } else {
                    os::locale().unwrap_or_else(|| "en-US".into())
                }
            }),
            preferred_scale: 100,
        };
        let real = matches!(source, bridge::Source::Real { .. });
        let store = bridge::attach(source, system, cx);
        if real {
            os::lock_triggers::install(&store, cx);
        }
        let settings = settings::SettingsView::build(&store, cx);
        if single_instance {
            settings.update(cx, |view, cx| view.init_updates(real, cx));
        }
        let root = store.clone();
        let setup = move |shell: &mut Shell, window: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Shell>| {
            if args.gallery {
                shell.show_gallery(window, cx);
            }
            if let Some(mode) = args.perf {
                if mode == PerfMode::HostsScroll {
                    shell.hosts().read(cx).track_fetches();
                }
                let this = cx.entity();
                shell.on_ready(move |screen, window, cx| probe::start(mode, screen, root, this, window, cx));
            } else if let Some(page) = args.shot {
                let this = cx.entity();
                shell.on_ready(move |_, window, cx| shot::prepare(page, this, window, cx));
            } else if args.smoke {
                shell.on_ready(move |screen, _, cx| smoke(screen, root, cx));
            }
        };
        #[cfg(target_os = "linux")]
        cx.set_quit_mode(gpui_kit::QuitMode::Explicit);
        // A hidden start on Linux opens no window, so the one that opens later is not hidden.
        main_window::install(&store, settings, !args.hidden || cfg!(target_os = "linux"), Box::new(setup), cx);
        #[cfg(not(target_os = "macos"))]
        let in_tray = args.shot.is_none() && !args.smoke && !args.gallery && !args.glyphs;
        if args.glyphs {
            let (mut session, mut fed) = (None, false);
            cx.observe(&store, move |store, cx| {
                let store = store.read(cx);
                if store.boot().boot == BootState::Ready && !fed {
                    let session = session.get_or_insert_with(|| store.core().sessions().open_local());
                    fed = store.core().mock_feed(session.clone(), GLYPHS.into());
                }
            })
            .detach();
        }

        #[cfg(not(target_os = "macos"))]
        let side = store.clone();
        let opened = move |cx: &mut gpui_kit::App| {
            #[cfg(windows)]
            if in_tray {
                os::tray::install(side.clone(), cx);
            }
            #[cfg(windows)]
            if real {
                notices::install(&side, cx);
            }
            if !args.hidden {
                cx.activate(true)
            }
            #[cfg(not(target_os = "macos"))]
            if let Some(url) = args.callback {
                cloud::callback(vec![url], &side.read(cx).core().cloud());
            }
        };
        #[cfg(target_os = "linux")]
        {
            if real {
                notices::install(&store, cx);
            }
            let host = in_tray.then(|| os::tray::install(&store, cx));
            match host.filter(|_| args.hidden) {
                Some(host) => {
                    store.update(cx, |s, cx| s.set_visible(false, cx));
                    cx.spawn(async move |cx| {
                        if !host.await {
                            cx.update(|cx| main_window::ready(cx, opened))
                        }
                    })
                    .detach()
                }
                None => main_window::ready(cx, opened),
            }
        }
        #[cfg(not(target_os = "linux"))]
        main_window::ready(cx, opened);
        #[cfg(not(target_os = "macos"))]
        cx.spawn(async move |cx| {
            use futures::StreamExt as _;
            while let Some(args) = activations.next().await {
                match activation(&args) {
                    Activation::Ignore => {}
                    Activation::Quit => cx.update(quit::exit),
                    Activation::Raise => {
                        let model = store.read_with(cx, |s, _| s.core().cloud());
                        cx.update(|cx| {
                            main_window::with(cx, move |w, cx| {
                                cloud::callback(args, &model);
                                shell::raise(None, w, cx)
                            })
                        })
                    }
                }
            }
        })
        .detach();
    });
}

pub(crate) fn quit(store: &Entity<Store>, cx: &mut gpui_kit::App) {
    #[cfg(not(target_os = "macos"))]
    notices::clear(cx);
    main_window::finish(cx);
    store.read(cx).core().shutdown();
    cx.quit();
}

fn smoke(screen: &str, store: Entity<Store>, cx: &mut gpui_kit::App) {
    println!("SMOKE ready {screen} {}", since_start_ms());
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        cx.update(|cx| quit(&store, cx));
    })
    .detach();
}

#[cfg(target_os = "macos")]
fn since_start_ms() -> i64 {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let mut now = libc::timeval { tv_sec: 0, tv_usec: 0 };
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    let read = unsafe {
        libc::gettimeofday(&mut now, std::ptr::null_mut());
        libc::proc_pidinfo(libc::getpid(), libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size)
    };
    if read != size {
        eprintln!("proc_pidinfo failed");
        std::process::exit(1);
    }
    ((now.tv_sec - info.pbi_start_tvsec as i64) * 1_000_000 + now.tv_usec as i64 - info.pbi_start_tvusec as i64) / 1000
}

#[cfg(target_os = "linux")]
fn since_start_ms() -> i64 {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    let ticks = unsafe {
        libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut now);
        libc::sysconf(libc::_SC_CLK_TCK)
    };
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    // The process name, in parentheses, may hold spaces. The start time is field 22, and field 3 follows the name.
    let started = stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(19)?.parse::<i64>().ok());
    let Some(started) = started else {
        eprintln!("reading /proc/self/stat failed");
        std::process::exit(1);
    };
    now.tv_sec * 1000 + now.tv_nsec / 1_000_000 - started * 1000 / ticks
}

#[cfg(windows)]
fn since_start_ms() -> i64 {
    use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    let mut now = unsafe { std::mem::zeroed() };
    unsafe { GetSystemTimePreciseAsFileTime(&mut now) };
    ((filetime(now) - process_times().0) / 10_000) as i64
}

#[cfg(windows)]
pub(crate) fn process_times() -> (u64, u64) {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut created, mut exited, mut kernel, mut user) = unsafe { std::mem::zeroed() };
    if unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) } == 0 {
        eprintln!("GetProcessTimes failed");
        std::process::exit(1);
    }
    (filetime(created), filetime(kernel) + filetime(user))
}

#[cfg(windows)]
fn filetime(time: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::PerfMode;
    use rokan_app::backend::mock::MockScenario;

    fn parse(args: &[&str]) -> Result<Args, String> {
        parse_args(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn parse_args_real_and_shot() {
        for args in [&[][..], &["--smoke"]] {
            if cfg!(target_os = "macos") {
                assert_eq!(parse(args).unwrap_err(), "real backend runs on Windows and Linux");
            } else {
                assert_eq!(parse(args).unwrap().mode, Mode::Real);
            }
        }
        for name in "first-run welcome-empty populated root-missing root-missing-recoverable locked password-needed keystore-denied keystore-unavailable keystore-waiting user-themes themes-unreadable showcase management overview large one-group".split_whitespace(){
            assert!(parse(&["--mock",name]).is_ok(),"{name}");
        }
        let args = parse(&["--shot", "overview", "--mock", "overview", "--lang", "zh-Hans"]).unwrap();
        assert_eq!(args.shot, Some(shot::ShotPage::Overview));
        assert_eq!(args.lang.as_deref(), Some("zh-Hans"));
        assert!(!args.single_instance());
        assert!(parse(&["--shot", "overview"]).is_err());
        assert!(parse(&["--mock", "overview", "--shot", "unknown"]).is_err());
    }

    #[test]
    fn parse_args_smoke_real() {
        let args = parse(&["--smoke-real"]).unwrap();
        assert!(!args.single_instance());
        assert_eq!(args.mode, Mode::SmokeReal { cli: None, backup_out: None });
        let args = parse(&["--smoke-real", "--cli", r"C:\x\rokan.exe", "--backup-out", r"C:\o.rokanbackup"]).unwrap();
        assert_eq!(
            args.mode,
            Mode::SmokeReal {
                cli: Some(r"C:\x\rokan.exe".into()),
                backup_out: Some(r"C:\o.rokanbackup".into()),
            }
        );
        assert_eq!(parse(&["--smoke-real", "--cli"]).unwrap_err(), "--cli <path> is required");
        assert!(parse(&["--smoke-real", "--mock", "showcase"]).is_err());
    }

    #[test]
    fn parse_args_scenarios() {
        for (name, mock) in [
            ("first-run", MockScenario::FirstRun),
            ("populated", MockScenario::Populated { connections: 3, groups: 1 }),
            (
                "large",
                MockScenario::Populated {
                    connections: 5000,
                    groups: 200,
                },
            ),
            ("showcase", MockScenario::Showcase),
        ] {
            assert_eq!(
                parse(&["--mock", name]),
                Ok(Args {
                    hidden: false,
                    quit: false,
                    mode: Mode::Mock(mock),
                    callback: None,
                    lang: None,
                    shot: None,
                    smoke: false,
                    gallery: false,
                    glyphs: false,
                    perf: None
                })
            );
        }
        let mock = MockScenario::Populated { connections: 3, groups: 1 };
        assert_eq!(
            parse(&["--smoke", "--mock", "populated"]),
            Ok(Args {
                hidden: false,
                quit: false,
                mode: Mode::Mock(mock),
                callback: None,
                lang: None,
                shot: None,
                gallery: false,
                smoke: true,
                glyphs: false,
                perf: None
            })
        );
        assert_eq!(
            parse(&["--mock", "populated", "--glyphs"]),
            Ok(Args {
                hidden: false,
                quit: false,
                mode: Mode::Mock(mock),
                callback: None,
                lang: None,
                shot: None,
                smoke: false,
                gallery: false,
                glyphs: true,
                perf: None
            })
        );
    }

    #[test]
    fn parse_args_perf() {
        for (name, mode) in [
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
        ] {
            assert_eq!(parse(&["--mock", "populated", "--perf", name]).unwrap().perf, Some(mode));
            assert_eq!(mode.name(), name);
        }
        assert_eq!(parse(&["--mock", "populated", "--perf", "nope"]).unwrap_err(), "unknown --perf mode: nope");
        assert_eq!(parse(&["--mock", "populated", "--perf"]).unwrap_err(), "--perf <mode> is required");
    }

    #[test]
    fn parse_args_errors() {
        assert_eq!(parse(&["--mock"]).unwrap_err(), "--mock <scenario> is required");
        assert_eq!(parse(&["--mock", "nope"]).unwrap_err(), "unknown --mock scenario: nope");
        assert_eq!(parse(&["--mock", "populated", "--x"]).unwrap_err(), "unknown argument: --x");
    }
}

#[test]
fn hidden_and_quit_flags_forward_to_the_running_instance() {
    for (flag, hidden, quit, expected) in [("--hidden", true, false, Activation::Ignore), ("--quit", false, true, Activation::Quit)] {
        let args = parse_args([flag.into()].into_iter()).unwrap();
        assert_eq!((args.hidden, args.quit, args.single_instance()), (hidden, quit, true), "{flag}");
        assert_eq!(activation(&[flag.into()]), expected, "{flag}");
    }
    assert_eq!(activation(&[]), Activation::Raise);
}
