//! Reviews retain their own ticket and content through exit. Only the countdown of that ticket can change.
//! The file list is sorted for display. Pass its model index, never its position, to the byte reader.
use super::*;
use gpui_kit::{FocusHandle, Role};
use rokan_app::plugins::confirm::{PluginConfirm, PluginFiles};
use ui::{ButtonKind, ControlSize};

pub(super) fn ticket(dialog: &Option<PluginDialog>) -> Option<u64> {
    dialog.as_ref().map(dialog_ticket)
}
fn dialog_ticket(dialog: &PluginDialog) -> u64 {
    match dialog {
        PluginDialog::Install { confirm } => confirm.ticket,
        PluginDialog::Uninstall { confirm } => confirm.ticket,
        PluginDialog::Files { files } => files.ticket,
        PluginDialog::Refused { ticket, .. } => *ticket,
        PluginDialog::Action { form } => form.ticket,
    }
}
pub(super) fn wanted(m: &ManageStore, keys: &mut Vec<SheetKey>) {
    let s = &m.plugins;
    if let Some(ticket) = ticket(&s.dialog) {
        if !matches!(s.dialog, Some(PluginDialog::Files { .. })) {
            keys.push(SheetKey::Plugin(ticket))
        }
        if s.reading.is_some() || matches!(s.dialog, Some(PluginDialog::Files { .. })) {
            keys.push(SheetKey::PluginFiles(ticket))
        }
    }
}
pub(super) fn build(key: &SheetKey, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    let s = &store.read(cx).plugins;
    let id = ticket(&s.dialog)?;
    let dialog = s.dialog.as_ref()?;
    match key {
        SheetKey::Plugin(n) if *n == id => {
            if let PluginDialog::Action { form } = dialog {
                return Some(plugin_form::new(store.clone(), form.clone(), w, cx));
            }
            let ticks = match dialog {
                PluginDialog::Uninstall { confirm: c } => [c.stop_services.on, c.remove_packages.on, c.remove_data.on],
                _ => [false; 3],
            };
            let dialog = dialog.clone();
            Some(
                cx.new(|cx| {
                    if matches!(dialog, PluginDialog::Install { .. }) {
                        cx.observe(store, |r: &mut Review, store, cx| {
                            if let PluginDialog::Install { confirm: c } = &mut r.dialog
                                && let Some(PluginDialog::Install { confirm: next }) = &store.read(cx).plugins.dialog
                                && c.ticket == next.ticket
                                && (c.action != next.action || c.ready != next.ready || c.footer != next.footer)
                            {
                                c.action.clone_from(&next.action);
                                c.footer.clone_from(&next.footer);
                                c.ready = next.ready;
                                cx.notify()
                            }
                        })
                        .detach()
                    }
                    Review {
                        store: store.clone(),
                        dialog,
                        ticks,
                        ports: vec![],
                    }
                })
                .into(),
            )
        }
        SheetKey::PluginFiles(n) if *n == id => {
            let (files, index, stacked) = match dialog {
                PluginDialog::Install { confirm } => (confirm.files.clone(), s.reading?, true),
                PluginDialog::Files { files } => (files.clone(), 0, false),
                _ => return None,
            };
            Some(
                cx.new(|cx| {
                    let mut reader = Reader {
                        store: store.clone(),
                        files,
                        index,
                        editor: None,
                        loading: None,
                        stacked,
                        focus: cx.focus_handle(),
                        scroll: Default::default(),
                    };
                    reader.scroll.scroll_to_item(index);
                    reader.load(w, cx);
                    cx.observe(store, |r, store, cx| {
                        let m = store.read(cx);
                        if ticket(&m.plugins.dialog) != Some(r.files.ticket) || r.stacked && m.plugins.reading.is_none() {
                            r.loading = None
                        }
                    })
                    .detach();
                    reader
                })
                .into(),
            )
        }
        _ => None,
    }
}
pub(super) struct Review {
    store: Entity<ManageStore>,
    dialog: PluginDialog,
    pub(super) ticks: [bool; 3],
    ports: Vec<u32>,
}
pub(super) fn width(w: &Window, t: &Theme, target: f32) -> f32 {
    (target * t.metrics.scale).min(f32::from(w.viewport_size().width) - 2. * t.metrics.spacing[3])
}
pub(super) fn height(w: &Window, t: &Theme) -> f32 {
    f32::from(w.viewport_size().height) - t.metrics.spacing[4] * 4.
}
impl Render for Review {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
        let theme = root.read(cx).theme();
        let m = &theme.metrics;
        let store = self.store.clone();
        let room = height(w, theme);
        match &self.dialog {
            PluginDialog::Install { confirm: c } => {
                self.install(c, room, theme, cx)
                    .width(width(w, theme, if c.wide { ui::FORM_MEDIUM } else { ui::FORM_SMALL }))
            }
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
                let mut dialog = ui::confirm_dialog(title.clone(), message.clone(), action.clone(), false).single();
                if let Some(text) = raw {
                    dialog = dialog.detail(
                        div().child(ui::scroll(
                            "refusal",
                            div()
                                .max_h(px(room - m.h44 * 5.))
                                .font_family(theme.terminal_family.clone())
                                .text_size(px(m.caption))
                                .child(base::SelectableText::new("refusal-text", text.clone())),
                            ui::ScrollAxis::Vertical,
                        )),
                    )
                }
                dialog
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
    fn install(&self, c: &PluginConfirm, room: f32, theme: &Theme, cx: &Context<Self>) -> ui::Modal {
        let m = &theme.metrics;
        let id = c.ticket;
        let mut facts = div().flex().flex_wrap().gap(px(m.spacing[5]));
        for f in &c.facts {
            facts = facts.child(
                div()
                    .max_w_full()
                    .child(div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(f.label.clone()))
                    .child(
                        div()
                            .when(f.mono, |e| e.font_family(theme.terminal_family.clone()))
                            .when(f.warn, |e| e.text_color(theme.color(StatusWarn)))
                            .child(f.text.clone()),
                    )
                    .children(f.note.clone()),
            )
        }
        let mut fields = div()
            .flex()
            .flex_col()
            .text_size(px(m.body))
            .line_height(px(m.h20))
            .text_color(theme.color(Text))
            .gap(px(m.spacing[3]))
            .child(facts.flex_none());
        let heading = |title: String| ui::fact_heading(title, theme);
        if !c.warnings.is_empty() {
            let mut warnings = div()
                .flex()
                .flex_col()
                .gap(px(m.spacing[1]))
                .flex_none()
                .rounded(px(m.radius))
                .bg(theme.color(StatusWarn).opacity(0.08))
                .p(px(m.spacing[2]));
            for warning in &c.warnings {
                warnings = warnings.child(
                    div()
                        .flex()
                        .gap(px(m.spacing[2]))
                        .child(icon(Glyph::Warning, px(m.icon), theme.color(StatusWarn)))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .child(heading(warning.message.clone()).text_color(theme.color(StatusWarn)))
                                .children(warning.detail.clone()),
                        ),
                )
            }
            fields = fields.child(
                warnings
                    .id("plugins-warning")
                    .role(Role::Alert)
                    .when_some(c.spoken.clone(), |e, text| e.aria_label(text)),
            );
        }
        if !c.effects.is_empty() {
            let effects = c
                .effects
                .iter()
                .map(|f| ui::fact(f.label.clone(), f.text.clone()).note(f.note.clone()).mono(f.mono).warn(f.warn));
            fields = fields.child(ui::fact_sections([(c.effects_title.clone(), effects.collect())], 128., theme))
        }
        if !c.ports.is_empty() {
            let mut ports = div().flex_none().child(heading(t("plugin-view-ports")));
            for p in &c.ports {
                let index = p.index;
                let owner = cx.entity();
                let check = ui::labeled_checkbox(t("plugin-view-open-port"), self.ports.contains(&index), false, ui::ButtonState::Normal, theme).on_change(
                    move |value, _, _, cx| {
                        owner.update(cx, |s, cx| {
                            s.ports.retain(|i| *i != index);
                            if value == base::CheckboxState::Checked {
                                s.ports.push(index)
                            }
                            cx.notify()
                        })
                    },
                );
                ports = ports.child(
                    div()
                        .id(("port", index as usize))
                        .flex()
                        .items_center()
                        .min_h(px(m.h32))
                        .gap(px(m.spacing[2]))
                        .child(div().font_family(theme.terminal_family.clone()).child(p.detail.clone()))
                        .child(div().flex_1().text_color(theme.color(TextTertiary)).child(p.label.clone()))
                        .when(p.offered, |e| e.child(check.description(p.detail.clone()))),
                )
            }
            fields = fields.child(ports.children(c.ports_note.clone()))
        }
        if c.wide {
            let mut files = div().flex_none().child(
                div()
                    .flex()
                    .gap(px(m.spacing[1]))
                    .child(heading(t("plugin-view-files")))
                    .child(div().text_color(theme.color(TextTertiary)).child(c.files_note.clone())),
            );
            for (i, f) in c.files.files.iter().enumerate() {
                let owner = self.store.clone();
                let view = ui::button(t("plugin-view-file"), ButtonKind::Text, ControlSize::Compact)
                    .id(("plugins-view", i))
                    .on_click(move |_, _, cx| {
                        owner.update(cx, |m, cx| {
                            if ticket_matches(m, id) {
                                m.plugins.reading = Some(i);
                                cx.notify()
                            }
                        })
                    })
                    .build(theme)
                    .description(f.path.clone());
                files = files.child(
                    ui::panel_table_row(false, false, theme)
                        .px_0()
                        .gap(px(m.spacing[2]))
                        .child(div().w(px(112. * m.scale)).font_family(theme.terminal_family.clone()).child(f.path.clone()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(m.caption))
                                .text_color(theme.color(TextSecondary))
                                .child(f.role.clone()),
                        )
                        .when_some(f.mark.clone(), |e, mark| {
                            e.child(div().text_color(theme.color(if f.changed { StatusWarn } else { TextTertiary })).child(mark))
                        })
                        .child(
                            div()
                                .w(px(m.h56))
                                .text_right()
                                .text_size(px(m.caption))
                                .text_color(theme.color(TextTertiary))
                                .child(f.size.clone()),
                        )
                        .child(view),
                );
            }
            fields = fields.child(files);
        }
        let fields = ui::scroll(
            "plugins-review",
            fields.max_h(px(room - m.h56 - m.editor_footer_height - 2. * m.spacing[3] - 2. * m.separator)),
            ui::ScrollAxis::Vertical,
        );
        let store = self.store.clone();
        let cancel = move |_: &bool, _: &mut Window, cx: &mut App| store.update(cx, |m, cx| m.started(m.model.answer_plugin_install(id, false, vec![]), cx));
        let close = cancel.clone();
        let store = self.store.clone();
        let ports = self.ports.clone();
        let actions = ui::actions_row(theme)
            .child(
                div()
                    .flex_1()
                    .id("plugins-ready")
                    .when(c.ready, |e| e.role(Role::Status).aria_label(t("plugin-view-ready")))
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextTertiary))
                    .children(c.footer.clone()),
            )
            .child(
                ui::button(t("ui-cancel"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("plugins-cancel")
                    .on_click(move |_, w, cx| close(&false, w, cx))
                    .build(theme)
                    .initial(),
            )
            .child(
                ui::button(c.action.clone(), ButtonKind::Primary, ControlSize::Regular)
                    .id("plugins-confirm")
                    .disabled(!c.ready)
                    .on_click(move |_, _, cx| store.update(cx, |m, cx| m.started(m.model.answer_plugin_install(id, true, ports.clone()), cx)))
                    .no_return()
                    .build(theme)
                    .spoken(c.spoken_action.clone().into()),
            );
        ui::form_dialog(c.title.clone(), None, fields, actions, theme, cancel)
    }
}
pub(super) struct Reader {
    store: Entity<ManageStore>,
    files: PluginFiles,
    index: usize,
    pub(super) editor: Option<Entity<base::input::EditorState>>,
    loading: Option<gpui_kit::Task<()>>,
    stacked: bool,
    focus: FocusHandle,
    scroll: gpui_kit::ScrollHandle,
}
async fn file_text(mut read: impl AsyncFnMut(u64) -> OutputBlock) -> String {
    let mut bytes = vec![];
    let mut offset = 0;
    loop {
        let block = read(offset).await;
        if block.bytes.is_empty() {
            break;
        }
        offset = block.next;
        bytes.extend(block.bytes)
    }
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}
impl Reader {
    fn load(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let id = self.files.ticket;
        let index = self.files.files[self.index].index;
        let model = self.store.read(cx).model.clone();
        self.editor = None;
        self.loading = Some(cx.spawn_in(w, async move |weak, cx| {
            let executor = cx.background_executor().clone();
            let text = file_text(async |offset| {
                let model = model.clone();
                executor.spawn(async move { model.plugin_file(id, index, offset, 65536) }).await
            })
            .await;
            let _ = weak.update_in(cx, |r, w, cx| {
                let row = &r.files.files[r.index];
                if row.index == index && r.files.ticket == id && ticket_matches(r.store.read(cx), id) {
                    r.editor = Some(ui::code_editor::reader_state(row.path.clone(), text, w, cx));
                    cx.notify()
                }
            });
        }));
    }

