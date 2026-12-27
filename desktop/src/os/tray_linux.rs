//! The tray as a StatusNotifierItem with a system menu. A desktop may have no host for it, as GNOME without the
//! extension, or lose it and get it back; without a session bus there never is one.
//! Everything on the bus runs off the main thread and only trades menus and events with it, as the item may not be
//! updated from its own callbacks. Nothing runs while nothing changes.
//! The top bar of GNOME stays dark in the light style, so its icon does not follow the style.
//! shortcut: an activation token that comes with a click is dropped, as GPUI takes one only at its start; a compositor
//! that is strict about focus may mark the window instead of bringing it forward. Pass it on when GPUI can use it.
use crate::{
    bridge::{Models, Store},
    main_window,
    tray::{
        icons::Image,
        menu::{Action, Menu, Row},
    },
};
use futures::{
    StreamExt as _,
    channel::{
        mpsc::{self, UnboundedReceiver, UnboundedSender},
        oneshot,
    },
    future::{Either, select},
    stream,
};
use gpui_kit::{App, BorrowAppContext as _, Entity, Task, WindowAppearance};
use ksni::{MenuItem, TrayMethods as _, menu::StandardItem};
use std::{
    sync::atomic::{AtomicBool, Ordering::SeqCst},
    time::Duration,
};

/// At sign-in the panel may start after the app.
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq)]
enum Event {
    Host(bool),
    Act(Action),
}

struct Item {
    menu: Menu,
    events: UnboundedSender<Event>,
    host: AtomicBool,
}

impl Item {
    fn send(&self, event: Event) {
        let _ = self.events.unbounded_send(event);
    }
    fn report(&self, host: bool) {
        self.host.store(host, SeqCst);
        self.send(Event::Host(host))
    }
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        crate::launch::APP_ID.into()
    }
    fn title(&self) -> String {
        self.menu.title.clone()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.menu.title.clone(),
            ..Default::default()
        }
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let ink = if self.menu.light { 0 } else { 255 };
        [22, 32, 48]
            .map(|size| {
                let pixels = Image::Main(self.menu.icon).pixels(size, self.menu.light);
                ksni::Icon {
                    width: size as i32,
                    height: size as i32,
                    data: pixels.as_chunks::<4>().0.iter().flat_map(|px| [px[3], ink, ink, ink]).collect(),
                }
            })
            .into()
    }
    fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
        self.send(Event::Act(Action::Open))
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let text = |text: &str| text.replace('_', "__"); // a single one marks an access key
        self.menu
            .rows
            .iter()
            .map(|row| match row {
                Row::Separator => MenuItem::Separator,
                Row::Text(label) => StandardItem {
                    label: text(label),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                &Row::Item { action, ref label, enabled } => StandardItem {
                    label: text(label),
                    enabled,
                    activate: Box::new(move |item: &mut Self, _| item.send(Event::Act(action))),
                    ..Default::default()
                }
                .into(),
            })
            .collect()
    }
    fn tray_available(&self) {
        self.report(true)
    }
    fn tray_unavailable(&self, _: ksni::Error) -> bool {
        self.report(false);
        true
    }
}

async fn serve(menu: Menu, mut menus: UnboundedReceiver<Menu>, events: UnboundedSender<Event>) {
    let item = Item {
        menu,
        events,
        host: AtomicBool::new(true),
    };
    let handle = match item.assume_sni_available(true).spawn().await {
        Ok(handle) => handle,
        Err(error) => return eprintln!("tray: {error}"),
    };
    // A host that is there from the start is not reported otherwise.
    handle.update(|item| item.report(item.host.load(SeqCst))).await;
    while let Some(menu) = menus.next().await {
        handle.update(|item| item.menu = menu).await;
    }
}

struct Tray {
    available: bool,
    menu: Menu,
}
impl gpui_kit::Global for Tray {}

pub(crate) fn available(cx: &App) -> bool {
    cx.try_global::<Tray>().is_some_and(|tray| tray.available)
}

fn light(cx: &App) -> bool {
    let gnome = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktops| desktops.split(':').any(|name| name == "GNOME"));
    !gnome && matches!(cx.window_appearance(), WindowAppearance::Light | WindowAppearance::VibrantLight)
}

