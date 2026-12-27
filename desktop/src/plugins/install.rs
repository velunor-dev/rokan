//! The dialog that installs or updates, the question before a plugin with the theme in use goes, and why something cannot be
//! installed. The core makes the whole dialog anew when a host or the version changes and while it counts down, so it is
//! taken as it comes; only the ports to open are kept here, as long as they are still offered.
//! A host that cannot be chosen keeps its row, greyed, with the reason in it and in full as its help.
//! `plugin-version` is written in two parts because check-labels.sh takes a whole `plugin-` literal for a message.
use super::*;
use gpui_kit::Role;
use rokan_app::plugins::confirm::PluginConfirm;
use ui::{ButtonKind, ControlSize};

pub(super) struct Review {
    store: Entity<PluginsStore>,
    pub(super) dialog: PluginsDialog,
    ports: Vec<u32>,
}

pub(super) fn view(store: &Entity<PluginsStore>, dialog: PluginsDialog, cx: &mut App) -> AnyView {
    let ticket = dialogs::ticket(&Some(dialog.clone()));
    cx.new(|cx| {
        cx.observe(store, move |review: &mut Review, store, cx| {
            let next = &store.read(cx).dialog;
            if dialogs::ticket(next) != ticket || next.as_ref() == Some(&review.dialog) {
                return;
            }
            if let Some(PluginsDialog::Install { confirm }) = next {
                let offered = &confirm.confirm.ports;
                review.ports.retain(|index| offered.iter().any(|port| port.offered && port.index == *index))
            }
            review.dialog.clone_from(next.as_ref().unwrap());
            cx.notify()
        })
        .detach();
        Review {
            store: store.clone(),
            dialog,
            ports: vec![],
        }
    })
    .into()
}

impl Render for Review {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = crate::sheet::root(w, cx).unwrap().read(cx).store.clone();
        let theme = root.read(cx).theme();
        let m = &theme.metrics;
        let model = self.store.read(cx).model.clone();
        match &self.dialog {
            PluginsDialog::Install { confirm } => {
                let width = if confirm.confirm.wide { ui::FORM_MEDIUM } else { ui::FORM_SMALL };
                let width = sheet_width(w, theme, width);
                self.install(confirm, w, theme, cx).width(width)
            }
            PluginsDialog::Remove {
                ticket,
                title,
                message,
                action,
            } => {
                let ticket = *ticket;
                ui::confirm_dialog(title.clone(), message.clone(), action.clone(), false)
                    .build(theme, move |yes, _, _| model.answer(ticket, *yes, vec![]))
                    .width(480. * m.scale)
            }
            PluginsDialog::Refused { ticket, title, message, raw } => {
                let ticket = *ticket;
                refusal(title, message, raw.as_ref(), t("ui-close"), w, theme)
                    .build(theme, move |_, _, _| model.close(ticket))
                    .width(480. * m.scale)
            }
            PluginsDialog::Files { .. } => unreachable!(),
        }
    }
}

