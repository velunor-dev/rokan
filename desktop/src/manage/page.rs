//! Mirrors RokanViews/Manage/ManagePage.swift.
//! Section fields are created after the store notifies, without a notify of their own, so the page asks for another
//! frame once they exist; a frame drawn between the store's change and this observer would otherwise keep showing
//! the section without them.
use super::*;
pub fn page(root: Entity<Store>, w: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        let scheduled = std::rc::Rc::new(std::cell::Cell::new(false));
        cx.observe_in(&root.read(cx).features.manage.clone(), w, move |page: &mut Page, store, w, cx| {
            let m = store.read(cx);
            if m.snapshot.status == ManageStatus::Available {
                match m.section() {
                    ManageSection::Plugins if m.plugins.pending_output && !scheduled.replace(true) => {
                        let scheduled = scheduled.clone();
                        let store = store.clone();
                        w.on_next_frame(move |_, cx| {
                            scheduled.set(false);
                            store.update(cx, |m, cx| m.read_plugin_output(cx))
                        });
                    }
                    ManageSection::Services => services::inputs(&store, w, cx),
                    ManageSection::Cron => cron::inputs(&store, w, cx),
                    ManageSection::Certs => certs::inputs(&page.0, &store, w, cx),
                    ManageSection::Logs => logs::inputs(&page.0, &store, w, cx),
                    _ => {}
                }
                cx.notify()
            }
        })
        .detach();
        Page(root)
    })
    .into()
}
struct Page(Entity<Store>);
impl Render for Page {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = self.0.read(cx);
        let store = root.features.manage.clone();
        let m = store.read(cx);
        let mut body = div().size_full().flex().flex_col().bg(root.theme().color(Background));
        if m.snapshot.status == ManageStatus::Available {
            use ManageSection::*;
            let current = m.section();
            let motion = root.theme().motion;
            body = body.opacity(ui::motion::swap("manage-section", current, motion, w, cx));
            let (toolbar, section): SectionViews<common::ManageToolbar, AnyElement> = match current {
                Services => (services::State::toolbar, services::page),
                Cron => (cron::State::toolbar, cron::page),
                Logs => (logs::State::toolbar, logs::page),
                Firewall => (firewall::State::toolbar, firewall::page),
                Security => (|_, _, _| Default::default(), security::page),
                Sites => (sites::State::toolbar, sites::page),
                Certs => (certs::State::toolbar, certs::page),
                Plugins => (plugins::State::toolbar, plugins::page),
            };
            let toolbar = toolbar(&self.0, w, cx);
            let theme = self.0.read(cx).theme();
            body = body.child(toolbar.view(&store, theme, w, cx));
            body = body.child(div().flex_1().min_h_0().child(section(&store, w, cx)));
        } else {
            body = body.child(state::view(root, cx));
        }
        body
    }
}
