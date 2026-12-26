//! Mirrors RokanViews/Ai/AiSecrets.swift. Disclosure is bound to the selected
//! secret, detail ticket and mounted inspector. Copy never reveals the value.
use super::*;
pub fn glyph(platform: SecretPlatform) -> Glyph {
    match platform {
        SecretPlatform::Cloudflare => Glyph::Cloud,
        SecretPlatform::Aws => Glyph::HardDrives,
        SecretPlatform::Spaceship => Glyph::Globe,
        SecretPlatform::Github => Glyph::Code,
        SecretPlatform::Other => Glyph::Key,
    }
}
pub fn edit(store: Entity<Store>, row: Option<PlatformSecretRow>, w: &mut Window, cx: &mut App) {
    let request = store.read(cx).core().ai().edit_secret(row);
    sheets::open(store, request, w, cx)
}
fn import(store: Entity<Store>, w: &mut Window, cx: &mut App) {
    let model = store.read(cx).core().ai();
    let ticket = model.begin_editor();
    let picker = crate::lock::choose_file(cx);
    w.spawn(cx, async move |cx| {
        let path = picker.await;
        if !model.presented(ticket) {
            return;
        }
        match path {
            Ok(Some(path)) => {
                let _ = cx.update(|w, cx| secret_form::preview(store, path.to_string_lossy().into_owned(), w, cx));
            }
            Err(error) => model.set_error(Some(error)),
            _ => {}
        }
    })
    .detach()
}
fn notice(path: &str, ai: &AiStore, theme: &Theme) -> Div {
    let model = ai.model.clone();
    let dismiss = model.clone();
    let m = &theme.metrics;
    let name = std::path::Path::new(path).file_name().unwrap_or_default().to_string_lossy();
    let state = if ai.state.saving { ui::ButtonState::Disabled } else { Normal };
    ui::panel_header(theme)
        .debug_selector(|| "ai-secret-imported".into())
        .h(px(m.h44))
        .child(
            ui::warning_text("ai-secret-imported", format!("{} · {name}", t("ui-ai-secret-plaintext")), theme)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .child(
            ui::button(t("ui-ai-secret-trash"), Secondary, Compact)
                .id("ai-trash")
                .disabled(ai.state.saving)
                .on_click(move |_, _, cx| {
                    if let Some(request) = model.trash_import() {
                        let model = model.clone();
                        cx.spawn(async move |_| {
                            if let Ok(AiResult::Trash { source, .. }) = request.wait().await
                                && model.current_import(source)
                            {
                                model.dismiss_import_notice()
                            }
                        })
                        .detach()
                    }
                })
                .build(theme),
        )
        .child(
            ui::icon_button(t("ui-close"), Glyph::X, ui::IconButtonSize::Inline)
                .state(state)
                .on_click(move |_, _, _| dismiss.dismiss_import_notice())
                .build(theme),
        )
}
pub fn page(store: &Entity<Store>, list: &ui::list_nav::ListFocus, scroll: &gpui_kit::ScrollHandle, cx: &Context<page::Page>) -> Div {
    let s = store.read(cx);
    let theme = s.theme();
    let m = &theme.metrics;
    let ai = s.features.ai.read(cx);
    let file = store.clone();
    let new = store.clone();
    let top = header(ui::tooltip("ai-secrets-tip", t("ui-tip-secrets"), t("ui-ai-secrets"), theme), theme)
        .child(div().flex_1())
        .child(
            button("ai-import", "ui-ai-secret-import")
                .on_click(move |_, w, cx| import(file.clone(), w, cx))
                .build(theme),
        )
        .child(
            button("ai-secret-new", "ui-ai-secret-new")
                .icon(Glyph::Plus)
                .on_click(move |_, w, cx| edit(new.clone(), None, w, cx))
                .build(theme),
        );
    let unit = m.spacing[6];
    let columns = |r: Option<&PlatformSecretRow>| {
        div()
            .w_full()
            .flex()
            .gap(px(m.spacing[1]))
            .items_center()
            .child(cell(r.map_or_else(|| t("ui-ai-secret-name"), |r| r.name.clone())).when(r.is_some(), |e| e.font_family(theme.terminal_family.clone())))
            .child(
                div()
                    .w(px(unit * 4.))
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[1]))
                    .when_some(r, |e, r| e.child(icon(glyph(r.platform), px(m.icon), theme.color(Icon))))
                    .child(r.map_or_else(|| t("ui-ai-secret-platform"), |r| platform_label(r.platform))),
            )
            .child(
                div()
                    .w(px(unit * 3.))
                    .child(r.map_or_else(|| t("ui-ai-secret-vars"), |r| r.vars.len().to_string())),
            )
            .child(
                div()
                    .w(px(unit * 5.))
                    .child(r.map_or_else(|| t("ui-ai-last"), |r| r.last_used_at.map_or_else(|| "—".into(), |ts| time(ts, false)))),
            )
            .child(
                div()
                    .w(px(unit * 3.))
                    .truncate()
                    .text_right()
                    .child(r.map_or_else(|| t("ui-ai-secret-keys"), |r| r.key_count.to_string())),
            )
    };
    let carried = ai.catalog.secrets.iter().any(|r| ai.state.secret_selection.as_ref() == Some(&r.id));
    let rows = ai.catalog.secrets.iter().enumerate().map(|(i, r)| {
        let selected = ai.state.secret_selection.as_ref() == Some(&r.id);
        let model = ai.model.clone();
        let id = r.id.clone();
        let target = store.clone();
        let row = r.clone();
        let delete = id.clone();
        let main = ui::control(("ai-secret", i), format!("{} · {}", r.name, platform_label(r.platform)), theme);
        let main = ui::row_semantics(ui::list_nav::rove(main, selected, list), selected, ui::RowKind::Table)
            .h(px(m.h32))
            .flex_1()
            .min_w_0()
            .child(columns(Some(r)))
            .on_click(move |_, _, _| model.select_secret(Some(id.clone())));
        ui::panel_table_row(false, selected, theme)
            .child(main)
            .child(div().w(px(unit * 2.)).flex().when(selected, |e| {
                e.child(
                    ui::icon_button(t("ui-menu-edit"), Glyph::PencilSimple, ui::IconButtonSize::Inline)
                        .on_click(move |_, w, cx| edit(target.clone(), Some(row.clone()), w, cx))
                        .build(theme),
                )
                .child(
                    ui::icon_button(t("ui-ai-secret-delete"), Glyph::Trash, ui::IconButtonSize::Inline)
                        .on_click(move |_, w, cx| prompt::ask(AiQuestion::DeleteSecret { id: delete.clone() }, w, cx).detach())
                        .build(theme),
                )
            }))
    });
    column(theme)
        .debug_selector(|| "ai-secrets".into())
        .child(top)
        .when_some(ai.state.imported_path.as_deref(), |e, path| e.child(notice(path, ai, theme)))
        .child(ui::panel_table_row(true, false, theme).child(columns(None)).child(div().w(px(unit * 2.))))
        .when(ai.catalog.secrets.is_empty(), |e| e.child(line(theme).child(t("ui-ai-secret-empty"))))
        .child(
            ui::list_nav::roving(
                ui::scroll("ai-secret-rows", div().flex_1(), ui::ScrollAxis::Vertical).handle(scroll),
                list,
                carried,
                ui::RowKind::Table,
                t("ui-ai-secrets"),
            )
            .on_key_down(cx.listener(page::Page::key))
            .on_action(cx.listener(page::Page::copy))
            .children(rows),
        )
}
fn variable(feature: Entity<AiStore>, name: String, clipboard: bool, cx: &mut App) {
    let ai = feature.read(cx);
    if !clipboard && ai.values.contains_key(&name) {
        feature.update(cx, |s, cx| {
            s.values.remove(&name);
            if s.values.is_empty() {
                s.model.conceal_secrets()
            }
            cx.notify()
        });
        return;
    }
    let Some(id) = ai.state.secret_selection.clone() else { return };
    let model = ai.model.clone();
    if let Some(request) = model.read_variable(id.clone(), name.clone(), ai.state.detail) {
        cx.spawn(async move |cx| {
            if let Ok(AiResult::Variable { ticket, value }) = request.wait().await
                && model.permits_variable(id, name.clone(), ticket)
            {
                feature.update(cx, |ai, cx| {
                    if clipboard {
                        copy(value, cx)
                    } else {
                        ai.values.insert(name, value);
                        cx.notify()
                    }
                })
            }
        })
        .detach()
    }
}
pub fn inspector(store: &Entity<Store>, [variables, note, access]: [ui::DetailGroup; 3], cx: &App) -> Div {
    let s = store.read(cx);
    let ai = s.features.ai.read(cx);
    let Some(row) = &ai.state.selected_secret else { return div() };
    let theme = s.theme();
    let m = &theme.metrics;
    let target = store.clone();
    let edited = row.clone();
    let top = line(theme)
        .h(px(m.h44))
        .pr(px(m.h32 + m.spacing[1]))
        .child(icon(glyph(row.platform), px(m.icon), theme.color(Icon)))
        .child(cell(row.name.clone()).text_size(px(m.title)).font_weight(ui::SEMIBOLD))
        .child(
            ui::icon_button(t("ui-menu-edit"), Glyph::PencilSimple, ui::IconButtonSize::Inline)
                .on_click(move |_, w, cx| edit(target.clone(), Some(edited.clone()), w, cx))
                .build(theme),
        );
    let vars = row.vars.iter().enumerate().map(|(i, name)| {
        let value = ai
            .values
            .get(name)
            .filter(|_| ai.model.permits_variable(row.id.clone(), name.clone(), ai.state.detail));
        let action = |clipboard, label| {
            let feature = s.features.ai.clone();
            let name = name.clone();
            ui::button(t(label), Secondary, Compact)
                .id((if clipboard { "ai-copy-var" } else { "ai-show" }, i))
                .on_click(move |_, _, cx| variable(feature.clone(), name.clone(), clipboard, cx))
                .build(theme)
        };
        div()
            .py(px(m.spacing[1]))
            .child(
                line(theme)
                    .child(cell(name.clone()).font_family(theme.terminal_family.clone()))
                    .child(action(false, if value.is_some() { "ui-ai-secret-hide" } else { "ui-ai-secret-show" }))
                    .child(action(true, "ui-ai-secret-copy")),
            )
            .child(
                div()
                    .px(px(m.spacing[2]))
                    .font_family(theme.terminal_family.clone())
                    .when(value.is_none(), |e| ui::mask_dots(e, theme))
                    .child(value.cloned().unwrap_or_else(|| "•••".into())),
            )
    });
    let vars = div().when(variables.expanded, |e| e.children(vars));
    let mut count = 0;
    let mut list = div();
    for r in ai.catalog.keys.iter().filter(|r| r.secret_ids.contains(&row.id) && r.active(now())) {
        count += 1;
        list = list.child(
            line(theme)
                .h(px(m.h28))
                .child(icon(Glyph::Key, px(m.icon_small), theme.color(Icon)))
                .child(cell(r.name.clone()))
                .child(ui::mark(tier_label(r.tier), theme)),
        );
    }
    let list = list
        .when(count == 0, |e| {
            e.child(line(theme).debug_selector(|| "ai-no-grants".into()).h(px(m.h28)).child("—"))
        })
        .child(
            div()
                .p(px(m.spacing[2]))
                .text_size(px(m.caption))
                .text_color(theme.color(TextSecondary))
                .child(t("ui-ai-secret-grant-note")),
        );
    column(theme).child(top).child(
        ui::scroll("ai-secret-inspector", div(), ui::ScrollAxis::Vertical)
            .edge_fade(Panel, theme)
            .flex_1()
            .child(variables.render(t("ui-ai-secret-vars"), Some(row.vars.len().to_string()), None, vars, theme))
            .child(
                note.render(
                    t("ui-ai-secret-note"),
                    None,
                    None,
                    div().p(px(m.spacing[2])).child(if row.note.is_empty() { "—".into() } else { row.note.clone() }),
                    theme,
                )
                .mt(px(m.spacing[1])),
            )
            .child(
                access
                    .render(t("ui-ai-secret-keys"), Some(count.to_string()), None, list, theme)
                    .mt(px(m.spacing[1])),
            ),
    )
}
