//! Mirrors FilesToolbar.swift. Breadcrumb levels always go to remote paths. A Windows host shows them as its own.
//! The new folder can arrive before the answer to the path that asked for it and close the field first (`apply`), so the
//! answer gives the focus to the list also then, unless a control has it by now.
use super::*;
use model::Nav;
pub(crate) fn focus_path(f: Entity<FilesStore>, w: &mut Window, cx: &mut App) -> bool {
    let Some(input) = f.read(cx).path.clone() else { return false };
    let handle = input.focus_handle(cx);
    if !handle.is_rendered(w) {
        return false;
    }
    handle.focus(w, cx);
    true
}
fn toggle_follow(files: &Entity<FilesStore>, silent: bool, w: &mut Window, cx: &mut App) {
    let (model, on, session) = files.read_with(cx, |s, _| (s.core.files(), s.browser.snapshot.follow, s.browser.session.clone()));
    let Some(session) = session.filter(|_| silent) else {
        return files.update(cx, |s, cx| s.run(async move { model.set_follow(!on).await }, cx));
    };
    let prompt = match model.follow_prompt(session) {
        Ok(prompt) => prompt,
        Err(refused) => return files.update(cx, |s, cx| s.run(async move { Err(refused) }, cx)),
    };
    let (files, text) = (files.clone(), prompt.text);
    crate::sheet::ask(
        move |_| ui::confirm_dialog(text.title.clone(), text.message.clone(), text.action.clone(), false),
        |_| true,
        move |yes, _, cx| {
            if yes {
                files.update(cx, |s, cx| {
                    let model = s.core.files();
                    s.run(async move { model.enable_follow(prompt.connection).await }, cx)
                })
            }
        },
        w,
        cx,
    )
}
pub(super) fn edit(f: &Entity<FilesStore>, filter: bool, focus: bool, w: &mut Window, cx: &mut App) {
    f.update(cx, |s, cx| {
        let snap = &s.browser.snapshot;
        let (label, value) = if filter {
            ("ui-files-filter", &snap.filter)
        } else {
            ("ui-files-path", &shown(snap, &snap.path))
        };
        let input = ui::input_state(t(label), t(label), false, w, cx);
        ui::fill_input(&input, value.clone(), w, cx);
        if focus {
            input.focus_handle(cx).focus(w, cx);
        }
        if filter {
            cx.subscribe(&input, |s, i, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && !i.read(cx).is_composing()
                    && let Some(id) = s.browser.session.clone()
                {
                    s.filtering = true;
                    s.core.files().set_filter(id, ui::input_value(&i, cx).to_string());
                    s.refresh(cx)
                }
            })
            .detach();
        }
        ui::on_enter(&input, w, cx, move |s, i, _, w, cx| {
            if !filter {
                let Some(p) = s.browser.place.clone() else { return };
                let text = ui::input_value(i, cx);
                let input = i.clone();
                let model = s.core.files();
                let since = s.error.since();
                cx.spawn_in(w, async move |weak, cx| {
                    let result = model.go(p.session.clone(), text.to_string()).await;
                    let _ = weak.update_in(cx, |s, w, cx| {
                        let open = s.path.is_some();
                        if open && (s.path.as_ref() != Some(&input) || ui::input_value(&input, cx) != text) {
                            return;
                        }
                        if result.is_ok() {
                            s.path = None;
                            let field = input.focus_handle(cx);
                            if w.focused(cx).is_none_or(|f| f == field || f.contains(&s.focus, w)) {
                                s.focus.focus(w, cx)
                            }
                        }
                        if open {
                            s.error.settle(since, result)
                        }
                        cx.notify()
                    });
                })
                .detach();
                return;
            }
            s.focus.focus(w, cx);
            cx.notify()
        });
        if filter {
            s.filtering |= focus;
            s.filter = Some(input)
        } else {
            s.path = Some(input)
        }
        cx.notify()
    })
}
pub(super) fn shown(snap: &FilesSnapshot, path: &str) -> String {
    if snap.windows { shown_path(path) } else { path.to_owned() }
}
pub(super) fn turning(selector: &'static str, theme: &Theme) -> AnyElement {
    div()
        .flex_none()
        .debug_selector(move || selector.into())
        .child(ui::spinner(theme))
        .into_any_element()
}
fn levels(path: &str) -> Vec<String> {
    let mut result = vec!["/".to_owned()];
    let mut current = String::new();
    for part in path.split('/').filter(|x| !x.is_empty()) {
        current.push('/');
        current.push_str(part);
        result.push(current.clone())
    }
    result
}
impl Panel {
    pub(super) fn toolbar(&self, cx: &App) -> Div {
        let s = self.0.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let files = &s.features.files;
        let f = files.read(cx);
        let b = &f.browser;
        let snap = &b.snapshot;
        let ready = snap.status == FilesStatus::Ready;
        let refresh = ready || snap.status == FilesStatus::Failed;
        let btn = |id: &'static str, label: &str, glyph: Icon, enabled: bool| {
            ui::icon_button(t(label), glyph, ui::IconButtonSize::Inline)
                .id(id)
                .frame(m.h24, m.radius)
                .look(ui::IconLook::Tool)
                .ink(TextSecondary)
                .disabled(!enabled)
        };
        let up = files.clone();
        let mut bar = div()
            .flex()
            .flex_none()
            .h(px(m.h36))
            .px(px(m.spacing[1]))
            .min_w_0()
            .items_center()
            .gap(px(m.spacing[0]))
            .child(
                btn("files-up", "ui-files-up", Icon::ArrowUp, ready && snap.path != "/")
                    .on_click(move |_, _, cx| up.update(cx, |s, cx| s.navigate(Nav::Up, cx)))
                    .build(theme),
            );
        let path = files.clone();
        let mut crumbs = div().flex().items_center().overflow_hidden().flex_1().flex_basis(px(m.h44 * 2.)).min_w_0();
        let leaving = snap.opening.as_ref().is_some_and(|o| o.row.is_none());
        if let Some(input) = &f.path {
            let owner = files.clone();
            crumbs = crumbs.children(leaving.then(|| turning("files-path-opening", theme))).child(
                div().flex_1().child(
                    ui::text_input(input, theme)
                        .mono(true)
                        .on_escape(move |_, w, cx| {
                            owner.update(cx, |s, cx| {
                                s.path = None;
                                s.focus.focus(w, cx);
                                cx.notify()
                            })
                        })
                        .build(),
                ),
            )
        } else {
            let parts = levels(&snap.path);
            let skip = parts.len().saturating_sub(3);
            let last = parts.len() - 1;
            let drives = snap.windows && last > 0;
            let root = files.clone();
            let enabled = refresh && !snap.path.is_empty();
            crumbs = crumbs.child(
                ui::control("files-root", t("ui-files-root"), theme)
                    .disabled(!enabled)
                    .h(px(m.h24))
                    .w(px(if drives { m.h24 } else { m.h40 }))
                    .rounded(px(m.radius))
                    .hover(|h| h.bg(theme.color(HoverButton)))
                    .gap(px(m.spacing[1]))
                    .child(if leaving {
                        turning("files-path-opening", theme)
                    } else {
                        let color = theme.color(if enabled { TextSecondary } else { TextTertiary });
                        icon(Icon::Folder, px(m.icon_small), color).into_any_element()
                    })
                    .when(!drives, |e| e.child("/"))
                    .on_click(move |_, _, cx| root.update(cx, |s, cx| s.navigate(Nav::Go("/".into()), cx))),
            );
            if skip > 0 {
                let items = parts[1..=skip]
                    .iter()
                    .map(|dir| {
                        let owner = files.clone();
                        let dir = dir.clone();
                        ui::MenuItem::new(shown(snap, &dir), Icon::Folder, move |_, cx| {
                            owner.update(cx, |s, cx| s.navigate(Nav::Go(dir.clone()), cx))
                        })
                    })
                    .collect();
                crumbs = crumbs.child(ui::menu(items).build(
                    "ancestors",
                    btn("files-ancestors", "ui-files-ancestors", Icon::DotsThree, true).trigger(theme),
                    theme,
                ))
            }
            for (i, dir) in parts.into_iter().enumerate().skip(skip + 1) {
                let owner = files.clone();
                let label = dir.rsplit('/').next().unwrap();
                crumbs = crumbs.child(icon(Icon::CaretRight, px(m.icon_small), theme.color(TextSecondary)));
                crumbs = crumbs.child(
                    ui::control(("level", i), shown(snap, &dir), theme)
                        .h(px(m.h28))
                        .px(px(m.spacing[1]))
                        .min_w_0()
                        .rounded(px(m.radius))
                        .hover(|d| d.bg(theme.color(HoverButton)))
                        .text_color(theme.color(TextSecondary))
                        .when(i == last, |d| d.font_weight(ui::SEMIBOLD).text_color(theme.color(TextEmphasis)))
                        .child(div().truncate().child(label.to_owned()))
                        .disabled(!refresh)
                        .on_click(move |_, _, cx| owner.update(cx, |s, cx| s.navigate(Nav::Go(dir.clone()), cx))),
                )
            }
            crumbs = crumbs.child(
                ui::control("files-edit-path", t("ui-files-path"), theme)
                    .disabled(!refresh || snap.path.is_empty())
                    .flex_1()
                    .min_w(px(m.h24))
                    .h(px(m.h28))
                    .on_click(move |_, w, cx| edit(&path, false, true, w, cx)),
            );
        }
        let follow = snap.follow;
        let owner = files.clone();
        let cwd = s
            .sessions()
            .sessions
            .iter()
            .find(|v| Some(&v.id) == b.session.as_ref())
            .and_then(|v| v.cwd.as_ref())
            .is_some();
        let silent = b.session.is_some() && snap.status != FilesStatus::Offline && !cwd;
        let hint = t(if silent { "ui-files-follow-unreported" } else { "ui-tip-files-follow" });
        let label = t("ui-files-follow");
        let turn = owner.clone();
        let switch =
            ui::toggle(label.clone(), follow && !silent, ui::ButtonState::Normal, theme).on_change(move |_, _, w, cx| toggle_follow(&turn, silent, w, cx));
        let follow = div()
            .flex()
            .items_center()
            .gap(px(m.spacing[0]))
            .text_size(px(m.body))
            .text_color(theme.color(TextSecondary))
            .child(
                div()
                    .id("files-follow")
                    .debug_selector(|| "files-follow".into())
                    .min_w_0()
                    .truncate()
                    .child(label)
                    .on_click(move |_, w, cx| toggle_follow(&owner, silent, w, cx)),
            )
            .child(div().flex_none().child(switch));
        bar = bar
            .child(crumbs)
            .child(ui::tooltip("files-follow-tip", hint, follow, theme).min_w_0().flex_shrink(1000.));
        let choices = [false, true].map(|dirs| {
            let owner = files.clone();
            let (key, glyph) = if dirs {
                ("ui-files-upload-folder", Icon::Folder)
            } else {
                ("ui-files-upload-files", Icon::File)
            };
            ui::MenuItem::new(t(key), glyph, move |_, cx| owner.update(cx, |s, cx| s.choose(dirs, cx)))
        });
        bar = bar.child(ui::menu(choices.into()).build(
            "files-upload-menu",
            btn("files-upload", "ui-files-upload", Icon::TrayArrowUp, snap.actionable).trigger(theme),
            theme,
        ));
        for (id, a, glyph, on) in [
            (
                "files-download",
                FileAction::Download,
                Icon::TrayArrowDown,
                snap.actionable && !b.selection.is_empty(),
            ),
            ("files-new-folder", FileAction::NewFolder, Icon::FolderPlus, snap.actionable),
            ("files-refresh", FileAction::Refresh, Icon::ArrowClockwise, refresh),
        ] {
            let store = self.0.clone();
            bar = bar.child(
                btn(id, actions::label(a), glyph, on)
                    .when(a == FileAction::Refresh, |b| b.animate_icon())
                    .on_click(move |_, w, cx| {
                        if a == FileAction::Refresh {
                            store.read(cx).features.files.clone().update(cx, |s, cx| s.navigate(Nav::Refresh, cx))
                        } else {
                            actions::perform(&store, a, w, cx)
                        }
                    })
                    .build(theme),
            )
        }
        let owner = files.clone();
        let hidden = snap.show_hidden;
        let visibility = ui::MenuItem::choice(t("ui-files-show-hidden"), hidden, move |_, cx| {
            owner.update(cx, |s, cx| {
                let model = s.core.files();
                s.run(async move { model.set_show_hidden(!hidden).await }, cx)
            })
        });
        let owner = files.clone();
        let items = vec![
            visibility,
            ui::MenuItem::new(t("ui-files-filter"), Icon::FunnelSimple, move |w, cx| {
                if owner.read(cx).filter.is_none() {
                    edit(&owner, true, true, w, cx)
                } else {
                    owner.update(cx, |s, cx| {
                        s.filter = None;
                        s.filtering = false;
                        s.clear_filter(cx);
                        cx.notify()
                    })
                }
            }),
        ];
        bar.child(ui::menu(items).build("files-options", btn("files-more", "ui-more", Icon::DotsThree, true).trigger(theme), theme))
    }
}
