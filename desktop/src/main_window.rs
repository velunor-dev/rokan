//! The one place that knows the main window, for what lives beside it or outlives it: the tray, notifications, the
//! editor windows and a second launch.
//! GPUI cannot hide a window on Linux. One that is left in the tray closes there, and the next use builds another on the
//! same `Store`. It takes over the settings, which hold the state of the updates, and opens on the same page, in the
//! same place; what the core does not keep, such as scroll positions, starts over. Fields are bound to the window that
//! made them, so the ones kept in the `Store` go with it.
//! Elsewhere the first window is the only one, and closing it ends the app.
use crate::{bridge::Store, frame, launch, settings::SettingsView, shell::Shell};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, Global, Pixels, Size, TitlebarOptions, Window, WindowBounds, WindowDecorations,
    WindowOptions,
};

type Setup = Box<dyn FnOnce(&mut Shell, &mut Window, &mut Context<Shell>)>;
type Job = Box<dyn FnOnce(&mut App)>;

/// What a window left in the tray passes on.
pub(crate) struct Left {
    bounds: WindowBounds,
    pub tabs: usize,
}

#[derive(Default)]
struct Main {
    window: Option<AnyWindowHandle>,
    /// None in tests that open a `Shell` themselves, and once the app quits: no window opens then.
    store: Option<Entity<Store>>,
    settings: Option<Entity<SettingsView>>,
    first: Option<(bool, Setup)>,
    left: Option<Left>,
    opening: Option<Vec<Job>>,
    #[cfg(test)]
    fails: bool,
}
impl Global for Main {}

/// `show` and `setup` are for the first window.
pub(crate) fn install(store: &Entity<Store>, settings: Entity<SettingsView>, show: bool, setup: Setup, cx: &mut App) {
    let main = cx.default_global::<Main>();
    main.store = Some(store.clone());
    main.settings = Some(settings);
    main.first = Some((show, setup));
    let quits = store.clone();
    cx.on_window_closed(move |cx, id| {
        if current(cx).is_some_and(|main| main.window_id() == id) {
            crate::quit(&quits, cx)
        }
    })
    .detach();
    let wakes = store.downgrade();
    cx.on_system_wake(move |cx| {
        if let Some(s) = wakes.upgrade() {
            s.read(cx).core().sessions().system_woke();
            s.read(cx).core().background().system_woke()
        }
    })
    .detach();
    #[cfg(target_os = "linux")]
    cx.observe(store, |store, cx| {
        if current(cx).is_none() && !store.read(cx).core().prompts().state().pending.is_empty() {
            with(cx, |w, cx| crate::shell::raise(None, w, cx))
        }
    })
    .detach();
}

pub(crate) fn current(cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<Main>()?.window
}

pub(crate) fn settings(cx: &App) -> Option<Entity<SettingsView>> {
    cx.try_global::<Main>()?.settings.clone()
}

/// What is there while no main window is, nor one on its way.
pub(crate) fn closed(cx: &App) -> Option<(Entity<Store>, Entity<SettingsView>)> {
    let main = cx.try_global::<Main>()?;
    if main.window.is_some() || main.opening.is_some() {
        return None;
    }
    main.store.clone().zip(main.settings.clone())
}

/// Called by each new `Shell`.
pub(crate) fn adopt(w: &Window, cx: &mut App) -> Option<Left> {
    let main = cx.default_global::<Main>();
    main.window = Some(w.window_handle());
    main.left.take()
}

pub(crate) fn with(cx: &mut App, f: impl FnOnce(&mut Window, &mut App) + 'static) {
    ready(cx, move |cx| {
        if let Some(main) = current(cx) {
            let _ = main.update(cx, |_, w, cx| f(w, cx));
        }
    })
}

/// Runs `job` once there is a main window, now if there is one.
pub(crate) fn ready(cx: &mut App, job: impl FnOnce(&mut App) + 'static) {
    let main = cx.default_global::<Main>();
    if let Some(jobs) = &mut main.opening {
        jobs.push(Box::new(job));
        return;
    }
    if main.window.is_some() {
        return job(cx);
    }
    let Some(store) = main.store.clone() else { return };
    main.opening = Some(vec![Box::new(job)]);
    let bounds = main.left.as_ref().map(|left| left.bounds);
    let (show, setup) = main.first.take().unzip();
    let first = setup.is_some();
    let opened = open(store.clone(), bounds, show.unwrap_or(true), setup, cx);
    cx.spawn(async move |cx| {
        let opened = opened.await;
        cx.update(|cx| {
            let main = cx.global_mut::<Main>();
            let jobs = main.opening.take();
            if let Err(error) = opened {
                main.window = None;
                eprintln!("{error:#}");
                // Later there is work to keep, and the next launch or click tries again.
                if first {
                    store.read(cx).core().shutdown();
                    std::process::exit(1)
                }
                return;
            }
            for job in jobs.into_iter().flatten() {
                job(cx)
            }
        })
    })
    .detach()
}

