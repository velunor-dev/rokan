//! Mirrors RokanViews/Editor/OrderedList.swift. Commit indexed drafts before
//! mutating the list and rebuild path inputs in their new positions.
use super::*;
#[derive(Clone, Copy)]
enum Change {
    Up,
    Down,
    Remove,
}
impl Change {
    fn apply<T>(self, items: &mut Vec<T>, i: usize) {
        match self {
            Self::Up => items.swap(i, i - 1),
            Self::Down => items.swap(i, i + 1),
            Self::Remove => {
                items.remove(i);
            }
        }
    }
}
impl Sheet {
    pub(super) fn sync_paths(&mut self, row: &EditorSnapshot, w: &mut Window, cx: &mut Context<Self>) {
        self.paths.clear();
        for (n, item) in row.auth.iter().enumerate() {
            if let AuthChoice::AgentPath { path } = item {
                let input = ui::input_state(t("ui-auth-agent-path"), "", false, w, cx);
                ui::fill_input(&input, path.clone(), w, cx);
                cx.subscribe(&input, |s, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        s.changed(cx)
                    }
                })
                .detach();
                self.paths.push((n, input))
            }
        }
    }
    fn reorder(&mut self, auth: bool, index: usize, op: Change, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if auth && matches!(op, Change::Remove) && self.editor.state().auth[index] == AuthChoice::Password {
            self.set(Password, "", w, cx)
        }
        self.flush(w, cx);
        let mut row = self.editor.state();
        if auth {
            op.apply(&mut row.auth, index);
            self.sync_paths(&row, w, cx);
            self.editor.set_auth(row.auth)
        } else {
            op.apply(&mut row.jump, index);
            self.editor.set_jump(row.jump)
        }
        self.changed(cx)
    }
}
impl simple::Form<'_, '_> {
    pub(super) fn jump_title(&self, id: &str) -> String {
        self.row
            .options
            .jumps
            .iter()
            .find(|v| v.id == id)
            .map_or_else(|| id.to_owned(), |v| v.title.clone())
    }
    pub(super) fn ordered(&self, auth: bool) -> Div {
        let theme = self.theme;
        let m = &theme.metrics;
        let count = if auth { self.row.auth.len() } else { self.row.jump.len() };
        self.column().gap(px(m.spacing[1])).children((0..count).map(|index| {
            let title = if auth {
                self.auth_title(&self.row.auth[index])
            } else {
                self.jump_title(&self.row.jump[index])
            };
            let prefix = if auth { "editor-auth" } else { "editor-jump" };
            let mut row = self
                .line()
                .id((prefix, index))
                .items_center()
                .min_h(px(m.h32 + m.spacing[1]))
                .px(px(m.spacing[2]))
                .rounded(px(m.radius))
                .bg(theme.color(Field))
                .border(px(m.separator))
                .border_color(theme.color(Separator))
                .child(div().text_color(theme.color(TextSecondary)).child((index + 1).to_string()));
            if auth && let Some((_, input)) = self.sheet.paths.iter().find(|(n, _)| *n == index) {
                row = row.child(div().flex_1().min_w_0().child(ui::text_input(input, theme).mono(true).build()));
            } else {
                row = row.child(div().truncate().when(!auth, |e| e.font_weight(ui::MEDIUM)).child(title.clone()));
                if !auth {
                    row = row.child(
                        div()
                            .truncate()
                            .font_family(theme.terminal_family.clone())
                            .text_color(theme.color(TextSecondary))
                            .child(self.sheet.core.hosts().address(self.row.jump[index].clone())),
                    )
                }
                row = row.child(div().flex_1())
            }
            let button = |op, glyph, key, id, disabled| {
                ui::icon_button(arg(key, "name", title.clone()), glyph, ui::IconButtonSize::Inline)
                    .id((id, index))
                    .look(ui::IconLook::Bare)
                    .disabled(disabled)
                    .on_click(self.cx.listener(move |s, _, w, cx| s.reorder(auth, index, op, w, cx)))
                    .build(theme)
            };
            row.when(count > 1, |d| {
                d.child(button(
                    Change::Up,
                    Glyph::CaretUp,
                    "ui-move-up-named",
                    if auth { "editor-auth-up" } else { "editor-jump-up" },
                    index == 0,
                ))
                .child(button(
                    Change::Down,
                    Glyph::CaretDown,
                    "ui-move-down-named",
                    if auth { "editor-auth-down" } else { "editor-jump-down" },
                    index + 1 == count,
                ))
            })
            .child(button(
                Change::Remove,
                Glyph::X,
                "ui-remove-named",
                if auth { "editor-auth-remove" } else { "editor-jump-remove" },
                false,
            ))
        }))
    }
    pub(super) fn add(&self, auth: bool) -> impl IntoElement {
        let owner = self.cx.entity().downgrade();
        let theme = self.theme;
        let m = &theme.metrics;
        let items = if auth {
            let choices = std::iter::once(AuthChoice::Password)
                .chain(self.row.options.keys.iter().map(|k| AuthChoice::Key { id: k.id.clone() }))
                .chain([
                    AuthChoice::Agent,
                    AuthChoice::AgentPath { path: String::new() },
                    AuthChoice::KeyboardInteractive,
                ]);
            choices
                .map(|item| {
                    let disabled = !matches!(item, AuthChoice::AgentPath { .. }) && self.row.auth.contains(&item);
                    let owner = owner.clone();
                    ui::MenuItem::choice(self.auth_title(&item), false, move |w, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            if s.busy() {
                                return;
                            }
                            s.flush(w, cx);
                            let mut snap = s.editor.state();
                            snap.auth.push(item.clone());
                            s.sync_paths(&snap, w, cx);
                            s.editor.set_auth(snap.auth);
                            s.changed(cx)
                        });
                    })
                    .disabled(disabled)
                })
                .collect::<Vec<_>>()
        } else {
            self.row
                .options
                .jumps
                .iter()
                .map(|j| {
                    let id = j.id.clone();
                    let owner = owner.clone();
                    ui::MenuItem::choice(j.title.clone(), false, move |w, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            if s.busy() {
                                return;
                            }
                            s.flush(w, cx);
                            let mut jumps = s.editor.state().jump;
                            jumps.push(id.clone());
                            s.editor.set_jump(jumps);
                            s.changed(cx)
                        });
                    })
                    .disabled(self.row.jump.contains(&j.id))
                })
                .collect()
        };
        let (id, key) = if auth {
            ("editor-auth-add", "ui-editor-auth-add")
        } else {
            ("editor-jump-add", "ui-editor-jump-add")
        };
        let button = ui::control(id, t(key), theme)
            .disabled(items.iter().all(|i| i.disabled))
            .h(px(m.h32))
            .gap(px(m.spacing[1]))
            .px(px(m.spacing[2]))
            .rounded(px(m.radius))
            .hover(|d| d.bg(theme.color(HoverRow)))
            .child(icon(Glyph::Plus, px(m.icon), theme.color(Icon)))
            .child(t(key));
        ui::menu(items).build((gpui_kit::ElementId::from(id), "menu"), button, theme)
    }
}
