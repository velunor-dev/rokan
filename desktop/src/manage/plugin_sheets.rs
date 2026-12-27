//! Reviews retain their own ticket and content through exit. The files of a package are shown by the reader of the plugins page.
use super::*;
use crate::plugins::files::{BLOCK, Reader, Source};

pub(super) fn ticket(dialog: &Option<PluginDialog>) -> Option<u64> {
    dialog.as_ref().map(dialog_ticket)
}
fn dialog_ticket(dialog: &PluginDialog) -> u64 {
    match dialog {
        PluginDialog::Uninstall { confirm } => confirm.ticket,
        PluginDialog::Files { files } => files.ticket,
        PluginDialog::Refused { ticket, .. } => *ticket,
        PluginDialog::Action { form } => form.ticket,
    }
}
pub(super) fn wanted(m: &ManageStore, keys: &mut Vec<SheetKey>) {
    keys.extend(ticket(&m.plugins.dialog).map(SheetKey::Plugin))
}
pub(super) fn build(key: &SheetKey, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    let s = store.read(cx);
    let dialog = s.plugins.dialog.clone().filter(|dialog| *key == SheetKey::Plugin(dialog_ticket(dialog)))?;
    let ticks = match dialog {
        PluginDialog::Action { form } => return Some(plugin_form::new(store.clone(), form, w, cx)),
        PluginDialog::Files { files } => {
            let id = files.ticket;
            let (model, shown, close) = (s.model.clone(), store.clone(), store.clone());
            let source = Source {
                read: Arc::new(move |index, offset| model.plugin_file(id, index, offset, BLOCK)),
                stands: Box::new(move |cx| ticket(&shown.read(cx).plugins.dialog) == Some(id)),
                close: std::rc::Rc::new(move |cx| {
                    close.update(cx, |m, cx| {
                        m.model.close_plugin_dialog(id);
                        m.update(cx)
                    })
                }),
            };
            return Some(Reader::view(files, 0, source, w, cx));
        }
        PluginDialog::Uninstall { confirm: ref c } => [c.stop_services.on, c.remove_packages.on, c.remove_data.on],
        PluginDialog::Refused { .. } => [false; 3],
    };
    let store = store.clone();
    Some(cx.new(|_| Review { store, dialog, ticks }).into())
}
pub(super) struct Review {
    store: Entity<ManageStore>,
    dialog: PluginDialog,
    pub(super) ticks: [bool; 3],
}
impl Render for Review {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
        let theme = root.read(cx).theme();
        let m = &theme.metrics;
        let store = self.store.clone();
        let room = crate::plugins::sheet_height(w, theme);
        match &self.dialog {
            PluginDialog::Uninstall { confirm: c } => {
                let id = c.ticket;
                let [stop, packages, data] = self.ticks;
                let action = if data { &c.confirm_data } else { &c.confirm };
                let mut choices = div().flex().flex_col().gap(px(m.spacing[2])).max_h(px(room - m.h44 * 5.));
                for (i, choice) in [&c.stop_services, &c.remove_packages, &c.remove_data].into_iter().enumerate() {
                    if !choice.shown {
                        continue;
                    }
                    let checked = self.ticks[i];
                    let owner = cx.entity();
                    let control = ui::labeled_checkbox(choice.label.clone(), checked, false, ui::ButtonState::Normal, theme).on_change(move |v, _, _, cx| {
                        owner.update(cx, |s, cx| {
                            s.ticks[i] = v == base::CheckboxState::Checked;
                            cx.notify()
                        })
                    });
                    let control = if data && i == 2 { control.alert(theme) } else { control };
                    let control = div().flex().child(control);
                    let detail = div().pl(px(m.h32)).text_size(px(m.caption)).text_color(theme.color(TextTertiary));
                    choices = choices.child(div().flex_none().child(control).child(if data && i == 2 {
                        detail.child(ui::alert_text("plugins-data-warning", choice.detail.clone(), theme))
                    } else {
                        detail.child(div().debug_selector(|| "plugins-option-detail".into()).child(choice.detail.clone()))
                    }))
                }
                ui::confirm_dialog(c.title.clone(), c.message.clone(), action.clone(), true)
                    .cancel_first()
                    .detail(div().child(ui::scroll("plugins-options", choices, ui::ScrollAxis::Vertical)))
                    .build(theme, move |yes, _, cx| {
                        store.update(cx, |m, cx| m.started(m.model.answer_plugin_uninstall(id, *yes, stop, packages, data), cx))
                    })
                    .width(480. * m.scale)
            }
            PluginDialog::Refused {
                ticket,
                title,
                message,
                raw,
                action,
                refresh,
            } => {
                let (id, refresh) = (*ticket, *refresh);
                crate::plugins::refusal(title, message, raw.as_ref(), action.clone(), w, theme)
                    .build(theme, move |yes, _, cx| {
                        store.update(cx, |m, cx| {
                            if ticket_matches(m, id) {
                                m.model.close_plugin_dialog(id);
                                if *yes && refresh {
                                    m.started(m.model.refresh_plugins(), cx)
                                } else {
                                    m.update(cx)
                                }
                            }
                        })
                    })
                    .width(480. * m.scale)
            }
            _ => unreachable!(),
        }
    }
}
fn ticket_matches(m: &ManageStore, id: u64) -> bool {
    ticket(&m.plugins.dialog) == Some(id) && ticket(&m.model.plugin_dialog()) == Some(id)
}
impl Review {
    pub(super) fn matches(&self, id: u64) -> bool {
        dialog_ticket(&self.dialog) == id
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::draw,
        manage::{
            plugins::tests::{click, scene},
            tests::Scene,
        },
        shell::tests::shutdown,
        shot::finish_frames,
    };
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
    use rokan_app::{backend::mock::PluginScene as S, plugins::list::PluginCommand as C};