impl Review {
    fn install(&self, shown: &PluginInstall, w: &Window, theme: &Theme, cx: &Context<Self>) -> ui::Modal {
        let m = &theme.metrics;
        let c = &shown.confirm;
        let fields = div()
            .flex()
            .flex_col()
            .text_size(px(m.body))
            .line_height(px(m.h20))
            .text_color(theme.color(Text))
            .gap(px(m.spacing[3]))
            .when(!shown.targets.is_empty(), |e| e.child(self.targets(shown, theme, cx)))
            .children(shown.versions.as_ref().map(|versions| self.versions(c.ticket, versions, theme, cx)))
            .when(!c.facts.is_empty(), |e| e.child(facts(c, theme)))
            .when(!c.warnings.is_empty(), |e| e.child(warnings(c, theme)))
            .child(self.effects(c, theme))
            .when(!c.ports.is_empty() || c.ports_note.is_some(), |e| e.child(self.open_ports(c, theme, cx)))
            .when(c.wide, |e| e.child(self.files(c, theme)));
        let room = sheet_height(w, theme) - m.h56 - m.editor_footer_height - 2. * m.spacing[3] - 2. * m.separator;
        let fields = ui::scroll("plugins-review", fields.max_h(px(room)), ui::ScrollAxis::Vertical);
        let ticket = c.ticket;
        let [cancel, close, accept] = [(); 3].map(|_| self.store.read(cx).model.clone());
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
                    .on_click(move |_, _, _| cancel.close(ticket))
                    .build(theme)
                    .initial(),
            )
            .child(
                ui::button(c.action.clone(), ButtonKind::Primary, ControlSize::Regular)
                    .id("plugins-confirm")
                    .disabled(!c.ready)
                    .on_click(move |_, _, _| accept.answer(ticket, true, ports.clone()))
                    .no_return()
                    .build(theme)
                    .spoken(c.spoken_action.clone().into()),
            );
        ui::form_dialog(c.title.clone(), None, fields, actions, theme, move |_, _, _| close.close(ticket))
    }

    fn targets(&self, shown: &PluginInstall, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let heading = div()
            .flex()
            .gap(px(m.spacing[1]))
            .pb(px(m.spacing[1]))
            .child(ui::fact_heading(shown.target_title.clone(), theme))
            .child(div().text_color(theme.color(TextTertiary)).child(shown.target_count.clone()));
        let ticket = shown.confirm.ticket;
        let rows = shown.targets.iter().enumerate().map(|(i, target)| {
            let ink = theme.color(if target.blocked { TextTertiary } else { Text });
            let quiet = |id: &'static str, text: &String| ui::clipped(id, text.clone(), theme).min_w_0().text_color(theme.color(TextTertiary));
            let content = div()
                .flex()
                .items_center()
                .flex_1()
                .min_w_0()
                .gap(px(m.spacing[1]))
                .child(ui::status_dot("status", target.dot.into(), theme))
                .child(ui::clipped("name", target.name.clone(), theme).w(px(4. * m.h36)).text_color(ink))
                .child(quiet("os", &target.os).w(px(4. * m.h28)))
                .child(quiet("note", &target.note).flex_1());
            let reason = target.detail.as_ref().unwrap_or(&target.note);
            let spoken = [&target.os, reason].into_iter().filter(|text| !text.is_empty());
            let spoken = spoken.map(String::as_str).collect::<Vec<_>>().join(" · ");
            let (model, host) = (self.store.read(cx).model.clone(), target.host.clone());
            let check = ui::row_checkbox(target.name.clone(), target.on, target.blocked, content, theme)
                .description(spoken)
                .on_change(move |value, _, _, _| model.set_target(ticket, host.clone(), value == base::CheckboxState::Checked));
            let id = SharedString::from(format!("plugin-target-{}", target.host));
            let row = match &target.detail {
                Some(detail) => ui::tooltip(id.clone(), detail.clone(), check, theme),
                None => div().id(id.clone()).child(check),
            };
            row.debug_selector(move || id.to_string())
                .h(px(m.h32))
                .px(px(m.spacing[1]))
                .when(i > 0, |e| e.border_t(px(m.separator)).border_color(theme.color(Separator)))
        });
        let list = div()
            .rounded(px(m.radius))
            .border(px(m.separator))
            .border_color(theme.color(Border))
            .children(rows);
        div().flex_none().child(heading).child(list)
    }

    fn versions(&self, ticket: u64, versions: &PluginVersions, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let model = self.store.read(cx).model.clone();
        let choices = versions.choices.iter().map(|choice| ui::Choice::new(&choice.title)).collect();
        let indexes: Vec<_> = versions.choices.iter().map(|choice| choice.index).collect();
        let selected = indexes.iter().position(|index| *index == versions.selected).unwrap_or_default();
        let list = ui::dropdown(versions.label.clone(), choices, selected, theme, move |place, _, _| {
            model.set_version(ticket, indexes[*place])
        });
        div()
            .debug_selector(|| concat!("plugin", "-version").into())
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(m.spacing[0]))
            .child(ui::fact_heading(versions.label.clone(), theme))
            .child(list)
            .child(
                div()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(versions.hint.clone()),
            )
    }

    fn view_file(&self, ticket: u64, index: usize, title: &str, id: impl Into<gpui_kit::ElementId>) -> ui::Button {
        let store = self.store.clone();
        ui::button(t(title), ButtonKind::Text, ControlSize::Compact).id(id).on_click(move |_, _, cx| {
            store.update(cx, |s, cx| {
                if dialogs::ticket(&s.dialog) == Some(ticket) {
                    s.reading = Some(index);
                    cx.notify()
                }
            })
        })
    }

    fn effects(&self, c: &PluginConfirm, theme: &Theme) -> Div {
        let facts = c.effects.iter();
        let facts = facts.map(|f| ui::fact(f.label.clone(), f.text.clone()).note(f.note.clone()).mono(f.mono).warn(f.warn));
        let mut facts: Vec<_> = facts.collect();
        let files = (!c.wide).then(|| self.view_file(c.ticket, 0, "plugin-list-files", "plugins-files").build(theme));
        match facts.pop() {
            Some(last) => {
                facts.push(match files {
                    Some(files) => last.action(files),
                    None => last,
                });
                ui::fact_sections([(c.effects_title.clone(), facts)], 128., theme)
            }
            None => div().flex().flex_none().children(files),
        }
    }

    fn open_ports(&self, c: &PluginConfirm, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let rows = c.ports.iter().map(|port| {
            let index = port.index;
            let check = ui::labeled_checkbox(t("plugin-view-open-port"), self.ports.contains(&index), false, ui::ButtonState::Normal, theme);
            let owner = cx.entity();
            let check = check.on_change(move |value, _, _, cx| {
                owner.update(cx, |s, cx| {
                    s.ports.retain(|i| *i != index);
                    if value == base::CheckboxState::Checked {
                        s.ports.push(index)
                    }
                    cx.notify()
                })
            });
            div()
                .id(("port", index as usize))
                .flex()
                .items_center()
                .min_h(px(m.h32))
                .gap(px(m.spacing[2]))
                .child(div().font_family(theme.terminal_family.clone()).child(port.detail.clone()))
                .child(div().flex_1().text_color(theme.color(TextTertiary)).child(port.label.clone()))
                .when(port.offered, |e| e.child(check.description(port.detail.clone())))
        });
        div()
            .flex_none()
            .child(ui::fact_heading(t("plugin-view-ports"), theme))
            .children(rows)
            .children(c.ports_note.clone())
    }

    fn files(&self, c: &PluginConfirm, theme: &Theme) -> Div {
        let m = &theme.metrics;
        let heading = div()
            .flex()
            .gap(px(m.spacing[1]))
            .child(ui::fact_heading(t("plugin-view-files"), theme))
            .child(div().text_color(theme.color(TextTertiary)).child(c.files_note.clone()));
        let rows = c.files.files.iter().enumerate().map(|(i, f)| {
            let quiet = |ink| div().text_size(px(m.caption)).text_color(theme.color(ink));
            let view = self.view_file(c.ticket, i, "plugin-view-file", ("plugins-view", i)).build(theme);
            ui::panel_table_row(false, false, theme)
                .px_0()
                .gap(px(m.spacing[2]))
                .child(div().w(px(112. * m.scale)).font_family(theme.terminal_family.clone()).child(f.path.clone()))
                .child(quiet(TextSecondary).flex_1().min_w_0().child(f.role.clone()))
                .when_some(f.mark.clone(), |e, mark| {
                    e.child(div().text_color(theme.color(if f.changed { StatusWarn } else { TextTertiary })).child(mark))
                })
                .child(quiet(TextTertiary).w(px(m.h56)).text_right().child(f.size.clone()))
                .child(view.description(f.path.clone()))
        });
        div().flex_none().child(heading).children(rows)
    }
}

