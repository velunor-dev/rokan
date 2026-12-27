//! Mirrors QuickCommandsSection.swift and CommandPanel.swift. Drops never cross groups.
//! The command textarea's wrapper registers as a gpui-base control root, so keyboard focus reveals it.
use super::*;
use base::input::{InputAccessibility, InputEditorStyle, TextareaState};
use gpui_kit::base::A11yDisabledExt as _;
use rokan_app::{
    format::{DateStyle, display_date},
    settings::{QuickClick, quick_edit},
};

pub(super) const SECTION: Section = Section {
    id: "settings-quick-commands",
    title: "ui-quick",
    view: SettingsView::quick,
};

pub(super) struct Editor {
    original: Option<QuickCommand>,
    pub(super) name: Entity<InputState>,
    pub(super) group: Entity<InputState>,
    pub(super) command: Entity<TextareaState>,
    click: QuickClick,
    required: bool,
}
fn named(id: &str, name: String) -> String {
    label_args(id.into(), HashMap::from([("name".into(), name)]))
}

fn columns([name, command, group, click]: [String; 4], theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(m.spacing[1]))
        .child(div().w(px(m.h48 * 3.)).truncate().child(name))
        .child(div().flex_1().min_w_0().truncate().font_family(theme.terminal_family.clone()).child(command))
        .child(div().w(px(m.h44 * 2.)).truncate().child(group))
        .child(div().w(px(m.h56 * 2.)).truncate().child(click))
}