/// Resolves to whether there is a host, once one shows up or none has for a while.
pub(crate) fn install(store: &Entity<Store>, cx: &mut App) -> Task<bool> {
    let (menus, queue) = mpsc::unbounded();
    let (events, received) = mpsc::unbounded();
    let host = connect(store, menus, received, cx);
    let menu = cx.global::<Tray>().menu.clone();
    cx.background_executor().spawn(serve(menu, queue, events)).detach();
    host
}

fn connect(store: &Entity<Store>, menus: UnboundedSender<Menu>, events: UnboundedReceiver<Event>, cx: &mut App) -> Task<bool> {
    let menu = Menu::new(store.read(cx), light(cx), cx);
    cx.set_global(Tray { available: false, menu });
    cx.subscribe(store, move |store, models: &Models, cx| {
        if let Some(menu) = cx.global::<Tray>().menu.next(store.read(cx), models, light(cx), cx) {
            let _ = menus.unbounded_send(menu.clone());
            cx.global_mut::<Tray>().menu = menu
        }
    })
    .detach();
    let (found, host) = oneshot::channel();
    let store = store.clone();
    cx.spawn(async move |cx| {
        let mut found = Some(found);
        // The item holds the other end; once its service is gone, so is the tray.
        let mut events = events.chain(stream::iter([Event::Host(false)]));
        while let Some(event) = events.next().await {
            if event == Event::Host(true)
                && let Some(found) = found.take()
            {
                let _ = found.send(());
            }
            cx.update(|cx| handle(event, &store, cx))
        }
    })
    .detach();
    let late = cx.background_executor().timer(PATIENCE);
    cx.background_executor()
        .spawn(async move { matches!(select(host, Box::pin(late)).await, Either::Left((Ok(()), _))) })
}

