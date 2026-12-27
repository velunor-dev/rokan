//! GPUI's main-thread store of core snapshots. Listener callbacks can arrive from any thread,
//! even during a Store update. Coalesce dirty models and signal only on the empty-to-nonempty
//! transition after releasing the lock. Clipboard requests keep their order on the same channel.
//! `group_paths` counts on the snapshot, which lists a group after its parent.
//!
//! Tests must allow parking and poll for progress because the GPUI scheduler cannot drive the
//! mock's Tokio workers.
//! A poll returns as soon as its condition holds; its 30 s limit only bounds a failure, since the
//! mock agent ticks on a real 1 s clock that a loaded 20-thread run stretches well past 5 s.

use crate::theme::Theme;
use futures::StreamExt as _;
use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use gpui_kit::{AppContext as _, Context, Entity};
use rokan_app::app::{App as Core, AppSnapshot, Listener, ModelId, SystemInfo};
use rokan_app::backend::mock::MockScenario;
use rokan_app::hosts::HostsSnapshot;
use rokan_app::sessions::SessionsSnapshot;
use rokan_app::settings::SettingsSnapshot;
use rokan_app::{
    activity::ActivityLogSnapshot,
    app::BootScreen,
    batch::BatchRun,
    commands::CommandsSnapshot,
    import::ImportSnapshot,
    keys::KeysSnapshot,
    prompts::PromptsSnapshot,
    settings::{QuickCommand, QuickGroup},
    shortcuts::Shortcut,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub enum Source {
    Mock(MockScenario),
    Real { development: bool, home: PathBuf, agents: PathBuf },
}

pub struct ClipboardRequest {
    pub session: String,
    pub generation: u64,
    pub text: String,
}
impl gpui_kit::EventEmitter<ClipboardRequest> for Store {}
pub(crate) struct SettingsChanged;
impl gpui_kit::EventEmitter<SettingsChanged> for Store {}

pub(crate) struct Models(pub HashSet<ModelId>);
impl gpui_kit::EventEmitter<Models> for Store {}
pub struct Pulse;
pub struct Features {
    pub files: Entity<crate::files::store::FilesStore>,
    pub transfers: Entity<crate::transfers::store::TransfersStore>,
    pub forwards: Entity<crate::forwards::store::ForwardsStore>,
    pub editor: Entity<crate::editor::store::EditorStore>,
    pub monitor: Entity<crate::monitor::store::MonitorStore>,
    pub processes: Entity<crate::processes::store::ProcessesStore>,
    pub bench: Entity<crate::bench::store::BenchStore>,
    pub manage: Entity<crate::manage::store::ManageStore>,
    pub containers: Entity<crate::containers::store::ContainersStore>,
    pub cloud: Entity<crate::cloud::store::CloudStore>,
    pub ai: Entity<crate::ai::store::AiStore>,
    pub costs: Entity<crate::costs::store::CostsStore>,
    pub plugins: Entity<crate::plugins::store::PluginsStore>,
}
impl Features {
    fn new(core: &Arc<Core>, pulses: &HashMap<ModelId, Entity<Pulse>>, real: bool, cx: &mut Context<Store>) -> Self {
        let pulse = |model| pulses[&model].clone();
        Self {
            files: crate::files::store::new(core.clone(), pulse(ModelId::Files), cx),
            transfers: crate::transfers::store::new(core.clone(), pulse(ModelId::Transfers), cx),
            forwards: crate::forwards::store::new(core.clone(), pulse(ModelId::Forwards), cx),
            editor: crate::editor::store::new(core.clone(), pulse(ModelId::Editor), cx),
            monitor: crate::monitor::store::new(core.clone(), pulse(ModelId::Monitor), cx),
            processes: crate::processes::store::new(core.clone(), pulse(ModelId::Processes), cx),
            bench: crate::bench::store::new(core.clone(), pulse(ModelId::Monitor), cx),
            manage: crate::manage::store::new(core.clone(), [ModelId::Manage, ModelId::Tunnels].map(pulse), &cx.entity(), cx),
            containers: crate::containers::store::new(core.clone(), pulse(ModelId::Containers), cx),
            cloud: crate::cloud::store::new(core.clone(), pulse(ModelId::Cloud), real, cx),
            ai: crate::ai::store::new(core.clone(), pulse(ModelId::Ai), cx),
            costs: crate::costs::store::new(core.clone(), pulse(ModelId::Costs), cx),
            plugins: crate::plugins::store::new(core.clone(), pulse(ModelId::Plugins), &cx.entity(), cx),
        }
    }
}
fn actions(core: &Arc<Core>, cx: &mut Context<Store>) -> Entity<crate::overview::actions::Actions> {
    let store = cx.weak_entity();
    cx.new(|_| crate::overview::actions::Actions::new(store, core.clone()))
}
pub struct Store {
    pub(crate) features: Features,
    pulses: HashMap<ModelId, Entity<Pulse>>,
    pub(crate) visible: bool,
    pub(crate) local_readings: std::cell::Cell<bool>,
    pub(crate) entered: std::cell::Cell<bool>,
    pub(crate) sliding: Entity<bool>,
    pub(crate) pins: rokan_app::pins::PinsSnapshot,
    dirty: HashSet<ModelId>,
    pub(crate) overview: Entity<crate::overview::actions::Actions>,
    core: Arc<Core>,
    boot: AppSnapshot,
    pub(crate) restore: rokan_app::app::RestoreState,
    pub(crate) lock_epoch: u64,
    pub(crate) idle_unavailable: bool,
    pub(crate) session_lock_unavailable: bool,
    settings: SettingsSnapshot,
    theme: Theme,
    look: rokan_app::theme::ThemeSnapshot,
    hosts: HostsSnapshot,
    sessions: SessionsSnapshot,
    activity: ActivityLogSnapshot,
    import: ImportSnapshot,
    keys: KeysSnapshot,
    commands: CommandsSnapshot,
    prompts: PromptsSnapshot,
    batches: Vec<BatchRun>,
    quick_groups: Vec<QuickGroup>,
    shortcuts: Vec<Shortcut>,
}

impl Store {
    pub fn pulse(&self, model: ModelId) -> &Entity<Pulse> {
        &self.pulses[&model]
    }
    pub(crate) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        let page = self.boot.page == rokan_app::app::AppPage::Manage && self.boot.screen == BootScreen::Shell && !self.boot.lock.locked;
        self.features.manage.update(cx, |m, cx| m.set_visible(page, visible, cx));
        self.core.ai().set_visible(visible && self.boot.page == rokan_app::app::AppPage::Ai);
        crate::monitor::store::watch_local(self, visible);
        if !visible {
            self.features.ai.update(cx, |ai, cx| ai.hide(cx));
        }
        if visible {
            for model in self.dirty.drain() {
                self.pulses[&model].update(cx, |_, cx| cx.notify());
            }
        }
    }
    /// The fields kept here belong to the window that made them, so the next window starts without them.
    #[cfg(not(windows))]
    pub(crate) fn leave_window(&mut self, cx: &mut Context<Self>) {
        self.set_visible(false, cx);
        let host = self.features.manage.read(cx).last_host.clone();
        self.features = Features::new(&self.core, &self.pulses, true, cx); // only Windows looks at `real`
        self.features.manage.update(cx, |m, _| m.last_host = host);
        self.overview = actions(&self.core, cx);
        self.dirty.extend(self.pulses.keys());
    }
    pub fn core(&self) -> &Arc<Core> {
        &self.core
    }

    pub fn boot(&self) -> &AppSnapshot {
        &self.boot
    }

    #[cfg(test)]
    pub(crate) fn show_screen(&mut self, screen: BootScreen, cx: &mut Context<Self>) {
        self.boot.screen = screen;
        cx.notify()
    }

    pub fn settings(&self) -> &SettingsSnapshot {
        &self.settings
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn hosts(&self) -> &HostsSnapshot {
        &self.hosts
    }

    pub fn sessions(&self) -> &SessionsSnapshot {
        &self.sessions
    }

    pub fn activity(&self) -> &ActivityLogSnapshot {
        &self.activity
    }
    pub fn import(&self) -> &ImportSnapshot {
        &self.import
    }
    pub fn keys(&self) -> &KeysSnapshot {
        &self.keys
    }
    pub fn commands(&self) -> &CommandsSnapshot {
        &self.commands
    }
    pub fn prompts(&self) -> &PromptsSnapshot {
        &self.prompts
    }
    pub fn batches(&self) -> &[BatchRun] {
        &self.batches
    }
    pub(crate) fn group_paths(&self) -> Vec<String> {
        let mut paths = HashMap::new();
        self.hosts
            .groups
            .iter()
            .map(|g| {
                let path = match g.parent.as_ref().and_then(|parent| paths.get(parent)) {
                    Some(parent) => format!("{parent} / {}", g.name),
                    None => g.name.clone(),
                };
                paths.insert(&g.id, path.clone());
                path
            })
            .collect()
    }
    pub fn quick_groups(&self) -> &[QuickGroup] {
        &self.quick_groups
    }
    pub fn quick_command(&self, id: &str) -> Option<&QuickCommand> {
        self.quick_groups.iter().flat_map(|group| &group.items).find(|q| q.id == id)
    }
    pub fn shortcuts(&self) -> &[Shortcut] {
        &self.shortcuts
    }
    pub fn refresh(&mut self, model: ModelId) -> bool {
        fn replace<T: PartialEq>(current: &mut T, next: T) -> bool {
            if *current == next {
                return false;
            }
            *current = next;
            true
        }
        match model {
            #[allow(clippy::disallowed_methods)]
            ModelId::App => {
                replace(&mut self.restore, self.core.restore_state())
                    | replace(&mut self.boot, self.core.state())
                    | replace(&mut self.lock_epoch, self.core.lock_epoch())
            }
            ModelId::Settings => {
                let settings = self.core.settings();
                let changed = replace(&mut self.quick_groups, settings.quick_groups(String::new())) | replace(&mut self.shortcuts, settings.shortcuts());
                if !(replace(&mut self.settings, settings.state()) | replace(&mut self.look, settings.theme())) {
                    return changed;
                }
                self.theme = Theme::new(&self.look);
                true
            }
            ModelId::Hosts => replace(&mut self.hosts, self.core.hosts().state()),
            ModelId::Sessions => replace(&mut self.sessions, self.core.sessions().state()),
            ModelId::Activity => replace(&mut self.activity, self.core.activity().state()),
            ModelId::Import => replace(&mut self.import, self.core.import().state()),
            ModelId::Keys => replace(&mut self.keys, self.core.keys().state()),
            ModelId::Commands => replace(&mut self.commands, self.core.commands().state()),
            ModelId::Prompts => replace(&mut self.prompts, self.core.prompts().state()),
            ModelId::Batch => replace(&mut self.batches, self.core.batches().runs()),
            ModelId::Editor
            | ModelId::Forwards
            | ModelId::Files
            | ModelId::Documents
            | ModelId::Transfers
            | ModelId::Monitor
            | ModelId::Processes
            | ModelId::Pins
            | ModelId::Tray
            | ModelId::CertAlerts
            | ModelId::Containers
            | ModelId::Manage
            | ModelId::Ai
            | ModelId::Cloud
            | ModelId::Route
            | ModelId::Latency
            | ModelId::Tunnels
            | ModelId::Costs
            | ModelId::Plugins
            | ModelId::WindowsSetup
            | ModelId::Desktops => false,
        }
    }

    fn drain(&mut self, models: HashSet<ModelId>, cx: &mut Context<Store>) {
        let epoch = self.lock_epoch;
        let entered = self.boot.screen != BootScreen::Shell;
        let mut changed = false;
        for &model in &models {
            #[cfg(windows)]
            if model == ModelId::Settings {
                crate::shortcuts::map_symbols(&self.core.settings(), None, false, cx);
            }
            if matches!(model, ModelId::Pins | ModelId::App | ModelId::Settings) {
                self.pins = self.core.pins().state();
            }
            if let Some(pulse) = self.pulses.get(&model) {
                if self.visible || (model == ModelId::Monitor && !self.pins.rows.is_empty()) {
                    pulse.update(cx, |_, cx| cx.notify());
                } else {
                    self.dirty.insert(model);
                }
                continue;
            }
            changed |= self.refresh(model);
            if model == ModelId::Settings {
                cx.emit(SettingsChanged);
            }
        }
        cx.emit(Models(models));
        if !changed {
            return;
        }
        if epoch != self.lock_epoch && !self.visible {
            for model in [ModelId::Cloud, ModelId::Containers, ModelId::Transfers, ModelId::Manage] {
                self.pulses[&model].update(cx, |_, cx| cx.notify());
            }
        }
        crate::monitor::store::watch_local(self, self.visible);
        if entered && self.boot.screen == BootScreen::Shell {
            self.core.enter_shell();
        }
        cx.notify();
    }
}

struct Bridge {
    signal: UnboundedSender<Option<ClipboardRequest>>,
    pending: Arc<Mutex<HashSet<ModelId>>>,
}

impl Bridge {
    fn new() -> (Bridge, UnboundedReceiver<Option<ClipboardRequest>>) {
        let (signal, signals) = mpsc::unbounded();
        (
            Bridge {
                signal,
                pending: Arc::default(),
            },
            signals,
        )
    }
}

impl Listener for Bridge {
    fn changed(&self, model: ModelId) {
        let first = {
            let mut pending = self.pending.lock().unwrap();
            let first = pending.is_empty();
            pending.insert(model);
            first
        };
        if first {
            let _ = self.signal.unbounded_send(None);
        }
    }

    fn clipboard(&self, session: String, generation: u64, text: String) {
        let _ = self.signal.unbounded_send(Some(ClipboardRequest { session, generation, text }));
    }
}

pub fn attach(source: Source, system: SystemInfo, cx: &mut gpui_kit::App) -> Entity<Store> {
    rokan_app::cloud::set_client_version(std::env::consts::OS.into(), rokan_app::VERSION.into());
    let (bridge, mut signals) = Bridge::new();
    let pending = bridge.pending.clone();
    let real = matches!(source, Source::Real { .. });
    let core = match source {
        Source::Mock(scenario) => Core::mock(scenario, Arc::new(bridge)),
        #[cfg(target_os = "macos")]
        Source::Real { .. } => panic!("real backend runs on Windows and Linux"),
        #[cfg(not(target_os = "macos"))]
        Source::Real { development, home, agents } => {
            let home = home.to_string_lossy().into_owned();
            let dir = rokan_app::diag::log_default_dir(home.clone(), development);
            let os = if cfg!(windows) { "Windows" } else { "Linux" };
            if let Err(e) = rokan_app::diag::log_install(dir, format!("Rokan {} {os}", rokan_app::VERSION)) {
                eprintln!("{e}");
            }
            Core::new(development, home, agents.to_string_lossy().into_owned(), Arc::new(bridge))
        }
    };
    let sessions = core.sessions().state();
    let pulses: HashMap<_, _> = [
        ModelId::Files,
        ModelId::Transfers,
        ModelId::Forwards,
        ModelId::Editor,
        ModelId::Monitor,
        ModelId::Processes,
        ModelId::Containers,
        ModelId::Manage,
        ModelId::Cloud,
        ModelId::Ai,
        ModelId::Route,
        ModelId::Latency,
        ModelId::Tunnels,
        ModelId::Costs,
        ModelId::Plugins,
        ModelId::WindowsSetup,
        ModelId::Desktops,
    ]
    .into_iter()
    .map(|id| (id, cx.new(|_| Pulse)))
    .collect();
    let store = cx.new(|cx| Store {
        features: Features::new(&core, &pulses, real, cx),
        pulses,
        visible: true,
        local_readings: std::cell::Cell::new(false),
        entered: std::cell::Cell::new(false),
        sliding: cx.new(|_| false),
        pins: core.pins().state(),
        dirty: HashSet::new(),
        overview: actions(&core, cx),
        boot: core.state(),
        restore: core.restore_state(),
        #[allow(clippy::disallowed_methods)]
        lock_epoch: core.lock_epoch(),
        idle_unavailable: false,
        session_lock_unavailable: false,
        settings: core.settings().state(),
        theme: Theme::new(&core.settings().theme()),
        look: core.settings().theme(),
        hosts: core.hosts().state(),
        sessions,
        activity: core.activity().state(),
        import: core.import().state(),
        keys: core.keys().state(),
        commands: core.commands().state(),
        prompts: core.prompts().state(),
        batches: core.batches().runs(),
        quick_groups: core.settings().quick_groups(String::new()),
        shortcuts: core.settings().shortcuts(),

        core: core.clone(),
    });
    let weak = store.downgrade();
    cx.spawn(async move |cx| {
        while let Some(signal) = signals.next().await {
            if let Some(request) = signal {
                if weak.update(cx, |_, cx| cx.emit(request)).is_err() {
                    break;
                }
                continue;
            }
            let models = std::mem::take(&mut *pending.lock().unwrap());
            if weak.update(cx, |store, cx| store.drain(models, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
    core.start(system);
    store
}

#[cfg(test)]
pub(crate) fn lock_hidden(store: &Entity<Store>, cx: &mut gpui_kit::VisualTestContext) {
    let core = store.update(cx, |s, cx| {
        s.set_visible(false, cx);
        s.core().clone()
    });
    futures::executor::block_on(core.lock());
    wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().lock.locked));
}

#[cfg(test)]
#[track_caller]
pub fn wait_until(cx: &mut gpui_kit::TestAppContext, mut done: impl FnMut(&mut gpui_kit::TestAppContext) -> bool) {
    poll_until(|| {
        cx.run_until_parked();
        done(cx)
    });
}

#[cfg(test)]
#[track_caller]
pub(crate) fn poll_until(done: impl FnMut() -> bool) {
    poll_within(std::time::Duration::from_secs(30), done)
}

#[cfg(test)]
#[track_caller]
pub(crate) fn poll_within(limit: std::time::Duration, mut done: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    loop {
        if done() {
            return;
        }
        assert!(start.elapsed() < limit, "condition not met within {limit:?}");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(test)]
pub fn loaded_hosts(cx: &mut gpui_kit::TestAppContext, scenario: MockScenario) -> Entity<Store> {
    cx.executor().allow_parking();
    let store = cx.update(|cx| attach(crate::bridge::Source::Mock(scenario), system(), cx));
    wait_until(cx, |cx| store.read_with(cx, |s, _| s.hosts().total > 0 && !s.hosts().loading));
    store
}

#[cfg(test)]
pub fn asset_app() -> gpui_kit::TestApp {
    let mut app = gpui_kit::TestApp::with_text_system_and_assets(Arc::new(gpui_kit::NoopTextSystem), Arc::new(crate::icons::Assets));
    app.update(gpui_kit::base::init);
    app
}

#[cfg(test)]
pub fn system() -> SystemInfo {
    SystemInfo {
        locale: "en-US".into(),
        preferred_scale: 100,
    }
}

#[cfg(test)]
pub fn scroll(cx: &mut gpui_kit::VisualTestContext, position: gpui_kit::Point<gpui_kit::Pixels>, dx: f32, dy: f32) {
    use gpui_kit::{ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, point, px};
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
        modifiers: Default::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    draw(cx);
}

#[cfg(test)]
pub fn draw(cx: &mut gpui_kit::VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

#[cfg(test)]
pub fn quiet(scenario: MockScenario) -> Arc<Core> {
    struct Quiet;
    impl Listener for Quiet {
        fn changed(&self, _: ModelId) {}
        fn clipboard(&self, _: String, _: u64, _: String) {}
    }
    Core::mock(scenario, Arc::new(Quiet))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;
    use rokan_app::app::BootState;

    fn counts(store: &Entity<Store>, cx: &mut TestAppContext) -> Entity<[usize; 4]> {
        cx.new(|cx| {
            cx.observe(store, |v: &mut [usize; 4], _, _| v[0] += 1).detach();
            for (index, model) in [ModelId::Monitor, ModelId::Files, ModelId::Manage].into_iter().enumerate() {
                cx.observe(&store.read(cx).pulse(model).clone(), move |v, _, _| v[index + 1] += 1).detach();
            }
            [0; 4]
        })
    }

    #[gpui_kit::test]
    fn models_pulse_without_store_notify(cx: &mut TestAppContext) {
        for (scenario, model, expected) in [
            (MockScenario::Showcase, ModelId::Monitor, [0, 1, 0, 0]),
            (MockScenario::Management, ModelId::Manage, [0, 0, 0, 1]),
        ] {
            let store = loaded_hosts(cx, scenario);
            let count = counts(&store, cx);
            store.update(cx, |s, cx| s.drain(HashSet::from([model]), cx));
            count.read_with(cx, |v, _| assert_eq!(*v, expected, "{model:?}"));
            store.read_with(cx, |s, _| s.core.shutdown());
        }
    }

    #[gpui_kit::test]
    fn hidden_window_defers_pulses(cx: &mut TestAppContext) {
        let store = loaded_hosts(cx, MockScenario::Showcase);
        let count = counts(&store, cx);
        store.update(cx, |s, cx| s.set_visible(false, cx));
        for _ in 0..3 {
            store.update(cx, |s, cx| s.drain(HashSet::from([ModelId::Monitor, ModelId::Files, ModelId::Manage]), cx));
        }
        count.read_with(cx, |v, _| assert_eq!(*v, [0, 0, 0, 0]));
        for _ in 0..2 {
            store.update(cx, |s, cx| s.set_visible(true, cx));
        }
        count.read_with(cx, |v, _| assert_eq!(*v, [0, 1, 1, 1]));
        store.read_with(cx, |s, _| s.core.shutdown());
    }

    const MODELS: [ModelId; 16] = [
        ModelId::App,
        ModelId::Hosts,
        ModelId::Editor,
        ModelId::Prompts,
        ModelId::Sessions,
        ModelId::Import,
        ModelId::Keys,
        ModelId::Settings,
        ModelId::Forwards,
        ModelId::Files,
        ModelId::Transfers,
        ModelId::Monitor,
        ModelId::Processes,
        ModelId::Activity,
        ModelId::Pins,
        ModelId::Tray,
    ];

    #[test]
    fn theme_change_renotifies_views() {
        use crate::{theme::ThemeColorName::*, ui::*};
        use gpui_kit::{Context, IntoElement, Render, Window, base, div, prelude::*, test::TestWindowExt as _};
        struct Sample(Entity<Store>, Entity<base::input::InputState>);
        impl Render for Sample {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let t = self.0.read(cx).theme();
                let item = MenuItem::new("Item", rokan_app::icons::Icon::Folder, |_, _| {});
                div()
                    .flex()
                    .flex_col()
                    .p(gpui_kit::px(20.))
                    .child(button("Save", ButtonKind::Primary, ControlSize::Regular).state(ButtonState::Focused).build(t))
                    .child(text_input(&self.1, t).build())
                    .child(menu(vec![item]).build("popup", control("more", "More", t).child("More"), t))
            }
        }
        let mut app = asset_app();
        app.background_executor().allow_parking();
        let store = app.update(|cx| attach(crate::bridge::Source::Mock(MockScenario::UserThemes), system(), cx));
        poll_until(|| {
            app.run_until_parked();
            app.read(|cx| store.read(cx).boot.boot == BootState::Ready)
        });
        let core = app.read(|cx| store.read(cx).core().clone());
        let mut window = app.open_window(|w, cx| {
            cx.observe(&store, |_, _, cx| cx.notify()).detach();
            let field = input_state("Input", "", false, w, cx);
            crate::ui::fill_input(&field, "text", w, cx);
            field.update(cx, |s, cx| s.set_selected_range(1..3, cx));
            Sample(store.clone(), field)
        });
        window.draw();
        let more = window.update(|_, w, _| w.find("more").bounds().center());
        window.simulate_click(more, gpui_kit::MouseButton::Left);
        window.draw();
        let field = window.read(|s, _| s.1.clone());
        let painted = |sample: &mut Sample, w: &mut Window, cx: &mut Context<Sample>| {
            let colors = [ButtonPrimary, Field, PanelRaised, Text].map(|key| store.read(cx).theme().color(key));
            let scene = w.painted_scene();
            for color in &colors[..3] {
                assert!(scene.quads.iter().any(|q| q.background.as_solid() == Some(*color)), "{color:?}");
            }
            assert!(scene.monochrome_sprites.iter().any(|s| s.color == colors[3]));
            assert_eq!(sample.1, field);
            assert_eq!(field.read(cx).selected_range(), 1..3);
            colors
        };
        let before = window.update(painted);
        futures::executor::block_on(core.settings().set_theme("alt".into())).unwrap();
        poll_until(|| {
            app.run_until_parked();
            app.read(|cx| store.read(cx).settings().theme == "alt")
        });
        app.advance_clock(std::time::Duration::from_millis(200));
        app.run_until_parked();
        let after = window.update(painted);
        for (old, new) in before.into_iter().zip(after) {
            assert_ne!(old, new);
        }
        core.shutdown();
    }

    #[gpui_kit::test]
    fn identical_batches_do_not_notify(cx: &mut TestAppContext) {
        let store = loaded_hosts(cx, MockScenario::Showcase);
        let count = cx.new(|cx| {
            cx.observe(&store, |count: &mut usize, _, _| *count += 1).detach();
            0
        });
        for _ in 0..2 {
            store.update(cx, |s, cx| s.drain(HashSet::from(MODELS), cx));
            cx.run_until_parked();
        }
        count.read_with(cx, |count, _| assert_eq!(*count, 0));
        store.read_with(cx, |s, _| s.core.shutdown());
    }

    #[test]
    fn storm_coalesces() {
        let (bridge, mut signals) = Bridge::new();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for turn in 0..1000 {
                        bridge.changed(MODELS[turn % MODELS.len()]);
                    }
                });
            }
        });
        assert!(signals.try_recv().is_ok());
        assert!(signals.try_recv().is_err());
        assert_eq!(*bridge.pending.lock().unwrap(), HashSet::from(MODELS));
    }

    #[gpui_kit::test]
    fn boot_reaches_ready_and_loads_hosts(cx: &mut TestAppContext) {
        let store = loaded_hosts(cx, MockScenario::Populated { connections: 3, groups: 1 });
        store.read_with(cx, |store, _| {
            assert_eq!(store.boot().boot, BootState::Ready);
            assert_eq!(store.hosts().total, 3);
            assert!(!store.hosts().loading);
            store.core().shutdown();
        });
    }

    #[gpui_kit::test]
    fn action_inside_update_does_not_deadlock(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let store = cx.update(|cx| attach(crate::bridge::Source::Mock(MockScenario::Populated { connections: 3, groups: 1 }), system(), cx));
        wait_until(cx, |cx| store.read_with(cx, |store, _| store.boot().boot == BootState::Ready));
        store.update(cx, |store, _| {
            store.core().sessions().open_local();
        });
        wait_until(cx, |cx| store.read_with(cx, |store, _| store.sessions().tabs.len() == 1));
        store.read_with(cx, |store, _| store.core().shutdown());
    }
}