impl SettingsView {
    pub(super) fn edit(&mut self, item: Option<QuickCommand>, w: &mut Window, cx: &mut Context<Self>) {
        if self.quick_busy {
            return;
        }
        let name = ui::input_state(t("ui-quick-name"), "", false, w, cx);
        let group = ui::input_state(t("ui-editor-group"), "", false, w, cx);
        let command = cx.new(|cx| {
            let mut state = TextareaState::new(w, cx).rows(3);
            state.set_accessibility(InputAccessibility::new(Some(gpui_kit::Role::TextInput)).with_label(Some(t("ui-quick-command").into())));
            state
        });
        if let Some(q) = &item {
            ui::fill_input(&name, q.name.clone(), w, cx);
            ui::fill_input(&group, q.group.clone(), w, cx);
            ui::fill_input(&command, q.command.clone(), w, cx);
        } else {
            w.focus(&name.focus_handle(cx), cx);
        }
        cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        cx.observe(&group, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&command, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        self.quick_error = None;
        self.editor = Some(Editor {
            click: item.as_ref().map_or(QuickClick::Fill, |q| q.click),
            original: item,
            name,
            group,
            command,
            required: false,
        });
        cx.notify();
    }

    fn write_quick(&mut self, close: bool, work: impl Future<Output = Result<(), AppError>> + 'static, cx: &mut Context<Self>) {
        if self.quick_busy {
            return;
        }
        self.quick_busy = true;
        self.quick_error = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |s, cx| {
                s.quick_busy = false;
                if close && result.is_ok() {
                    s.editor = None
                }
                s.quick_error = result.err().map(|e| e.to_string());
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else { return };
        editor.required = true;
        cx.notify();
        let name = ui::input_value(&editor.name, cx);
        let command = ui::input_value(&editor.command, cx);
        let click = editor.click;
        let group = ui::input_value(&editor.group, cx);
        let edit = quick_edit(editor.original.as_ref(), &name, &command, &group, click);
        if edit.missing_name || edit.missing_command || edit.blocked {
            return;
        }
        let id = editor.original.as_ref().map(|q| q.id.clone());
        let model = self.model(cx);
        self.write_quick(
            true,
            async move {
                model
                    .save_quick_command(id, name.to_string(), command.to_string(), group.to_string(), click)
                    .await
            },
            cx,
        )
    }

    pub(super) fn reorder(&mut self, id: String, target: String, cx: &mut Context<Self>) {
        let model = self.model(cx);
        self.write_quick(false, async move { model.move_quick_command(id, target).await }, cx)
    }

    pub(super) fn delete(&mut self, id: String, cx: &mut Context<Self>) {
        let close = self.editor.as_ref().and_then(|e| e.original.as_ref()).is_some_and(|item| item.id == id);
        let model = self.model(cx);
        self.write_quick(close, async move { model.delete_quick_command(id).await }, cx)
    }

    fn form(&self, disabled: bool, w: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let e = self.editor.as_ref()?;
        let click = self.segments(
            "ui-quick-click",
            ["ui-quick-fill", "ui-quick-direct"].map(t).into(),
            e.click as usize,
            cx,
            |s, i, cx| {
                if let Some(e) = &mut s.editor {
                    e.click = [QuickClick::Fill, QuickClick::Execute][i];
                    cx.notify()
                }
            },
        );
        let theme = self.theme(cx);
        let m = &theme.metrics;
        let name = ui::input_value(&e.name, cx);
        let title = if e.original.is_none() {
            t("ui-quick-add")
        } else {
            named("ui-quick-edit", name.to_string())
        };
        let mut name_input = ui::text_input(&e.name, theme).label(t("ui-quick-name"));
        let current = ui::input_value(&e.group, cx);
        let command = ui::input_value(&e.command, cx);
        let edit = quick_edit(e.original.as_ref(), &name, &command, &current, e.click);
        if e.required && edit.missing_name {
            name_input = name_input.error(t("ui-quick-name-required"))
        }

        let named = self.store.read(cx).quick_groups().iter().filter(|g| !g.name.is_empty());
        let entries = std::iter::once((String::new(), t("ui-group-none")))
            .chain(named.map(|g| (g.name.clone(), g.title.clone())))
            .map(|(name, title)| {
                let field = e.group.clone();
                ui::MenuItem::choice(title, current == name, move |w, cx| ui::fill_input(&field, name.clone(), w, cx))
            })
            .collect();
        let trigger = ui::icon_button(t("ui-editor-group"), Glyph::CaretDown, ui::IconButtonSize::Inline)
            .id("quick-groups")
            .frame(m.h32, m.radius_mark)
            .look(ui::IconLook::Bare)
            .disabled(disabled)
            .trigger(theme);
        let group = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[1]))
            .w(px(m.h44 * 5.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .child(div().flex_1().child(ui::text_input(&e.group, theme).label(t("ui-editor-group")).build()))
                    .child(ui::menu(entries).build("quick-group-list", trigger, theme)),
            )
            .child(div().text_color(theme.color(TextSecondary)).child(t("ui-quick-group-help")));
        let invalid = e.required && edit.missing_command;
        let mut footer = div().flex().items_center().gap(px(m.spacing[2])).pt(px(m.spacing[3]));
        if let Some(q) = &e.original {
            let date = display_date(q.modified / 1000, DateStyle::Modified, None);
            footer = footer.child(
                div()
                    .text_color(theme.color(TextSecondary))
                    .child(label_args("ui-quick-modified".into(), HashMap::from([("date".into(), date)]))),
            )
        }
        footer = footer
            .child(div().flex_1())
            .child(
                ui::button(t("ui-cancel"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("quick-cancel")
                    .disabled(disabled)
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.editor = None;
                        s.quick_error = None;
                        cx.notify()
                    }))
                    .build(theme),
            )
            .child(
                ui::button(t("ui-save"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("quick-save")
                    .disabled(disabled || edit.blocked)
                    .on_click(cx.listener(|s, _, _, cx| s.save(cx)))
                    .build(theme),
            );
        Some(
            ui::panel_shell(title, None, div(), theme).flex_none().child(
                div()
                    .flex()
                    .flex_col()
                    .p(px(m.spacing[3]))
                    .text_size(px(m.caption))
                    .line_height(px(m.caption + m.spacing[0] / 2.))
                    .gap(px(m.spacing[2]))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(m.spacing[3]))
                            .child(div().flex_1().child(name_input.build()))
                            .child(group),
                    )
                    .child(t("ui-quick-command"))
                    .child(
                        ui::input_surface(theme, invalid, e.command.focus_handle(cx).is_focused(w) && ui::keyboard_focus())
                            .h(px(m.h32 * 2. + 2. * m.spacing[1]))
                            .p(px(m.spacing[1]))
                            .font_family(theme.terminal_family.clone())
                            .child(
                                ui::composition_keys(div().id("quick-command-text"), &e.command)
                                    .size_full()
                                    .child(base::Textarea::new(&e.command))
                                    .track_control_focus(&e.command.focus_handle(cx)),
                            ),
                    )
                    .when(invalid, |d| {
                        d.child(ui::error_text("quick-command-required", t("ui-quick-command-required"), theme))
                    })
                    .child(t("ui-quick-click"))
                    .child(click.self_start())
                    .child(div().text_color(theme.color(TextSecondary)).child(t("ui-quick-help")))
                    .when(edit.multiline, |d| {
                        d.child(div().text_color(theme.color(StatusWarn)).child(t("ui-quick-multiline")))
                    })
                    .child(footer),
            ),
        )
    }