fn handle(event: Event, store: &Entity<Store>, cx: &mut App) {
    let show = |cx: &mut App| main_window::with(cx, |w, cx| crate::shell::raise(None, w, cx));
    match event {
        Event::Host(available) => {
            let lost = cx.update_global(|tray: &mut Tray, _| std::mem::replace(&mut tray.available, available)) && !available;
            if lost && main_window::closed(cx).is_some() {
                show(cx)
            }
        }
        Event::Act(Action::Open) => show(cx),
        Event::Act(Action::Lock) => {
            let core = store.read(cx).core().clone();
            cx.spawn(async move |_| core.lock().await).detach()
        }
        Event::Act(Action::Quit) => crate::quit::exit(cx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::main_window::tests::{show, start};
    use futures::executor::block_on;
    use gpui_kit::TestAppContext;
    use ksni::Tray as _;
    use rokan_app::app::BootScreen;
    use std::{collections::HashMap, sync::Mutex};
    use zbus::{Connection, OwnedVariant, Proxy, connection::Builder, object_server::SignalEmitter};

    type Ends = (UnboundedSender<Event>, UnboundedReceiver<Menu>, Task<bool>);

    /// The tray without a bus: the test takes the place of the item.
    fn wire(store: &Entity<Store>, cx: &mut TestAppContext) -> Ends {
        let (menus, queue) = mpsc::unbounded();
        let (events, received) = mpsc::unbounded();
        let host = cx.update(|cx| connect(store, menus, received, cx));
        (events, queue, host)
    }

    #[gpui_kit::test]
    fn a_host_that_goes_brings_the_window_back(cx: &mut TestAppContext) {
        let store = start(cx);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let (events, _menus, _host) = wire(&store, cx);
        let mut main = show(&store, cx);
        core.sessions().open_local();
        crate::bridge::wait_until(cx, |_| core.tray().state().busy);
        let send = |host, cx: &mut TestAppContext| {
            events.unbounded_send(Event::Host(host)).unwrap();
            cx.run_until_parked();
            assert_eq!(cx.read(available), host);
        };
        send(true, cx);
        send(false, cx);
        assert_eq!(cx.windows().len(), 1);
        send(true, cx);
        main.update(crate::shell::close);
        cx.run_until_parked();
        assert!(cx.windows().is_empty());
        send(true, cx);
        assert!(cx.windows().is_empty());
        send(false, cx);
        crate::bridge::wait_until(cx, |cx| cx.windows().len() == 1);
        assert_eq!(core.sessions().state().sessions.len(), 1);

        let mut main = show(&store, cx);
        send(true, cx);
        main.update(crate::shell::close);
        cx.run_until_parked();
        assert!(cx.windows().is_empty());
        drop(events); // the service ended
        crate::bridge::wait_until(cx, |cx| cx.windows().len() == 1);
        assert!(!cx.read(available));
        core.shutdown()
    }

    #[gpui_kit::test]
    fn a_hidden_start_waits_for_a_host_then_gives_up(cx: &mut TestAppContext) {
        for found in [true, false] {
            let store = start(cx);
            let (events, _menus, host) = wire(&store, cx);
            events.unbounded_send(Event::Host(false)).unwrap();
            let waited = cx.foreground_executor().spawn(host);
            cx.run_until_parked();
            assert!(!waited.is_ready() && cx.windows().is_empty(), "no host yet");
            if found {
                events.unbounded_send(Event::Host(true)).unwrap()
            } else {
                cx.executor().advance_clock(PATIENCE)
            }
            cx.run_until_parked();
            assert!(waited.is_ready());
            assert_eq!(block_on(waited), found);
            assert!(cx.windows().is_empty());
            store.read_with(cx, |s, _| s.core().shutdown())
        }
        let store = start(cx);
        let (events, _menus, host) = wire(&store, cx);
        drop(events);
        cx.run_until_parked();
        assert!(!block_on(host), "no session bus");
        store.read_with(cx, |s, _| s.core().shutdown())
    }

    #[gpui_kit::test]
    fn the_menu_opens_locks_and_sends_only_changes(cx: &mut TestAppContext) {
        let store = start(cx);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let (events, mut menus, _host) = wire(&store, cx);
        events.unbounded_send(Event::Host(true)).unwrap();
        events.unbounded_send(Event::Act(Action::Open)).unwrap();
        crate::bridge::wait_until(cx, |cx| {
            cx.windows().len() == 1 && store.read_with(cx, |s, _| s.boot().screen == BootScreen::Shell)
        });
        block_on(core.set_password(None, "temporary-password".into())).unwrap();
        crate::bridge::wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().lock.password));
        events.unbounded_send(Event::Act(Action::Lock)).unwrap();
        crate::bridge::wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().lock.locked));
        let mut last = None;
        while let Ok(menu) = menus.try_recv() {
            assert_ne!(Some(&menu), last.as_ref());
            last = Some(menu)
        }
        assert_eq!(last.unwrap().rows.len(), 3);
        core.shutdown()
    }

    #[test]
    fn labels_keep_their_underscores_and_icons_their_ink() {
        let mut menu = sample(false);
        menu.rows = vec![Row::Text("web_01 · CPU 3%".into())];
        let (events, _) = mpsc::unbounded();
        let mut item = Item {
            menu,
            events,
            host: AtomicBool::new(true),
        };
        let MenuItem::Standard(row) = &item.menu()[0] else { panic!() };
        assert_eq!((&*row.label, row.enabled), ("web__01 · CPU 3%", false));
        for (light, ink) in [(true, 0), (false, 255)] {
            item.menu.light = light;
            for icon in item.icon_pixmap() {
                assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
                assert!(icon.data.as_chunks::<4>().0.iter().all(|px| px[1..] == [ink; 3]));
                assert!(icon.data.as_chunks::<4>().0.iter().any(|px| px[0] > 128));
            }
        }
    }

    fn sample(password: bool) -> Menu {
        let mut app = gpui_kit::TestAppContext::single();
        let store = crate::bridge::loaded_hosts(&mut app, rokan_app::backend::mock::MockScenario::Populated { connections: 1, groups: 1 });
        let core = store.read_with(&app, |s, _| s.core().clone());
        if password {
            block_on(core.set_password(None, "temporary-password".into())).unwrap();
            crate::bridge::wait_until(&mut app, |cx| store.read_with(cx, |s, _| s.boot().lock.password));
        }
        let menu = store.read_with(&app, |s, cx| Menu::new(s, true, cx));
        core.shutdown();
        menu
    }

    struct Watcher {
        items: Mutex<UnboundedSender<String>>,
        host: AtomicBool,
    }
    #[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
    impl Watcher {
        fn register_status_notifier_item(&self, service: &str) {
            self.items.lock().unwrap().unbounded_send(service.into()).unwrap()
        }
        #[zbus(property)]
        fn is_status_notifier_host_registered(&self) -> bool {
            self.host.load(SeqCst)
        }
        #[zbus(signal)]
        async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
        #[zbus(signal)]
        async fn status_notifier_host_unregistered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    }

    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    const MENU: &str = "com.canonical.dbusmenu";

    async fn watcher(host: bool) -> (Connection, UnboundedReceiver<String>) {
        let (items, registered) = mpsc::unbounded();
        let watcher = Watcher {
            items: Mutex::new(items),
            host: AtomicBool::new(host),
        };
        let bus = Builder::session().serve_at("/StatusNotifierWatcher", watcher).build().await.unwrap();
        bus.request_name(WATCHER).await.unwrap();
        (bus, registered)
    }

    type Node = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

    async fn labels(menu: &Proxy<'_>) -> Vec<(i32, String)> {
        let (_, root): (u32, Node) = menu.call("GetLayout", &(0, -1, Vec::<&str>::new())).await.unwrap();
        let rows = root.2.into_iter().map(|row| Node::try_from(row).unwrap());
        rows.filter_map(|(id, mut row, _)| Some((id, String::try_from(row.remove("label")?).unwrap())))
            .collect()
    }

    /// `dbus-run-session -- cargo test --manifest-path desktop/Cargo.toml -- --ignored --test-threads=1 session_bus`
    #[test]
    #[ignore = "needs a session bus of its own"]
    fn session_bus_item_registers_updates_and_follows_the_host() {
        let first = sample(true);
        block_on(async {
            let (menus, queue) = mpsc::unbounded();
            let (events, mut received) = mpsc::unbounded();
            let item = std::thread::spawn({
                let first = first.clone();
                move || block_on(serve(first, queue, events))
            });
            assert_eq!(received.next().await, Some(Event::Host(false)), "no watcher");
            let (bus, mut registered) = watcher(true).await;
            while received.next().await != Some(Event::Host(true)) {}
            let service = registered.next().await.unwrap();
            let menu = Proxy::new(&bus, &*service, "/MenuBar", MENU).await.unwrap();
            let shown = labels(&menu).await;
            let wanted = |menu: &Menu| {
                let label = |row: &Row| match row {
                    Row::Separator => None,
                    Row::Text(label) | Row::Item { label, .. } => Some(label.replace('_', "__")),
                };
                menu.rows.iter().filter_map(label).collect::<Vec<_>>()
            };
            assert_eq!(shown.iter().map(|(_, label)| label.clone()).collect::<Vec<_>>(), wanted(&first));

            let click = async |id: i32| menu.call::<_, _, ()>("Event", &(id, "clicked", zbus::Variant::from(0), 0u32)).await.unwrap();
            for (row, action) in [(0, Action::Open), (shown.len() - 2, Action::Lock), (shown.len() - 1, Action::Quit)] {
                click(shown[row].0).await;
                assert_eq!(received.next().await, Some(Event::Act(action)));
            }
            let sni = Proxy::new(&bus, &*service, "/StatusNotifierItem", "org.kde.StatusNotifierItem").await.unwrap();
            sni.call::<_, _, ()>("Activate", &(0, 0)).await.unwrap();
            assert_eq!(received.next().await, Some(Event::Act(Action::Open)));

            let mut layouts = menu.receive_signal("LayoutUpdated").await.unwrap();
            let mut props = menu.receive_signal("ItemsPropertiesUpdated").await.unwrap();
            let mut next = first.clone();
            next.rows.insert(2, Row::Text("one more".into()));
            menus.unbounded_send(next.clone()).unwrap();
            select(layouts.next(), props.next()).await;
            assert_eq!(labels(&menu).await.into_iter().map(|(_, label)| label).collect::<Vec<_>>(), wanted(&next));

            bus.object_server()
                .interface::<_, Watcher>("/StatusNotifierWatcher")
                .await
                .unwrap()
                .get()
                .await
                .host
                .store(false, SeqCst);
            Watcher::status_notifier_host_unregistered(&SignalEmitter::new(&bus, "/StatusNotifierWatcher").unwrap())
                .await
                .unwrap();
            assert_eq!(received.next().await, Some(Event::Host(false)), "the host went");
            bus.object_server()
                .interface::<_, Watcher>("/StatusNotifierWatcher")
                .await
                .unwrap()
                .get()
                .await
                .host
                .store(true, SeqCst);
            Watcher::status_notifier_host_registered(&SignalEmitter::new(&bus, "/StatusNotifierWatcher").unwrap())
                .await
                .unwrap();
            assert_eq!(received.next().await, Some(Event::Host(true)), "it is back");
            bus.release_name(WATCHER).await.unwrap();
            assert_eq!(received.next().await, Some(Event::Host(false)), "the watcher went");
            drop(menus);
            item.join().unwrap();
        })
    }
}
