//! Mirrors Settings/KeysSection.swift and KeysTable.swift. Bind confirmation to the
//! selected record's identity even if a refresh replaces the visible selection.
use super::security::*;
use crate::{
    bridge::Store,
    lock,
    theme::{Theme, ThemeColorName::*},
    ui::*,
};
use gpui_kit::{AnyElement, App, Context, Div, Entity, Window, div, prelude::*, px};
use rokan_app::{
    deployments::{DeleteTarget, PromptAnswer},
    i18n::t,
    icons::Icon as Glyph,
    keys::{KeyRow, KeyTone},
    text::TextQuery,
};
use std::io::Read;

pub(super) const SECTION: super::Section = super::Section {
    id: "settings-keys",
    title: "ui-settings-keys",
    view: |view, w, cx| {
        let vault = mount(Page::Keys, &view.store, w, cx);
        if let Some(known) = view.known_hosts.take() {
            vault.update(cx, |s, cx| s.select_tab(known, w, cx));
        }
        div().child(vault)
    },
};

pub fn section(store: &Entity<Store>, window: &mut Window, cx: &mut App) -> AnyElement {
    mount(Page::Keys, store, window, cx).into_any_element()
}
fn read_key(input: impl Read) -> Result<rokan_app::app::Zeroizing<String>, String> {
    const LIMIT: usize = 1 << 20;
    let bytes = lock::read_secret(input, LIMIT + 1).map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT {
        return Err(t("ui-key-file-too-large"));
    }
    Ok(rokan_app::app::Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned()))
}
fn state(key: &KeyRow, theme: &Theme) -> AnyElement {
    let (color, warning) = match key.state_tone {
        KeyTone::Normal => (TextSecondary, false),
        KeyTone::Muted => (TextTertiary, false),
        KeyTone::Warning => (StatusWarn, true),
    };
    let color = theme.color(color);
    let label = div()
        .flex()
        .items_center()
        .gap(px(theme.metrics.spacing[1]))
        .text_color(color)
        .when(warning, |e| {
            let icon = crate::icons::icon(Glyph::Warning, px(theme.metrics.icon_small), color);
            e.child(div().debug_selector(|| "key-warning".into()).flex_none().child(icon))
        })
        .child(div().min_w_0().truncate().child(key.state.clone()));
    match &key.state_tip {
        Some(tip) => tooltip("key-state", tip.clone(), label, theme).into_any_element(),
        None => label.into_any_element(),
    }
}
fn copy(store: &Entity<Store>, id: &str, cx: &mut App) {
    let core = store.read(cx).core();
    if core.state().lock.locked {
        return;
    }
    let keys = core.keys();
    keys.select(id.to_owned());
    if let Some(detail) = keys.state().selected
        && detail.id == id
    {
        clipboard::copy(detail.public_key, cx)
    }
}
impl Vault {
    pub(super) fn pick_key(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let guard = self.tickets.next(self.store.read(cx));
        self.file = None;
        self.error = None;
        self.busy = true;
        let picker = lock::choose_file(cx);
        cx.notify();
        cx.spawn_in(w, async move |weak, cx| {
            let result = match picker.await {
                Ok(Some(path)) => {
                    cx.background_executor()
                        .spawn(async move {
                            let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
                            read_key(file).map(|text| Some((path.file_name().unwrap_or_default().to_string_lossy().into_owned(), text)))
                        })
                        .await
                }
                Ok(None) => Ok(None),
                Err(e) => Err(e),
            };
            guard.apply(&weak, cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(file) => s.file = file,
                    Err(e) => s.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach()
    }
    pub(super) fn submit_key(&mut self, sheet: Sheet, w: &mut Window, cx: &mut Context<Self>) {
        let name = input_value(&self.name, cx).to_string();
        let id = self.key_id.clone();
        match sheet {
            Sheet::Generate => self.run(w, cx, async move |core| {
                core.keys().generate(name).await?;
                Ok(Next::Close)
            }),
            Sheet::Import => {
                let Some((_, mut text)) = self.file.take() else { return };
                let mut pass = lock::take(&self.passphrase, w, cx);
                self.run(w, cx, async move |core| {
                    core.keys()
                        .import(name, std::mem::take(&mut *text), (!pass.is_empty()).then(|| std::mem::take(&mut *pass)))
                        .await?;
                    Ok(Next::Close)
                })
            }
            Sheet::Rename => self.run(w, cx, async move |core| {
                core.keys().rename(id, name).await?;
                Ok(Next::Close)
            }),
            Sheet::Delete => self.run(w, cx, async move |core| Ok(Next::Revoke(core.begin_delete(DeleteTarget::Key { id }).await))),
            Sheet::Forget => {
                let Some(host) = self.host.clone() else { return };
                self.run(w, cx, async move |core| {
                    core.keys().remove_known_host(host.host, host.port, host.fingerprint).await?;
                    Ok(Next::Close)
                })
            }
            Sheet::Revoke => self.answer(PromptAnswer::Action, w, cx),
            _ => {}
        }
    }
    fn answer(&mut self, answer: PromptAnswer, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(prompt) = self.prompt.as_ref() {
            let ticket = prompt.ticket;
            self.run(w, cx, async move |core| Ok(Next::Revoke(core.answer_revoke(ticket, answer).await)))
        }
    }
    pub(super) fn confirm_key(&self, sheet: Sheet, cx: &Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let theme = store.theme();
        let mut detail = vstack(theme.metrics.spacing[2]);
        let dialog = if let Some(p) = &self.prompt {
            if let Some(warning) = &p.warning {
                detail = detail.child(warning.clone())
            }
            if let Some(other) = &p.other {
                detail = detail.child(
                    button(other.clone(), ButtonKind::Secondary, ControlSize::Regular)
                        .disabled(self.busy || self.life.closing())
                        .on_click(cx.listener(|s, _, w, cx| s.answer(PromptAnswer::Other, w, cx)))
                        .no_return()
                        .build(theme),
                );
            }
            confirm_dialog(p.title.clone(), p.message.clone(), p.action.clone(), true)
        } else if let Some(host) = &self.host {
            confirm_dialog(
                crate::overview::arg("ui-known-host-remove-confirm", "host", host.authority.clone()),
                format!("{}\n\n{}", host.fingerprint, t("ui-known-host-remove-note")),
                t("ui-known-host-remove"),
                true,
            )
        } else {
            confirm_dialog(t("ui-key-delete-confirm"), input_value(&self.name, cx), t("ui-key-delete"), true)
        };
        if let Some(error) = &self.error {
            detail = detail.child(error_text("key-error", error.clone(), theme))
        }
        dialog
            .detail(detail)
            .life(self.life)
            .on_exit(cx.listener(|s, _, w, cx| s.close(w, cx)))
            .build(
                theme,
                cx.listener(move |s, yes: &bool, w, cx| {
                    if s.busy || s.life.closing() {
                        return;
                    }
                    if *yes {
                        s.submit_key(sheet, w, cx)
                    } else if sheet == Sheet::Revoke {
                        s.answer(PromptAnswer::Cancel, w, cx)
                    } else {
                        s.life.close(cx);
                    }
                }),
            )
            .into_any_element()
    }
    fn select_tab(&mut self, known: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.known = known;
        fill_input(&self.filter, "", w, cx);
        cx.notify()
    }
    pub(super) fn keys(&self, progress: [motion::Expansion; 5], cx: &mut Context<Self>) -> Div {
        let selected = usize::from(self.known);
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let data = store.keys();
        let mut tabs = gpui_kit::base::Tabs::new("keys-tabs").flex().gap(px(m.spacing[3]));
        for (index, (id, label, count)) in [
            ("keys-tab-keys", "ui-keys-tab", data.keys.len()),
            ("keys-tab-known-hosts", "ui-known-hosts", data.known_hosts.len()),
        ]
        .into_iter()
        .enumerate()
        {
            let mut choice = Choice::new(t(label)).detail(count.to_string());
            if index == 1 {
                choice = choice.help(t("ui-tip-known-hosts"))
            }
            let tab = panel_tab(id, choice, index == selected, theme)
                .set_position(index + 1, 2)
                .on_click(cx.listener(move |s, _, w, cx| s.select_tab(index == 1, w, cx)));
            tabs = tabs.child(tab);
        }
        let mut header = hstack(theme.metrics.spacing[1])
            .debug_selector(|| if self.known { "known-hosts-tab".into() } else { "keys-tab".into() })
            .w_full()
            .min_h(px(m.h44))
            .flex_wrap()
            .gap(px(m.spacing[3]))
            .px(px(m.spacing[6]))
            .border_b(px(m.separator))
            .border_color(theme.color(Separator))
            .child(
                div()
                    .text_size(px(m.dialog_title))
                    .font_weight(SEMIBOLD)
                    .text_color(theme.color(TextEmphasis))
                    .child(t("ui-keys-title")),
            )
            .child(tabs)
            .child(div().flex_1());
        if self.known {
            header = header.child(
                div()
                    .w(px(m.detail_width))
                    .child(text_input(&self.filter, theme).icon(Glyph::MagnifyingGlass).build()),
            );
        } else {
            for (sheet, id, label, icon) in [
                (Sheet::Import, "key-import", "ui-key-import", Glyph::DownloadSimple),
                (Sheet::Generate, "key-generate", "ui-key-generate", Glyph::Plus),
            ] {
                header = header.child(
                    button(format!("{}…", t(label)), ButtonKind::Secondary, ControlSize::Compact)
                        .id(id)
                        .icon(icon)
                        .disabled(self.busy)
                        .on_click(cx.listener(move |s, _, w, cx| s.open(sheet, w, cx)))
                        .build(theme),
                );
            }
        }
        let entity = cx.entity().downgrade();
        let header = div().flex_none().w_full().child(header).on_children_prepainted(move |bounds, _, cx| {
            if let Some(first) = bounds.first() {
                let width = f32::from(first.size.width);
                let _ = entity.update(cx, |s, cx| {
                    if s.width != width {
                        s.width = width;
                        cx.notify()
                    }
                });
            }
        });
        let mut content = vstack(m.spacing[4]).w_full().p(px(m.spacing[6]));
        if let Some(error) = &data.refresh_error {
            content = content.child(error_text("keys-error", error.clone(), theme))
        }
        let mut side = None;
        if self.known {
            content = content.child(self.hosts(cx));
        } else {
            let width = self.width - 2. * m.spacing[6];
            let beside = data.selected.is_some() && width >= m.detail_width + m.h28 * 8.5 + m.h24 * 2. + m.spacing[1] + 4. * m.spacing[3];
            content = content.child(self.root_card(cx));
            if !data.keys.is_empty() {
                content = content.child(self.table(if beside { width - m.detail_width } else { width }, cx));
            }
            if data.selected.is_some() {
                let detail = self.detail(progress, cx).p(px(m.spacing[4])).bg(theme.color(Panel));
                if beside {
                    side = Some(scroll(
                        "key-detail-scroll",
                        div()
                            .debug_selector(|| "key-detail".into())
                            .w(px(m.detail_width))
                            .flex_none()
                            .h_full()
                            .border_l(px(m.separator))
                            .border_color(theme.color(Separator))
                            .bg(theme.color(Panel))
                            .child(detail),
                        ScrollAxis::Vertical,
                    ));
                } else {
                    content = content.child(detail.rounded(px(m.radius)));
                }
            }
        }
        div().size_full().flex().flex_col().child(header).child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(scroll("keys-scroll", div().flex_1().min_w_0().h_full().child(content), ScrollAxis::Vertical))
                .children(side),
        )
    }
    fn table(&self, width: f32, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let mut widths = [4., 4.5, 4., 3., 4.5, 3.].map(|n| m.h28 * n);
        let mut used = widths.iter().sum::<f32>() + m.h24 * 2. + m.spacing[1] + m.spacing[3] * 8.;
        let mut visible = [true; 6];
        for i in [5, 3, 1, 2] {
            if used <= width {
                break;
            }
            used -= widths[i] + m.spacing[3];
            visible[i] = false;
        }
        let flexible = [0, 2, 3].into_iter().filter(|&i| visible[i]);
        let extra = (width - used - 2. * m.separator).max(0.) / flexible.clone().count() as f32;
        for i in flexible {
            widths[i] += extra;
        }
        let mut columns = Vec::new();
        for (i, id) in [
            "ui-key-name",
            "ui-key-algorithm",
            "ui-key-fingerprint",
            "ui-key-related",
            "ui-key-state",
            "ui-key-created",
        ]
        .iter()
        .enumerate()
        {
            if visible[i] {
                let help = (*id == "ui-key-fingerprint").then(|| t("ui-tip-col-fingerprint"));
                columns.push(Column::new(t(id), (widths[i] + m.spacing[3]) / m.scale).help(help))
            }
        }
        let rows = store.keys().keys.len();
        let entity = cx.entity();
        let grid = table(columns, rows, move |i, _, _, cx| {
            let this = entity.read(cx);
            let store = this.store.read(cx);
            let theme = store.theme();
            let Some(key) = store.keys().keys.get(i) else { return div().id(i) };
            let selected = store.keys().selected.as_ref().is_some_and(|v| v.id == key.id);
            let id = key.id.clone();
            let model = store.core().keys();
            let users = if key.used_by.is_empty() { t("ui-key-unused") } else { key.used_by.join(", ") };
            let line = div().id(gpui_kit::SharedString::from(id.clone())).flex().items_center().child(RowHover);
            let mut line = selectable(line, selected, RowKind::Table, theme).on_click(move |_, _, _| model.select(id.clone()));
            for (j, text) in [&key.name, &key.kind, &key.fingerprint, &users, &key.state, &key.created]
                .into_iter()
                .enumerate()
            {
                if visible[j] {
                    if j == 0 {
                        let id = key.id.clone();
                        let model = store.core().keys();
                        let name = control("key-select", key.name.clone(), theme)
                            .selected(selected)
                            .w(px(widths[j] + theme.metrics.spacing[3]))
                            .h_full()
                            .px(px(theme.metrics.spacing[1]))
                            .gap(px(theme.metrics.spacing[1]))
                            .child(crate::icons::icon(
                                rokan_app::icons::Icon::Key,
                                px(theme.metrics.icon_small),
                                theme.color(TextTertiary),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .line_height(px(theme.metrics.body + theme.metrics.spacing[0]))
                                    .child(div().truncate().text_ellipsis_middle().child(key.name.clone()))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(theme.metrics.caption))
                                            .text_color(theme.color(TextTertiary))
                                            .child(key.source.clone()),
                                    ),
                            )
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                model.select(id.clone())
                            });
                        let mut items = this.key_menu(key, &entity);
                        let store = this.store.clone();
                        let id = key.id.clone();
                        items.insert(0, MenuItem::new(t("ui-key-copy"), Glyph::Copy, move |_, cx| copy(&store, &id, cx)));
                        line = line.child(menu(items).context("key-context", name, theme));
                        continue;
                    }
                    line = line.child(
                        div()
                            .flex_none()
                            .w(px(widths[j] + theme.metrics.spacing[3]))
                            .px(px(theme.metrics.spacing[1]))
                            .truncate()
                            .when(j == 2, |e| e.font_family(theme.terminal_family.clone()).text_ellipsis_middle())
                            .map(|e| if j == 4 { e.child(state(key, theme)) } else { e.child(text.clone()) }),
                    )
                }
            }
            let buttons = row_actions(this.row_actions(key, &entity, cx), selected, theme);
            line.child(div().flex_1()).child(buttons)
        })
        .build_with_height("keys-table", m.h40, theme);
        div()
            .w_full()
            .flex_none()
            .h(px(m.h28 + m.h40 * rows.min(10) as f32 + 2. * m.separator))
            .px(px(m.spacing[1]))
            .rounded(px(m.radius_panel))
            .bg(theme.color(Panel))
            .border(px(m.separator))
            .border_color(theme.color(Separator))
            .overflow_hidden()
            .child(grid)
    }
    fn key_menu(&self, key: &KeyRow, entity: &Entity<Self>) -> Vec<MenuItem> {
        [
            (Sheet::Rename, "ui-key-rename", Glyph::PencilSimple),
            (Sheet::Delete, "ui-key-delete", Glyph::Trash),
        ]
        .into_iter()
        .map(|(sheet, label, glyph)| {
            let id = key.id.clone();
            let name = key.name.clone();
            let entity = entity.downgrade();
            let mut item = MenuItem::new(format!("{}…", t(label)), glyph, move |w, cx| {
                let _ = entity.update(cx, |s, cx| {
                    if s.busy {
                        return;
                    }
                    s.store.read(cx).core().keys().select(id.clone());
                    s.open(sheet, w, cx);
                    s.key_id = id.clone();
                    fill_input(&s.name, name.clone(), w, cx);
                });
            })
            .disabled(self.busy);
            item.destructive = sheet == Sheet::Delete;
            item
        })
        .collect()
    }
    pub(super) fn more(&self, key: &KeyRow, entity: &Entity<Self>, cx: &App) -> AnyElement {
        self.more_menu(self.key_menu(key, entity), self.busy || self.store.read(cx).keys().busy, cx)
    }
    fn more_menu(&self, items: Vec<MenuItem>, disabled: bool, cx: &App) -> AnyElement {
        let theme = self.store.read(cx).theme();
        let trigger = icon_button(t("ui-more"), Glyph::DotsThree, IconButtonSize::Inline)
            .id("key-more")
            .look(IconLook::Bare)
            .disabled(disabled)
            .trigger(theme);
        menu(items).build("key-menu", trigger, theme).into_any_element()
    }
    fn row_actions(&self, key: &KeyRow, entity: &Entity<Self>, cx: &App) -> Div {
        let theme = self.store.read(cx).theme();
        let store = self.store.clone();
        let id = key.id.clone();
        hstack(theme.metrics.spacing[1])
            .child(
                icon_button(t("ui-key-copy"), Glyph::Copy, IconButtonSize::Inline)
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        copy(&store, &id, cx)
                    })
                    .build(theme),
            )
            .child(self.more(key, entity, cx))
    }
    fn hosts(&self, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let theme = store.theme();
        let query = TextQuery::new(input_value(&self.filter, cx).trim());
        let m = &theme.metrics;
        let mut grid = vstack(m.spacing[1])
            .w_full()
            .p(px(m.spacing[2]))
            .bg(theme.color(Panel))
            .rounded(px(m.radius_panel));
        let mut empty = true;
        let cell = |(i, text): (usize, String)| {
            let widths = [4., 7., 10., 0., 6., 4.];
            div()
                .min_w_0()
                .truncate()
                .text_ellipsis_middle()
                .when(i == 3, |e| e.flex_1().min_w(px(m.h44)))
                .when(i != 3, |e| e.w(px(m.body * widths[i])))
                .child(text)
        };
        for host in &store.keys().known_hosts {
            if ![&host.authority, &host.algorithm, &host.fingerprint, &host.added]
                .into_iter()
                .chain(&host.used_by)
                .any(|s| query.matches(s))
            {
                continue;
            }
            if empty {
                grid = grid.child(
                    hstack(m.spacing[2])
                        .text_size(px(m.caption))
                        .text_color(theme.color(TextSecondary))
                        .children(
                            [
                                "ui-known-host",
                                "ui-import-address",
                                "ui-known-host-type",
                                "ui-key-fingerprint",
                                "ui-known-host-added",
                                "ui-known-host-used-by",
                            ]
                            .map(t)
                            .into_iter()
                            .enumerate()
                            .map(|(i, title)| {
                                let head = cell((i, title));
                                if i == 3 {
                                    tooltip("fingerprint-tip", t("ui-tip-col-fingerprint"), head.w_full(), theme)
                                        .flex()
                                        .flex_1()
                                        .min_w(px(m.h44))
                                        .into_any_element()
                                } else {
                                    head.into_any_element()
                                }
                            }),
                        )
                        .child(div().flex_none().w(px(m.h24))),
                );
                empty = false;
            }
            let record = host.clone();
            let fingerprint = host.fingerprint.clone();
            let copy = MenuItem::new(t("ui-copy-fingerprint"), Glyph::Copy, move |_, cx| clipboard::copy(fingerprint.clone(), cx));
            let entity = cx.entity().downgrade();
            let mut remove = MenuItem::new(format!("{}…", t("ui-known-host-remove")), Glyph::Trash, move |w, cx| {
                let _ = entity.update(cx, |s, cx| {
                    if !s.busy && !s.store.read(cx).keys().busy {
                        s.open(Sheet::Forget, w, cx);
                        s.host = Some(record.clone());
                    }
                });
            })
            .disabled(self.busy || store.keys().busy);
            remove.destructive = true;
            let values = [
                host.used_by.first().unwrap_or(&host.host).clone(),
                host.authority.clone(),
                host.algorithm.clone(),
                host.fingerprint.clone(),
                host.added.clone(),
                if host.used_by.is_empty() {
                    t("ui-key-unused")
                } else {
                    host.used_by.join(", ")
                },
            ];
            grid = grid.child(
                hstack(m.spacing[2])
                    .id(gpui_kit::SharedString::from(host.authority.clone() + &host.fingerprint))
                    .children(
                        values
                            .into_iter()
                            .enumerate()
                            .map(|(i, text)| cell((i, text)).when(matches!(i, 1 | 3), |e| e.font_family(theme.terminal_family.clone()))),
                    )
                    .child(self.more_menu(vec![copy, remove], false, cx)),
            );
        }
        if empty {
            return div().text_color(theme.color(TextTertiary)).child(t(if store.keys().known_hosts.is_empty() {
                "ui-known-hosts-empty"
            } else {
                "ui-search-empty"
            }));
        }
        grid
    }
}
#[cfg(test)]
mod tests {
    use super::super::security::{
        tests::{setup, submit},
        *,
    };
    use crate::shell::tests::shutdown;
    use gpui_kit::TestAppContext;
    #[test]
    fn key_file_limit() {
        for (len, accepted) in [(1 << 20, true), ((1 << 20) + 1, false)] {
            assert_eq!(super::read_key(vec![b'x'; len].as_slice()).is_ok(), accepted);
        }
    }
    #[gpui_kit::test]
    fn the_state_of_a_key_explains_itself(cx: &mut TestAppContext) {
        use gpui_kit::{px, test::TestWindowExt};
        use rokan_app::keys::{KeyRow, KeyTone};
        let (store, _, cx) = setup(cx, Page::Keys);
        let row = store.read_with(cx, |s, _| s.keys().keys[0].clone());
        let theme = store.read_with(cx, |s, _| crate::theme::Theme::new(&s.core().settings().theme()));
        let tip = format!("tooltip: {}", rokan_app::i18n::t("ui-tip-key-deployed")).leak();
        cx.update(|w, _| w.activate_window());
        crate::bridge::draw(cx);
        let at = cx.update(|w, _| {
            let line = w.within(gpui_kit::SharedString::from(row.id.clone())).find("key-select").bounds();
            gpui_kit::point(w.find(("heading", 4usize)).bounds().center().x, line.center().y)
        });
        cx.simulate_mouse_move(at, None, Default::default());
        crate::bridge::draw(cx);
        crate::shot::finish_frames(cx);
        assert!(cx.debug_bounds(tip).is_some());
        for (tone, warns) in [(KeyTone::Normal, false), (KeyTone::Warning, true)] {
            let row = KeyRow {
                state_tone: tone,
                state_tip: None,
                ..row.clone()
            };
            cx.draw(Default::default(), gpui_kit::size(px(200.), px(40.)), |_, _| super::state(&row, &theme));
            assert_eq!(cx.debug_bounds("key-warning").is_some(), warns);
        }
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn cancelling_revoke_preserves_deployment(cx: &mut TestAppContext) {
        let (store, v, cx) = setup(cx, Page::Keys);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let keys = core.keys();
        let id = futures::executor::block_on(keys.generate("temporary".into())).unwrap();
        let target = keys.state().targets.remove(0);
        futures::executor::block_on(keys.deploy(id, target.connection, target.target)).unwrap();
        let before = keys.state().selected.unwrap().deployments;
        let d = &before[0];
        let step = core.begin_revoke(d.connection.clone(), d.id.clone(), d.name.clone());
        cx.update(|w, cx| v.update(cx, |s, cx| s.revoke(step, w, cx)));
        crate::bridge::draw(cx);
        assert!(v.read_with(cx, |s, _| s.prompt.is_some()));
        cx.simulate_keystrokes("escape");
        crate::shot::settles(cx, |cx| v.read_with(cx, |s, _| s.sheet.is_none()));
        assert_eq!(keys.state().selected.unwrap().deployments, before);
        let ids = vec![d.connection.clone()];
        let step = futures::executor::block_on(core.begin_delete(rokan_app::deployments::DeleteTarget::Hosts { ids }));
        cx.update(|w, cx| v.update(cx, |s, cx| s.revoke(step, w, cx)));
        crate::bridge::draw(cx);
        crate::shot::tab_to(gpui_kit::SharedString::from(rokan_app::i18n::t("ui-delete-revoke-local-only")), cx);
        crate::shot::press("enter", cx);
        crate::shot::settles(cx, |cx| v.read_with(cx, |s, _| s.sheet.is_none()));
        assert!(core.hosts().row(d.connection.clone()).is_some());
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn keys_generate_import_rename_delete(cx: &mut TestAppContext) {
        let (store, v, cx) = setup(cx, Page::Keys);
        let keys = store.read_with(cx, |s, _| s.core().keys());
        let before = keys.state().keys.len();
        for (sheet, name, count) in [
            (Sheet::Generate, "new", 1),
            (Sheet::Import, "imported", 2),
            (Sheet::Rename, "renamed", 2),
            (Sheet::Delete, "", 1),
        ] {
            let id = keys.state().selected.map(|k| k.id);
            submit(&v, cx, |s, w, cx| {
                s.sheet = Some(sheet);
                s.key_id = id.unwrap_or_default();
                crate::ui::fill_input(&s.name, name, w, cx);
                if sheet == Sheet::Import {
                    s.file = Some((
                        "fixture".into(),
                        rokan_app::app::Zeroizing::new(format!("mock-{:?}", std::time::Instant::now())),
                    ));
                    crate::ui::fill_input(&s.passphrase, "pass", w, cx)
                }
            });
            assert_eq!(keys.state().keys.len(), before + count);
            if !name.is_empty() {
                assert!(keys.state().keys.iter().any(|k| k.name == name))
            }
        }
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn known_hosts_remove(cx: &mut TestAppContext) {
        let (store, v, cx) = setup(cx, Page::Keys);
        let keys = store.read_with(cx, |s, _| s.core().keys());
        let host = keys.state().known_hosts[0].clone();
        use gpui_kit::test::{TestQueryExt, TestWindowExt};
        use rokan_app::i18n::t;
        crate::bridge::draw(cx);
        cx.update(|w, cx| w.click("keys-tab-known-hosts", cx));
        crate::bridge::draw(cx);
        cx.update(|w, cx| {
            w.within(gpui_kit::SharedString::from(host.authority.clone() + &host.fingerprint))
                .click("key-more", cx)
        });
        crate::bridge::draw(cx);
        cx.update(|w, _| {
            assert!(w.try_find_by_label(&t("ui-copy-fingerprint")).is_some());
            assert!(w.try_find_by_label(&format!("{}…", t("ui-known-host-remove"))).is_some());
        });
        cx.simulate_keystrokes("down down enter");
        submit(&v, cx, |s, _, _| {
            assert!(s.sheet == Some(Sheet::Forget));
            assert_eq!(s.host.as_ref(), Some(&host));
        });
        assert!(!keys.state().known_hosts.contains(&host));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn root_change_flow(cx: &mut TestAppContext) {
        let (store, v, cx) = setup(cx, Page::Root);
        submit(&v, cx, |s, _, _| s.sheet = Some(Sheet::Root));
        cx.simulate_keystrokes("enter enter");
        assert!(v.read_with(cx, |s, _| !s.busy && s.recovery.is_some()));
        cx.update(|w, cx| v.update(cx, |s, cx| s.close(w, cx)));
        let keys = store.read_with(cx, |s, _| s.core().keys());
        assert!(futures::executor::block_on(keys.change_root_confirm()).is_err());
        submit(&v, cx, |s, _, _| s.sheet = Some(Sheet::Root));
        submit(&v, cx, |_, _, _| {});
        assert!(v.read_with(cx, |s, _| s.recovery.is_none() && s.sheet == Some(Sheet::Complete)));
        shutdown(&store, cx);
    }
}