fn open(
    store: Entity<Store>,
    bounds: Option<WindowBounds>,
    show: bool,
    setup: Option<Setup>,
    cx: &mut App,
) -> gpui_kit::Task<gpui_kit::Result<(AnyWindowHandle, Entity<Shell>)>> {
    #[cfg(test)]
    if std::mem::take(&mut cx.global_mut::<Main>().fails) {
        return gpui_kit::Task::ready(Err(std::io::Error::other("no window").into()));
    }
    let metrics = &store.read(cx).theme().metrics;
    let options = WindowOptions {
        show,
        focus: show,
        window_bounds: Some(bounds.unwrap_or_else(|| first_bounds(cx.displays().iter().map(|screen| screen.bounds().size), cx))),
        titlebar: Some(TitlebarOptions {
            title: Some("Rokan".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        app_id: cfg!(target_os = "linux").then(|| launch::APP_ID.into()),
        window_min_size: Some(frame::outer_size(metrics.min_window_width, metrics.min_window_height)),
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |w, cx| {
        cx.new(|cx| {
            let mut shell = Shell::new(store, w, cx);
            if let Some(setup) = setup {
                setup(&mut shell, w, cx)
            }
            shell
        })
    })
}

/// Maximized where a screen is too small for the usual size: Wayland does not say which one the window goes to, and KDE
/// centers one that is too large, with the title bar out of reach.
fn first_bounds(screens: impl Iterator<Item = Size<Pixels>>, cx: &App) -> WindowBounds {
    let usual = frame::outer_size(1440., 900.);
    let fitting = screens.fold(usual, |size, screen| size.min(&screen));
    if cfg!(target_os = "linux") && fitting != usual {
        return WindowBounds::Maximized(Bounds::centered(None, fitting, cx));
    }
    WindowBounds::centered(None, usual, cx)
}

/// Whether the window closes when it is left in the tray, as another one can follow.
#[cfg(not(windows))]
pub(crate) fn leaves(cx: &App) -> bool {
    cx.try_global::<Main>().is_some_and(|main| main.store.is_some())
}

/// Closes a window that `shell::hide` has cleared, without quitting.
#[cfg(not(windows))]
pub(crate) fn leave(w: &mut Window, cx: &mut App) {
    let main = cx.default_global::<Main>();
    let (Some(store), Some(settings)) = (main.store.clone(), main.settings.clone()) else {
        return;
    };
    let left = Left {
        bounds: w.window_bounds(),
        tabs: store.read(cx).sessions().tabs.len(),
    };
    let main = cx.global_mut::<Main>();
    main.window = None;
    main.left = Some(left);
    settings.update(cx, |s, _| s.hide(true));
    store.update(cx, |s, cx| s.leave_window(cx));
    w.remove_window()
}

/// Nothing opens a window any more.
pub(crate) fn finish(cx: &mut App) {
    cx.default_global::<Main>().store = None
}

#[cfg(all(test, not(windows)))]
pub(crate) mod tests {
    use super::*;
    use crate::{
        bridge::{Source, attach, draw, system, wait_until},
        shell::close_with_tray,
    };
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt as _};
    use rokan_app::{
        app::{AppPage, BootScreen},
        backend::mock::MockScenario,
    };

    /// The app as `run` sets it up, without a window yet.
    pub(crate) fn start(cx: &mut TestAppContext) -> Entity<Store> {
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_kit::base::init(cx);
            let store = attach(Source::Mock(MockScenario::Showcase), system(), cx);
            let settings = SettingsView::build(&store, cx);
            cx.set_global(Main::default()); // a test may start the app again
            install(&store, settings, true, Box::new(|_, _, _| {}), cx);
            store
        })
    }

    pub(crate) fn show(store: &Entity<Store>, cx: &mut TestAppContext) -> VisualTestContext {
        cx.update(|cx| with(cx, |w, cx| crate::shell::raise(None, w, cx)));
        wait_until(cx, |cx| {
            cx.read(|cx| {
                let s = store.read(cx);
                cx.global::<Main>().opening.is_none() && s.boot().screen == BootScreen::Shell && s.hosts().total > 0 && !s.hosts().loading
            })
        });
        let window = cx.read(|cx| current(cx).unwrap());
        let mut cx = VisualTestContext::from_window(window, cx);
        draw(&mut cx);
        cx
    }

    /// Makes the window of a test that opened its own the main one, so that closing it takes it away.
    pub(crate) fn own(store: &Entity<Store>, cx: &mut VisualTestContext) {
        cx.update(|w, cx| {
            let settings = crate::sheet::root(w, cx).unwrap().read(cx).settings.clone();
            install(store, settings, true, Box::new(|_, _, _| {}), cx)
        })
    }

    fn quits(cx: &TestAppContext) -> bool {
        cx.read(|cx| cx.global::<Main>().store.is_none())
    }

    #[gpui_kit::test]
    fn closing_stays_in_the_tray_asks_or_quits(cx: &mut TestAppContext) {
        for (tray, busy) in [(true, true), (false, true), (true, false), (false, false)] {
            let store = start(cx);
            let core = store.read_with(cx, |s, _| s.core().clone());
            let mut main = show(&store, cx);
            let session = busy.then(|| core.sessions().open_local());
            wait_until(cx, |_| core.tray().state().busy == busy);
            main.update(|w, cx| close_with_tray(tray, w, cx));
            cx.run_until_parked();
            match (tray, busy) {
                (true, true) => {
                    assert!(cx.windows().is_empty() && !quits(cx) && !core.tray().quit_pending());
                    assert_eq!(core.sessions().state().sessions[0].id, session.unwrap());
                    assert!(!store.read_with(cx, |s, _| s.visible));
                    cx.update(crate::quit::exit); // asks in a new window
                    wait_until(cx, |cx| cx.windows().len() == 1 && core.tray().quit_pending());
                    let mut main = VisualTestContext::from_window(cx.windows()[0], cx);
                    draw(&mut main);
                    main.update(|w, cx| w.click("dialog-confirm", cx));
                }
                (false, true) => {
                    assert!(cx.windows().len() == 1 && core.tray().quit_pending() && !quits(cx));
                    draw(&mut main);
                    main.update(|w, cx| w.click("dialog-confirm", cx));
                }
                (_, false) => {}
            }
            cx.run_until_parked();
            assert!(cx.windows().is_empty() && quits(cx), "tray={tray} busy={busy}");
        }
    }

    #[gpui_kit::test]
    fn a_small_screen_opens_the_window_maximized_on_linux(cx: &mut TestAppContext) {
        let [small, large] = [(1366., 768.), (1920., 1080.)].map(|(width, height)| gpui_kit::size(gpui_kit::px(width), gpui_kit::px(height)));
        cx.update(|cx| {
            let fits = WindowBounds::centered(None, frame::outer_size(1440., 900.), cx);
            assert_eq!(first_bounds([large].into_iter(), cx), fits);
            let bounds = first_bounds([large, small].into_iter(), cx);
            if cfg!(target_os = "linux") {
                assert_eq!(bounds, WindowBounds::Maximized(Bounds::centered(None, small, cx)))
            } else {
                assert_eq!(bounds, fits)
            }
        })
    }

    #[gpui_kit::test]
    fn quitting_from_the_tray_opens_no_window_when_nothing_runs(cx: &mut TestAppContext) {
        let store = start(cx);
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().screen == BootScreen::Shell));
        cx.update(crate::quit::exit);
        assert!(quits(cx) && cx.windows().is_empty());
        cx.update(|cx| with(cx, |_, _| panic!("a window after quitting")));
        cx.run_until_parked();
        assert!(cx.windows().is_empty());
    }

    #[gpui_kit::test]
    fn twenty_windows_leave_nothing_behind(cx: &mut TestAppContext) {
        let store = start(cx);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let mut main = show(&store, cx);
        let session = core.sessions().open_local();
        let shell = main.update(|w, cx| crate::sheet::root(w, cx).unwrap());
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.terminal().is_some()));
        assert!(core.mock_feed(session.clone(), b"still here\r\n".into()));
        drop(shell);
        let settings = cx.read(|cx| cx.global::<Main>().settings.clone().unwrap());
        let bindings = |cx: &TestAppContext| cx.read(|cx| cx.key_bindings().borrow().bindings().count());
        let bound = bindings(cx);
        let size = gpui_kit::size(gpui_kit::px(1300.), gpui_kit::px(800.));
        main.simulate_resize(size);
        for turn in 0..20 {
            let page = [AppPage::Overview, AppPage::Settings, AppPage::Manage, AppPage::Terminal][turn % 4];
            core.navigate(page);
            draw(&mut main);
            // The search field of the settings and the filter of the sidebar belong to the window.
            let old = main.update(|w, cx| {
                let shell = crate::sheet::root(w, cx).unwrap();
                let (features, s) = (&store.read(cx).features, shell.read(cx));
                let views = [
                    shell.downgrade().into(),
                    s.hosts().downgrade().into(),
                    s.terminal_page.downgrade().into(),
                    s.top.downgrade().into(),
                ];
                let stores: [gpui_kit::AnyWeakEntity; 3] = [
                    features.manage.downgrade().into(),
                    features.files.downgrade().into(),
                    store.read(cx).overview.downgrade().into(),
                ];
                views.into_iter().chain(stores).collect::<Vec<gpui_kit::AnyWeakEntity>>()
            });
            main.update(|w, cx| close_with_tray(true, w, cx));
            cx.run_until_parked();
            assert!(cx.windows().is_empty(), "{turn}");
            for (i, view) in old.iter().enumerate() {
                assert!(view.upgrade().is_none(), "{turn}: {i} outlived its window")
            }
            main = show(&store, cx);
            assert_eq!(core.state().page, page, "{turn}");
            assert_eq!(bindings(cx), bound, "{turn}");
            assert_eq!(main.update(|w, _| w.viewport_size()), size, "{turn}");
            let shell = main.update(|w, cx| crate::sheet::root(w, cx).unwrap());
            assert_eq!(shell.read_with(cx, |s, _| s.settings.entity_id()), settings.entity_id());
            assert_eq!(shell.read_with(cx, |s, _| s.page()), page, "{turn}");
        }
        let shell = main.update(|w, cx| crate::sheet::root(w, cx).unwrap());
        core.navigate(AppPage::Terminal);
        wait_until(cx, |cx| {
            shell.read_with(cx, |s, cx| s.terminal().is_some_and(|view| view.read(cx).text().contains("still here")))
        });
        assert_eq!(core.sessions().state().sessions.len(), 1);
        assert!(core.mock_feed(session, b"and alive\r\n".into()));
        wait_until(cx, |cx| {
            shell.read_with(cx, |s, cx| s.terminal().is_some_and(|view| view.read(cx).text().contains("and alive")))
        });
        core.shutdown()
    }

    #[gpui_kit::test]
    fn a_window_that_fails_to_come_back_leaves_the_work_running(cx: &mut TestAppContext) {
        let store = start(cx);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let mut main = show(&store, cx);
        core.sessions().open_local();
        wait_until(cx, |_| core.tray().state().busy);
        main.update(|w, cx| close_with_tray(true, w, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            crate::shell::set_tray(false, cx);
            cx.global_mut::<Main>().fails = true;
            with(cx, |_, _| panic!("no window opened"))
        });
        cx.run_until_parked();
        assert!(cx.windows().is_empty() && !quits(cx));
        assert_eq!(core.sessions().state().sessions.len(), 1);
        show(&store, cx);
        assert_eq!(cx.windows().len(), 1);
        core.shutdown()
    }

    #[gpui_kit::test]
    fn calls_while_a_window_opens_share_it(cx: &mut TestAppContext) {
        let store = start(cx);
        let ran = std::rc::Rc::new(std::cell::Cell::new(0));
        for _ in 0..3 {
            let ran = ran.clone();
            cx.update(|cx| with(cx, move |_, _| ran.set(ran.get() + 1)));
        }
        wait_until(cx, |_| ran.get() == 3);
        assert_eq!(cx.windows().len(), 1);
        store.read_with(cx, |s, _| s.core().shutdown())
    }

    #[cfg(target_os = "linux")]
    #[gpui_kit::test]
    fn a_prompt_without_a_window_opens_one(cx: &mut TestAppContext) {
        let store = start(cx);
        let core = store.read_with(cx, |s, _| s.core().clone());
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().screen == BootScreen::Shell));
        assert!(cx.windows().is_empty());
        core.mock_prompt_next(rokan_app::backend::mock::MockPrompt::Password);
        core.sessions().connect(rokan_app::backend::mock::SHOWCASE_HOSTS[0].to_string());
        wait_until(cx, |cx| cx.windows().len() == 1);
        assert_eq!(core.prompts().state().pending.len(), 1);
        core.shutdown()
    }
}