    fn command_row(&self, group: &str, q: &QuickCommand, drag: &ui::DragList<String>, disabled: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = self.theme(cx);
        let m = &theme.metrics;
        let selected = self.editor.as_ref().and_then(|e| e.original.as_ref()).is_some_and(|item| item.id == q.id);
        let drag = drag.item(q.id.clone());
        let grip = div()
            .id("grip")
            .flex()
            .justify_center()
            .items_center()
            .w(px(m.h32))
            .mr(px(m.spacing[0]))
            .h_full()
            .child(ui::drag_grip(theme))
            .when(!disabled, |g| drag.handle(g));
        let id = gpui_kit::SharedString::from(q.id.clone());
        let edit = id.clone();
        let remove = id.clone();
        let cells = columns(
            [
                q.name.clone(),
                q.command.clone(),
                group.to_owned(),
                t(if q.click == QuickClick::Fill { "ui-quick-fill" } else { "ui-quick-direct" }),
            ],
            theme,
        );
        let open = move |s: &mut Self, _: &gpui_kit::ClickEvent, w: &mut Window, cx: &mut Context<Self>| {
            if let Some(q) = s.store.read(cx).quick_command(&edit).cloned() {
                s.edit(Some(q), w, cx)
            }
        };
        let row = ui::control("edit", q.name.clone(), theme)
            .disabled(disabled)
            .flex_1()
            .min_w_0()
            .h_full()
            .child(cells)
            .on_click(cx.listener(open.clone()));
        let edit = self.icon_action(
            "quick-edit".into(),
            named("ui-quick-edit", q.name.clone()),
            Glyph::PencilSimple,
            disabled,
            cx,
            open,
        );
        let delete = self.icon_action(
            "quick-delete".into(),
            named("ui-quick-delete", q.name.clone()),
            Glyph::Trash,
            disabled,
            cx,
            move |s, _, w, cx| {
                let Some(QuickCommand { id, name, .. }) = s.store.read(cx).quick_command(&remove).cloned() else {
                    return;
                };
                let view = cx.weak_entity();
                crate::sheet::ask(
                    move |_| ui::confirm_dialog(named("ui-quick-delete", name.clone()), t("ui-quick-delete-note"), t("ui-delete"), true),
                    |s| s.boot().page == rokan_app::app::AppPage::Settings,
                    move |yes, _, cx| {
                        if yes {
                            let _ = view.update(cx, |s, cx| s.delete(id, cx));
                        }
                    },
                    w,
                    cx,
                )
            },
        );
        let line = div().id(id).flex().items_center().h(px(m.h32)).flex_none().child(ui::RowHover);
        drag.row(
            ui::fill(line, selected, ui::RowKind::Table, theme)
                .child(grip)
                .child(row)
                .child(ui::row_actions(
                    div().w(px(m.h56 + m.spacing[2])).flex().justify_center().child(edit).child(delete),
                    selected,
                    theme,
                )),
        )
    }