    fn open(cx: &mut TestAppContext, command: C) -> (Scene, &mut VisualTestContext) {
        let (s, cx) = scene(cx, S::Stopped);
        s.select("postgresql", cx);
        s.store
            .update(cx, |m, cx| m.started(m.model.run_plugin_command("postgresql".into(), command), cx));
        s.wait(cx, |m| m.model.plugin_dialog().is_some());
        finish_frames(cx);
        (s, cx)
    }
    fn loaded(s: &Scene, cx: &mut VisualTestContext) {
        crate::bridge::wait_until(cx, |cx| {
            s.shell.read_with(cx, |sh, cx| {
                sh.sheet
                    .clone()
                    .and_then(|v| v.downcast::<Reader>().ok())
                    .is_some_and(|r| r.read(cx).editor.is_some())
            })
        });
        draw(cx)
    }

    #[gpui_kit::test]
    fn uninstall_sends_the_ticks(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Uninstall);
        let Some(PluginDialog::Uninstall { confirm }) = s.core.manage().plugin_dialog() else {
            panic!()
        };
        for (i, on) in [confirm.stop_services.on, confirm.remove_packages.on, confirm.remove_data.on]
            .into_iter()
            .enumerate()
        {
            let id = gpui_kit::SharedString::from([&confirm.stop_services, &confirm.remove_packages, &confirm.remove_data][i].label.clone());
            cx.update(|w, _| assert_eq!(w.find(id.clone()).checked(), Some(on)));
            if on != (i != 0) {
                click(cx, id)
            }
        }
        click(cx, "dialog-confirm");
        s.wait(cx, |_| {
            s.core
                .mock_call_log()
                .iter()
                .any(|call| call.ends_with(" postgresql remove_packages remove_data"))
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn data_tick_changes_the_button(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Uninstall);
        let Some(PluginDialog::Uninstall { confirm }) = s.core.manage().plugin_dialog() else {
            panic!()
        };
        cx.update(|w, _| assert_eq!(w.find("dialog-cancel").focused(), Some(true)));
        for want in [confirm.confirm_data, confirm.confirm] {
            click(cx, gpui_kit::SharedString::from(confirm.remove_data.label.clone()));
            cx.update(|w, _| assert_eq!(w.find("dialog-confirm").label(), Some(want.as_str())));
        }
        cx.update(|w, cx| w.press("enter", cx));
        draw(cx);
        assert!(s.core.manage().plugin_dialog().is_none());
        assert!(s.core.manage().plugins_state().task.is_none());
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn standalone_reader_follows_arrows(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Files);
        let Some(PluginDialog::Files { files }) = s.core.manage().plugin_dialog() else {
            panic!()
        };
        cx.update(|w, cx| w.press("down", cx));
        draw(cx);
        loaded(&s, cx);
        click(cx, "plugins-copy");
        let expected = s.core.manage().plugin_file(files.ticket, files.files[1].index, 0, 65536).bytes;
        cx.update(|_, cx| assert!(cx.read_from_clipboard().unwrap().text().unwrap().as_bytes() == expected));
        click(cx, "plugins-back");
        assert!(s.core.manage().plugin_dialog().is_none());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn return_on_the_uninstall_button_never_accepts(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Uninstall);
        cx.update(|w, cx| w.press("tab", cx));
        draw(cx);
        cx.update(|w, cx| {
            assert_eq!(w.find("dialog-confirm").focused(), Some(true));
            w.press("enter", cx)
        });
        draw(cx);
        assert!(s.core.manage().plugin_dialog().is_none());
        assert!(s.core.manage().plugins_state().task.is_none());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn old_confirmation_cannot_answer_a_new_ticket(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Uninstall);
        let m = s.core.manage();
        let old = ticket(&m.plugin_dialog()).unwrap();
        cx.update(|w, cx| {
            m.close_plugin_dialog(old);
            m.run_plugin_command("postgresql".into(), C::Uninstall);
            let new = ticket(&m.plugin_dialog()).unwrap();
            assert_ne!(old, new);
            w.click("dialog-confirm", cx);
            assert_eq!(ticket(&m.plugin_dialog()), Some(new));
        });
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn hiding_to_tray_ends_review(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Uninstall);
        cx.update(crate::shell::hide);
        finish_frames(cx);
        assert!(s.core.manage().plugin_dialog().is_none());
        assert!(s.shell.read_with(cx, |sh, _| sh.sheet.is_none() && sh.underlays.is_empty()));
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn removal_options_start_at_the_left_edge(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Uninstall);
        let Some(PluginDialog::Uninstall { confirm }) = s.core.manage().plugin_dialog() else {
            panic!()
        };
        let edge = cx.update(|w, _| w.find(gpui_kit::SharedString::from(confirm.remove_data.label)).bounds().left());
        assert_eq!(cx.debug_bounds("checkbox-mark").unwrap().left(), edge + px(4.));
        assert_eq!(
            cx.debug_bounds("checkbox-label").unwrap().left(),
            cx.debug_bounds("plugins-option-detail").unwrap().left()
        );
        shutdown(&s.root, cx)
    }
}