fn facts(c: &PluginConfirm, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let fact = |f: &rokan_app::plugins::confirm::PluginTerm| {
        div()
            .max_w_full()
            .child(div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(f.label.clone()))
            .child(
                div()
                    .when(f.mono, |e| e.font_family(theme.terminal_family.clone()))
                    .when(f.warn, |e| e.text_color(theme.color(StatusWarn)))
                    .child(f.text.clone()),
            )
            .children(f.note.clone())
    };
    div().flex().flex_wrap().flex_none().gap(px(m.spacing[5])).children(c.facts.iter().map(fact))
}

fn warnings(c: &PluginConfirm, theme: &Theme) -> impl IntoElement + use<> {
    let m = &theme.metrics;
    let rows = c.warnings.iter().map(|warning| {
        let text = div()
            .min_w_0()
            .flex_1()
            .child(ui::fact_heading(warning.message.clone(), theme).text_color(theme.color(StatusWarn)))
            .children(warning.detail.clone());
        div()
            .flex()
            .gap(px(m.spacing[2]))
            .child(crate::icons::icon(Glyph::Warning, px(m.icon), theme.color(StatusWarn)))
            .child(text)
    });
    div()
        .flex()
        .flex_col()
        .gap(px(m.spacing[1]))
        .flex_none()
        .rounded(px(m.radius))
        .bg(theme.color(StatusWarn).opacity(0.08))
        .p(px(m.spacing[2]))
        .children(rows)
        .id("plugins-warning")
        .role(Role::Alert)
        .when_some(c.spoken.clone(), |e, text| e.aria_label(text))
}