    fn quick(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let store = self.store.read(cx);
        let groups = store.quick_groups().len();
        let total: usize = store.quick_groups().iter().map(|g| g.items.len()).sum();
        let error = store.core().settings().quick_commands_error();
        let disabled = self.quick_busy || error.is_some();
        let theme = store.theme();
        let motion = theme.motion;
        let m = &theme.metrics;
        let mut list = ui::panel_shell(t("ui-quick-command"), Some(format!("{total} · {}", t("ui-quick-order")).into()), div(), theme)
            .flex_none()
            .child(
                div()
                    .flex()
                    .items_center()
                    .pl(px(m.h36))
                    .pr(px(m.h56 + m.spacing[2]))
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextSecondary))
                    .h(px(m.h24))
                    .child(columns(
                        ["ui-quick-name", "ui-quick-command", "ui-editor-group", "ui-quick-click"].map(t),
                        theme,
                    )),
            );
        for i in 0..groups {
            let group = &self.store.read(cx).quick_groups()[i];
            let (key, count) = (group.name.clone(), group.items.len());
            let folded = self.folded.contains(&key);
            let group_id = gpui_kit::ElementId::from(gpui_kit::SharedString::from(key.clone()));
            let fold = ui::motion::expansion((group_id.clone(), "quick-fold"), !folded, motion, w, cx).rows(count);
            let fades = fold.fades("quick-fade", i, w, cx);
            let theme = self.theme(cx);
            let m = &theme.metrics;
            let group = &self.store.read(cx).quick_groups()[i];
            let button = ui::disclosure(("quick-group", i), group.title.clone(), !folded)
                .build(theme)
                .disabled(disabled)
                .h(px(m.h28))
                .w_full()
                .justify_start()
                .gap(px(m.spacing[2]))
                .px(px(m.spacing[2]))
                .map(ui::heading(theme))
                .font_features(ui::numeric())
                .child(group.title.clone())
                .child(count.to_string())
                .on_click(cx.listener(move |s, _, _, cx| {
                    if !s.folded.remove(&key) {
                        s.folded.insert(key.clone());
                    }
                    cx.notify()
                }));
            list = list.child(button);
            let mut body = div().overflow_hidden().flex().flex_col().h(px(fold.height(m.h32 * count as f32)));
            if fold.shown() {
                let drag = ui::DragList::new(
                    (group_id.clone(), "commands"),
                    gpui_kit::Axis::Vertical,
                    theme,
                    cx.listener(move |s, (from, to): &(String, String), _, cx| {
                        if !disabled && !folded {
                            s.reorder(from.clone(), to.clone(), cx)
                        }
                    }),
                );
                for (j, item) in group.items.iter().enumerate() {
                    body = body.child(
                        div()
                            .flex_none()
                            .opacity(fades.row(j))
                            .child(self.command_row(&group.title, item, &drag, disabled || folded, cx)),
                    )
                }
            }
            list = list.child(fold.body(("quick-body", i), body));
        }
        if let Some(e) = &self.editor {
            e.name.update(cx, |i, cx| i.set_disabled(disabled, cx));
            e.group.update(cx, |i, cx| i.set_disabled(disabled, cx));
            e.command.update(cx, |i, cx| {
                i.set_disabled(disabled, cx);
                let theme = self.theme(cx);
                i.set_editor_style(InputEditorStyle {
                    foreground: theme.color(Text),
                    muted_foreground: theme.color(TextTertiary),
                    background: theme.color(Field),
                    caret: theme.color(StatusInfo),
                    ..Default::default()
                })
            });
        }
        let form = self.form(disabled, w, cx);
        let theme = self.theme(cx);
        let add = ui::button(t("ui-quick-add"), ButtonKind::Secondary, ControlSize::Regular)
            .icon(Glyph::Plus)
            .id("quick-new")
            .disabled(disabled)
            .on_click(cx.listener(|s, _, w, cx| s.edit(None, w, cx)))
            .build(theme);
        div()
            .flex()
            .flex_col()
            .gap(px(theme.metrics.spacing[5]))
            .child(self.header(cx).child(add))
            .child(list)
            .children(form)
            .when_some(error.or_else(|| self.quick_error.clone()), |d, msg| {
                d.child(ui::alert_text("quick-commands-error", msg, theme))
            })
    }
}
