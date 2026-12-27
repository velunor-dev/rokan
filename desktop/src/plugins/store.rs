//! What the core shows of the plugins, read once for each change: a view is made anew each time it is asked for, so nothing
//! may ask for one while it draws. The top bar and the page of a host read it from here as well.
//! Showing the page, also again after a lock, reads the hosts and looks for updates if the last look is old.
use super::*;
use crate::bridge::{Pulse, SettingsChanged};
use rokan_app::app::{AppPage, BootScreen};

pub struct PluginsStore {
    pub view: PluginsView,
    pub dialog: Option<PluginsDialog>,
    pub(super) model: Arc<Plugins>,
    pub(super) icons: HashMap<String, SharedString>,
    pub(super) reading: Option<usize>,
    pub(super) searching: bool,
    pub(super) error: Option<String>,
    shown: bool,
}

pub fn new(core: Arc<rokan_app::app::App>, pulse: Entity<Pulse>, store: &Entity<Store>, cx: &mut App) -> Entity<PluginsStore> {
    let model = core.plugins();
    cx.new(|cx| {
        cx.observe(&pulse, |s: &mut PluginsStore, _, cx| s.update(cx)).detach();
        cx.subscribe(store, |s: &mut PluginsStore, _, _: &SettingsChanged, cx| s.update(cx)).detach();
        cx.observe(store, |s: &mut PluginsStore, store, cx| {
            let boot = store.read(cx).boot();
            let shown = boot.page == AppPage::Plugins && boot.screen == BootScreen::Shell && !boot.lock.locked;
            if shown && !s.shown {
                s.error = None;
                s.model.open()
            }
            s.shown = shown
        })
        .detach();
        let mut s = PluginsStore {
            view: Default::default(),
            dialog: None,
            model,
            icons: HashMap::new(),
            reading: None,
            searching: false,
            error: None,
            shown: false,
        };
        s.update(cx);
        s
    })
}

impl PluginsStore {
    pub(super) fn update(&mut self, cx: &mut Context<Self>) {
        let (view, dialog) = (self.model.view(), self.model.dialog());
        if view == self.view && dialog == self.dialog {
            return;
        }
        let rows = view.rows.iter().map(|row| (&row.id, &row.icon));
        let detail = view.detail.iter().map(|detail| (&detail.id, &detail.icon));
        let path = |(id, svg): (&String, &Option<String>)| Some((id.clone(), crate::icons::plugin(svg.as_deref()?)));
        self.icons = rows.chain(detail).filter_map(path).collect();
        if dialogs::ticket(&self.dialog) != dialogs::ticket(&dialog) {
            self.reading = None
        }
        (self.view, self.dialog) = (view, dialog);
        cx.notify()
    }

    pub(super) fn from_file(store: &Entity<Store>, cx: &mut App) {
        let guard = crate::lock::Guard::new(store.read(cx));
        store.read(cx).features.plugins.clone().update(cx, |s, cx| {
            s.error = None;
            cx.notify();
            let picker = crate::lock::choose_file(cx);
            cx.spawn(async move |weak, cx| {
                let result = picker.await;
                guard.apply(&weak, cx, |s, cx| match result {
                    Ok(Some(path)) => s.model.open_file(path.to_string_lossy().into_owned()),
                    Ok(None) => {}
                    Err(error) => {
                        s.error = Some(error);
                        cx.notify()
                    }
                });
            })
            .detach()
        })
    }
}