    fn select(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.index != index {
            self.index = index;
            self.load(w, cx);
            cx.notify()
        }
        self.focus.focus(w, cx)
    }
}
#[derive(IntoElement)]
struct InitialFile(FocusHandle);
impl RenderOnce for InitialFile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .children(ui::first_input(self.0.clone(), true, move |w, cx| self.0.focus(w, cx), cx))
    }
}
impl Render for Reader {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
        let theme = root.read(cx).theme();
        let m = &theme.metrics;
        let mut list = div()
            .flex_none()
            .h_full()
            .w(px(200. * m.scale))
            .p(px(m.spacing[1]))
            .border_r(px(m.separator))
            .border_color(theme.color(Hairline));
        for (i, f) in self.files.files.iter().enumerate() {
            let current = i == self.index;
            let owner = cx.entity();
            list = list.child(
                ui::selectable(ui::control(("plugins-file", i), f.path.clone(), theme), current, ui::RowKind::Nav, theme)
                    .when(current, |e| e.track_focus(&self.focus).child(InitialFile(self.focus.clone())))
                    .focusable(current)
                    .w_full()
                    .h(px(m.h32))
                    .rounded(px(m.radius))
                    .px(px(m.spacing[2]))
                    .gap(px(m.spacing[1]))
                    .child(
                        ui::clipped("path", f.path.clone(), theme)
                            .flex_1()
                            .min_w_0()
                            .font_family(theme.terminal_family.clone())
                            .text_ellipsis_middle(),
                    )
                    .child(div().text_size(px(m.caption)).text_color(theme.color(TextSecondary)).child(f.size.clone()))
                    .on_click(move |_, w, cx| owner.update(cx, |s, cx| s.select(i, w, cx))),
            )
        }
        let list = ui::scroll("plugins-reader-files", list, ui::ScrollAxis::Vertical).handle(&self.scroll);
        let fields = div()
            .flex()
            .mx(-px(m.spacing[4]))
            .my(-px(m.spacing[3]))
            .h(px(
                (height(w, theme).min(720. * m.scale) - m.h56 - m.editor_footer_height - m.separator * 2.).max(0.)
            ))
            .child(list)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when_some(self.editor.as_ref(), |e, editor| e.child(ui::code_editor(editor, theme))),
            )
            .on_key_down(cx.listener(|s, e, w, cx| {
                if let Some(i) = ui::arrows(Some(s.index), s.files.files.len()).reveal(&s.scroll).key(e, w, cx) {
                    s.select(i, w, cx)
                }
            }));
        let store = self.store.clone();
        let id = self.files.ticket;
        let stacked = self.stacked;
        let close = move |_: &bool, _: &mut Window, cx: &mut App| {
            store.update(cx, |m, cx| {
                if !ticket_matches(m, id) {
                    return;
                }
                if stacked {
                    m.plugins.reading = None;
                    cx.notify()
                } else {
                    m.model.close_plugin_dialog(id);
                    m.update(cx)
                }
            })
        };
        let back = close.clone();
        let editor = self.editor.clone();
        let actions = ui::actions_row(theme)
            .child(
                div()
                    .flex_1()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextSecondary))
                    .child(self.files.footer.clone()),
            )
            .child(
                ui::button(t("ui-terminal-copy"), ButtonKind::Text, ControlSize::Regular)
                    .id("plugins-copy")
                    .icon(Glyph::Copy)
                    .disabled(editor.is_none())
                    .on_click(move |_, _, cx| {
                        if let Some(editor) = &editor {
                            ui::clipboard::copy(ui::input_value(editor, cx).to_string(), cx)
                        }
                    })
                    .build(theme),
            )
            .child(
                ui::button(t("ui-lock-back"), ButtonKind::Primary, ControlSize::Regular)
                    .id("plugins-back")
                    .on_click(move |_, w, cx| back(&true, w, cx))
                    .build(theme),
            );
        ui::form_dialog(self.files.title.clone(), None, fields, actions, theme, close).width(width(w, theme, ui::FORM_READER))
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
        let (s, cx) = scene(cx, if command == C::Install { S::None } else { S::Stopped });
        s.store
            .update(cx, |m, cx| m.started(m.model.run_plugin_command("postgresql".into(), command), cx));
        s.wait(cx, |m| m.model.plugin_dialog().is_some());
        finish_frames(cx);
        (s, cx)
    }
    fn ready(s: &Scene, cx: &mut VisualTestContext) {
        s.wait(cx, |m| matches!(&m.plugins.dialog,Some(PluginDialog::Install{confirm}) if confirm.ready));
        s.store.update(cx, |m, cx| m.update(cx));
        draw(cx);
    }
    #[gpui_kit::test]
    fn confirm_is_disabled_until_ready(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Install);
        cx.update(|w, _| assert_eq!(w.find("plugins-confirm").disabled(), Some(true)));
        ready(&s, cx);
        cx.update(|w, _| assert_ne!(w.find("plugins-confirm").disabled(), Some(true)));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn return_does_not_install(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Install);
        ready(&s, cx);
        cx.update(|w, cx| {
            assert_eq!(w.find("plugins-cancel").focused(), Some(true));
            w.press("enter", cx)
        });
        draw(cx);
        assert!(s.core.manage().plugin_dialog().is_none());
        assert!(s.core.manage().plugins_state().rows.iter().all(|r| !r.tab));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn ports_start_unticked_and_are_sent(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::None);
        click(cx, "plugins-action-redis");
        finish_frames(cx);
        let id = gpui_kit::SharedString::from(t("plugin-view-open-port"));
        cx.update(|w, _| assert_eq!(w.find(id.clone()).checked(), Some(false)));
        click(cx, id.clone());
        ready(&s, cx);
        cx.update(|w, _| assert_eq!(w.find(id.clone()).checked(), Some(true)));
        click(cx, "plugins-confirm");
        assert!(s.core.manage().plugin_dialog().is_none());
        s.wait(cx, |_| s.core.mock_call_log().iter().any(|call| call.ends_with("manage.guarded_apply")));
        shutdown(&s.root, cx)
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
    fn reader_shows_the_whole_file_and_returns_focus(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Install);
        let view = ("plugins-view", 0usize);
        click(cx, view);
        finish_frames(cx);
        loaded(&s, cx);
        cx.update(|w, cx| {
            w.click("plugins-copy", cx);
        });
        let Some(PluginDialog::Install { confirm }) = s.core.manage().plugin_dialog() else {
            panic!()
        };
        let f = &confirm.files.files[0];
        let bytes = s.core.manage().plugin_file(confirm.ticket, f.index, 0, 65536).bytes;
        assert!(!bytes.is_empty());
        cx.update(|w, cx| {
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap().as_bytes(), bytes);
            w.press("escape", cx)
        });
        finish_frames(cx);
        cx.update(|w, _| assert_eq!(w.find(view).focused(), Some(true)));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn withdrawn_ticket_closes_dialog_and_reader(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Install);
        click(cx, ("plugins-view", 0usize));
        finish_frames(cx);
        cx.update(|w, _| assert!(w.try_find("plugins-copy").is_some()));
        let Some(PluginDialog::Install { confirm }) = s.core.manage().plugin_dialog() else {
            panic!()
        };
        s.store.update(cx, |m, cx| {
            m.model.close_plugin_dialog(confirm.ticket);
            m.update(cx)
        });
        finish_frames(cx);
        cx.update(|w, _| {
            assert!(w.try_find("plugins-copy").is_none());
            assert!(w.try_find("plugins-confirm").is_none())
        });
        shutdown(&s.root, cx)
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
    fn refusal_has_one_button(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::Refused);
        for refresh in [false, true] {
            if refresh {
                click(cx, "plugins-action-redis");
                finish_frames(cx);
                ready(&s, cx);
                click(cx, "plugins-confirm");
            } else {
                s.store.update(cx, |m, cx| m.started(m.model.open_plugin_file("missing.tar.gz".into()), cx));
            }
            s.wait(cx, |m| matches!(m.plugins.dialog, Some(PluginDialog::Refused { .. })));
            finish_frames(cx);
            assert!(matches!(s.core.manage().plugin_dialog(), Some(PluginDialog::Refused{refresh:r,..}) if r==refresh));
            cx.update(|w, _| assert!(w.try_find("dialog-cancel").is_none()));
            click(cx, "dialog-confirm");
            assert!(s.core.manage().plugin_dialog().is_none());
            finish_frames(cx);
        }
        s.wait(cx, |m| m.plugins.pane.rows.iter().any(|r| r.id == "redis" && r.tab));
        shutdown(&s.root, cx)
    }

    #[test]
    fn reader_continues_through_short_blocks_and_split_characters() {
        let bytes = "a".repeat(65535) + "文件";
        let mut offsets = vec![];
        let value = futures::executor::block_on(file_text(async |offset| {
            offsets.push(offset);
            let start = offset as usize;
            let end = (start + 65536).min(bytes.len());
            OutputBlock {
                bytes: bytes.as_bytes()[start..end].to_vec(),
                next: end as u64,
                ..Default::default()
            }
        }));
        assert_eq!(offsets, [0, 65536, 65541]);
        assert_eq!(value, bytes)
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
    fn long_review_keeps_the_footer_visible(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Install);
        cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
        let review = s.shell.read_with(cx, |sh, _| sh.sheet.clone().unwrap().downcast::<Review>().ok().unwrap());
        review.update(cx, |r, cx| {
            let PluginDialog::Install { confirm: c } = &mut r.dialog else { panic!() };
            c.effects = c.effects.iter().cycle().take(60).cloned().collect();
            c.files.files = c.files.files.iter().cycle().take(80).cloned().collect();
            cx.notify()
        });
        finish_frames(cx);
        let footer = cx.update(|w, _| w.find("plugins-confirm").bounds());
        assert!(footer.bottom() < px(600.));
        let point = cx.debug_bounds("form-dialog").unwrap().center();
        crate::bridge::scroll(cx, point, 0., -20000.);
        finish_frames(cx);
        cx.update(|w, _| {
            assert_eq!(w.find("plugins-confirm").bounds(), footer);
            let last = w.find(("plugins-view", 79usize)).bounds();
            assert!(last.top() > px(0.) && last.bottom() < footer.top(), "{last:?}");
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn update_header_opens_a_review(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 4, ManageSection::Plugins);
        click(cx, "redis");
        click(cx, "plugins-update");
        ready(&s, cx);
        assert_eq!(cx.debug_bounds("fact-note").unwrap().left(), cx.debug_bounds("fact-value").unwrap().left());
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
        let (s, cx) = open(cx, C::Install);
        click(cx, ("plugins-view", 0usize));
        finish_frames(cx);
        cx.update(crate::shell::hide);
        finish_frames(cx);
        assert!(s.core.manage().plugin_dialog().is_none());
        assert!(s.shell.read_with(cx, |sh, _| sh.sheet.is_none() && sh.underlays.is_empty()));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn review_fits_viewport(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Install);
        cx.simulate_resize(gpui_kit::size(px(680.), px(660.)));
        finish_frames(cx);
        assert!(cx.debug_bounds("form-dialog").unwrap().size.width <= px(680.));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn review_controls_describe_targets(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::None);
        click(cx, "plugins-action-redis");
        finish_frames(cx);
        cx.simulate_accessibility_activation();
        draw(cx);
        let Some(PluginDialog::Install { confirm: c }) = s.core.manage().plugin_dialog() else {
            panic!()
        };
        cx.update(|w, _| {
            assert_eq!(
                w.find(gpui_kit::SharedString::from(t("plugin-view-open-port"))).description(),
                Some(c.ports[0].detail.as_str())
            );
            assert_eq!(w.find(("plugins-view", 0usize)).description(), Some(c.files.files[0].path.as_str()));
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn focus_waits_for_review_exit(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Uninstall);
        s.store.update(cx, |m, cx| m.started(m.model.select_plugin(Some("postgresql".into())), cx));
        finish_frames(cx);
        click(cx, "dialog-cancel");
        finish_frames(cx);
        cx.update(|w, _| assert_eq!(w.find("plugins-tab-item-postgresql").focused(), Some(true)));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn reader_defers_loading(cx: &mut TestAppContext) {
        let (s, cx) = open(cx, C::Install);
        click(cx, ("plugins-view", 0usize));
        let reader = s.shell.read_with(cx, |sh, _| sh.sheet.clone().unwrap().downcast::<Reader>().ok().unwrap());
        reader.update_in(cx, |r, w, cx| {
            r.select(1, w, cx);
            assert!(r.editor.is_none());
            r.select(0, w, cx);
            assert!(r.editor.is_none())
        });
        loaded(&s, cx);
        assert_eq!(reader.read_with(cx, |r, _| r.index), 0);
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn reader_reveals_and_copies_last_large_file(cx: &mut TestAppContext) {
        let (s, cx) = scene(cx, S::None);
        s.store.update(cx, |m, cx| {
            m.started(
                m.model.open_plugin_file(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/reader.tar.gz").into()),
                cx,
            )
        });
        s.wait(cx, |m| m.plugins.dialog.is_some());
        finish_frames(cx);
        let Some(PluginDialog::Install { confirm: c }) = s.core.manage().plugin_dialog() else {
            panic!("{:?}", s.core.manage().plugin_dialog())
        };
        let i = c.files.files.len() - 1;
        let at = cx.debug_bounds("form-dialog").unwrap().center();
        crate::bridge::scroll(cx, at, 0., -20000.);
        finish_frames(cx);
        click(cx, ("plugins-view", i));
        finish_frames(cx);
        cx.update(|w, _| assert_eq!(w.find(("plugins-file", i)).focused(), Some(true)));
        loaded(&s, cx);
        click(cx, "plugins-copy");
        cx.update(|_, cx| assert!(cx.read_from_clipboard().unwrap().text().unwrap() == "reader line\n".repeat(6000)));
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
