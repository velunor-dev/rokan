//! Mirrors AboutSection.swift.
//! Lay out only visible blocks of the long license text, and parse release notes only
//! when opening their sheet. The list of open source components has thousands of lines and is fetched when its sheet
//! opens. Dropping the sheet cancels that. Shots seed the notes because their builds bundle none, unlike the Mac shots.
use super::*;
use crate::{
    overview::arg,
    sheet,
    shot::ShotPage,
    update::{State, VERSION},
};
use gpui_kit::{ListAlignment, ListState, SharedString};

const NOTES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/notes.rs"));
const SHOT_NOTES: &[(&str, &str)] = &[
    ("en", "# Rokan 0.1.0\n\n- SSH terminals, file transfer and server management"),
    ("zh-Hans", "# Rokan 0.1.0\n\n- SSH 终端、文件传输和服务器管理"),
];
const AUTO: &str = "ui-update-auto-download";
pub(super) const SECTION: Section = Section {
    id: "settings-about",
    title: "ui-settings-about",
    view: SettingsView::about,
};

fn render_notes(text: &str) -> Vec<(bool, SharedString)> {
    use markdown::mdast::Node;
    use std::fmt::Write as _;
    let Ok(Node::Root(root)) = markdown::to_mdast(text, &Default::default()) else {
        return vec![(false, text.to_owned().into())];
    };
    let mut blocks = Vec::new();
    let mut items = String::new();
    for node in root.children {
        if let Node::List(list) = node {
            for (i, item) in list.children.iter().enumerate() {
                if !items.is_empty() {
                    items.push('\n');
                }
                if let Some(start) = list.start {
                    write!(items, "{}. ", start as usize + i).unwrap();
                } else {
                    items.push_str("• ");
                }
                items.push_str(&item.to_string());
            }
        } else {
            if !items.is_empty() {
                blocks.push((false, std::mem::take(&mut items).into()));
            }
            blocks.push((matches!(node, Node::Heading(_)), node.to_string().into()));
        }
    }
    if !items.is_empty() {
        blocks.push((false, items.into()));
    }
    blocks
}

fn lines(text: &str) -> Vec<(bool, SharedString)> {
    text.lines()
        .map(|s| (false, if s.is_empty() { " ".into() } else { s.to_owned().into() }))
        .collect()
}

enum Notice {
    Loading,
    Missing,
    Failed(String),
}

struct Document {
    store: Entity<Store>,
    title: &'static str,
    version: Option<SharedString>,
    spaced: bool,
    blocks: Vec<(bool, SharedString)>,
    notice: Option<Notice>,
    list: ListState,
    life: ui::SheetLife,
}

impl Document {
    fn load_components(&mut self, cx: &mut Context<Self>) {
        self.notice = Some(Notice::Loading);
        cx.notify();
        let core = self.store.read(cx).core().clone();
        cx.spawn(async move |doc, cx| {
            let result = core.components().await;
            let _ = doc.update(cx, |doc, cx| {
                doc.notice = match result {
                    Ok(Some(text)) => {
                        doc.blocks = lines(&text);
                        doc.list.reset(doc.blocks.len());
                        None
                    }
                    Ok(None) => Some(Notice::Missing),
                    Err(e) => Some(Notice::Failed(e.to_string())),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn notice(&self, notice: &Notice, cx: &Context<Self>) -> Div {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let body = div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(m.spacing[2]))
            .p(px(m.spacing[4]));
        match notice {
            Notice::Loading => body.child(ui::spinner(theme)),
            Notice::Missing => body.child(ui::empty_state(None, t("ui-about-components-missing"), None, theme)),
            Notice::Failed(error) => body.child(ui::error_text("components-error", error.clone(), theme)).child(
                ui::button(t("ui-retry"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("components-retry")
                    .on_click(cx.listener(|s, _, _, cx| s.load_components(cx)))
                    .build(theme),
            ),
        }
    }
}

impl Render for Document {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let title: SharedString = t(self.title).into();
        let close = ui::icon_button(t("ui-close"), Glyph::X, ui::IconButtonSize::Toolbar)
            .on_click(cx.listener(|s, _, _, cx| {
                s.life.close(cx);
            }))
            .build(theme);
        let item = cx.processor(|s, i: usize, _, cx| {
            let theme = s.store.read(cx).theme();
            let m = &theme.metrics;
            let (heading, text) = &s.blocks[i];
            div()
                .px(px(m.spacing[4]))
                .when(i == 0, |e| e.pt(px(m.spacing[4])))
                .when(s.spaced && i > 0, |e| e.pt(px(m.body + m.spacing[0])))
                .when(*heading, |e| e.font_weight(ui::SEMIBOLD))
                .child(base::SelectableText::new(("about-text", i), text.clone()))
                .into_any_element()
        });
        let body = match &self.notice {
            Some(notice) => self.notice(notice, cx).into_any_element(),
            None => {
                let list = gpui_kit::list(self.list.clone(), item).w_full().flex_1().min_h_0();
                ui::viewport("about-blocks", list, self.list.clone(), ui::ScrollAxis::Vertical).into_any_element()
            }
        };
        let popup = ui::floating(theme)
            .debug_selector(|| "sheet-release-notes".into())
            .flex()
            .flex_col()
            .h(px(m.sheet_width * 0.75))
            .text_size(px(m.body))
            .text_color(theme.color(Text))
            .line_height(px(m.body + m.spacing[0]))
            .child(ui::sheet_header(title.clone(), self.version.clone(), theme).child(close))
            .child(body);
        let popup = ui::reveal(popup, std::rc::Rc::new(self.list.clone()), ui::ScrollAxis::Vertical);
        let close = cx.listener(|s, _: &bool, _, cx| {
            s.life.close(cx);
        });
        ui::form_popup(title, popup, std::rc::Rc::new(close), theme)
            .width(m.sheet_width)
            .life(self.life)
    }
}

impl SettingsView {
    fn document(&self, title: &'static str, version: Option<String>, text: &str, w: &mut Window, cx: &mut Context<Self>) -> Entity<Document> {
        let spaced = title == "ui-release-notes";
        let blocks = if spaced { render_notes(text) } else { lines(text) };
        let doc = cx.new(|_| Document {
            store: self.store.clone(),
            title,
            version: version.map(Into::into),
            spaced,
            list: ListState::new(blocks.len(), ListAlignment::Top, w.viewport_size().height / 2.),
            blocks,
            notice: None,
            life: Default::default(),
        });
        sheet::present(doc.clone().into(), w, cx);
        doc
    }

    fn components(&self, w: &mut Window, cx: &mut Context<Self>) -> Entity<Document> {
        let doc = self.document("ui-about-components", Some(VERSION.into()), "", w, cx);
        doc.update(cx, |doc, cx| {
            let core = doc.store.read(cx).core().clone();
            cx.on_release(move |_, _| core.cancel_components()).detach();
            doc.load_components(cx);
        });
        doc
    }

    fn update_rows(&self, cx: &Context<Self>) -> Vec<Div> {
        use State::*;
        let updates = &self.updates;
        let theme = self.theme(cx);
        let version = |id| arg(id, "version", updates.version().unwrap_or_default());
        let command = updates.command();
        let hint = match &updates.state {
            Unsupported => Some(t(updates.unsupported_reason.unwrap_or("ui-update-off"))),
            Checking => Some(t("ui-update-checking")),
            UpToDate => Some(t("ui-update-up-to-date")),
            Downloading { done, total } => Some(format!(
                "{}  {} / {}",
                version("ui-update-downloading"),
                rokan_app::format::bytes(*done),
                rokan_app::format::bytes(*total)
            )),
            Ready { .. } => Some(version("ui-update-ready")),
            Available { .. } if command.is_some() => Some(version("ui-update-system")),
            _ => None,
        };
        let id = "ui-about-software";
        let mut row = controls::row(self.anchored(id), id, hint, updates.error().as_deref(), theme);
        if let Some((label, blocked)) = updates.action().filter(|_| command.is_none()) {
            row = row.child(
                ui::button(label, ButtonKind::Secondary, ControlSize::Regular)
                    .id("about-update")
                    .disabled(blocked)
                    .on_click(cx.listener(|s, _, w, cx| s.advance_update(w, cx)))
                    .build(theme),
            );
        }
        let mut rows = vec![row];
        rows.extend(command.map(|command| {
            let line = ui::command_line("about-update-command", command.to_owned(), theme);
            div().px(px(theme.metrics.spacing[3])).py(px(theme.metrics.spacing[2])).child(line)
        }));
        if updates.downloads() {
            let toggle = self.toggle(AUTO, self.store.read(cx).settings().update_auto_download, cx, |s, on, cx| {
                s.pick(AUTO, on, cx, async |model, value| model.set_update_auto_download(value).await)
            });
            rows.push(self.row(AUTO, Some(t("ui-update-auto-download-hint")), toggle, cx));
        }
        let current = notes_for(&rokan_app::i18n::current_language(), if self.shot { SHOT_NOTES } else { NOTES });
        let mut buttons = div().flex().gap(px(theme.metrics.spacing[2])).child(
            ui::button(t("ui-release-notes-current"), ButtonKind::Secondary, ControlSize::Regular)
                .id("about-notes-current")
                .disabled(current.is_none())
                .on_click(cx.listener(move |s, _, w, cx| {
                    if let Some(text) = current {
                        s.document("ui-release-notes", Some(VERSION.into()), text, w, cx);
                    }
                }))
                .build(theme),
        );
        if updates.notes().is_some_and(|notes| !notes.is_empty()) {
            buttons = buttons.child(
                ui::button(version("ui-release-notes-new"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("about-notes-new")
                    .on_click(cx.listener(|s, _, w, cx| {
                        if let Some(text) = s.updates.notes() {
                            s.document("ui-release-notes", s.updates.version(), text, w, cx);
                        }
                    }))
                    .build(theme),
            );
        }
        rows.push(self.row("ui-release-notes", current.is_none().then(|| t("ui-release-notes-missing")), buttons, cx));
        rows
    }

    fn about(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = self.theme(cx);
        let m = &theme.metrics;
        let product = div()
            .flex()
            .items_center()
            .gap(px(m.spacing[3]))
            .child(crate::welcome::logo(m.spacing[6] * 2.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(m.spacing[0]))
                    .child(
                        div()
                            .text_size(px(m.dialog_title))
                            .font_weight(ui::SEMIBOLD)
                            .text_color(theme.color(TextEmphasis))
                            .child("Rokan"),
                    )
                    .child(arg("ui-about-version", "version", VERSION.into())),
            );
        let license = self.row("ui-about-license", Some(t("ui-about-license-hint")), "GPL-3.0", cx).child(
            ui::button(t("ui-about-view-license"), ButtonKind::Secondary, ControlSize::Regular)
                .id("about-license")
                .on_click(cx.listener(|s, _, w, cx| {
                    s.document("ui-about-license", None, include_str!("../../../LICENSE"), w, cx);
                }))
                .build(theme),
        );
        let components = self.row(
            "ui-about-components",
            None,
            ui::button(t("ui-about-view-all"), ButtonKind::Secondary, ControlSize::Regular)
                .id("about-view-all")
                .on_click(cx.listener(|s, _, w, cx| drop(s.components(w, cx))))
                .build(theme),
            cx,
        );
        self.groups(cx)
            .text_size(px(m.body))
            .text_color(theme.color(TextSecondary))
            .child(product)
            .child(self.group("ui-settings-updates", self.update_rows(cx), w, cx))
            .child(self.group("ui-about-credits", [license, components], w, cx))
    }
}

fn notes_for<'a>(language: &str, notes: &[(&str, &'a str)]) -> Option<&'a str> {
    [language, "en"]
        .into_iter()
        .find_map(|lang| notes.iter().find(|(key, _)| *key == lang).map(|(_, text)| *text))
}

pub(crate) fn prepare(page: ShotPage, shell: Entity<crate::shell::Shell>, w: &mut Window, cx: &mut App) {
    use ShotPage::*;
    shell.update(cx, |s, cx| {
        s.show(Some(rokan_app::app::AppPage::Settings), w, cx);
    });
    let view = shell.read(cx).settings.clone();
    view.update(cx, |s, cx| {
        s.select(SECTION.id, cx);
        s.shot = true;
        match page {
            SettingsAboutAvailable | SettingsAboutDownloading => s.updates.preview(page == SettingsAboutDownloading),
            SettingsAboutFailed => s.updates.state = State::Failed("ui-package-signature"),
            SettingsAboutComponents | SettingsAboutComponentsFailed | SettingsAboutComponentsMissing => {
                let core = s.store.read(cx).core().clone();
                core.mock_components_missing(page == SettingsAboutComponentsMissing);
                if page == SettingsAboutComponentsFailed {
                    core.mock_fail_next("components".into());
                }
                s.components(w, cx);
            }
            _ => {}
        }
        page.after_transition(s.theme(cx).motion, w);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        shell::tests::{open, shutdown},
        shot::{self, ShotPage::*},
    };
    use gpui_kit::test::TestWindowExt as _;
    use rokan_app::backend::mock::MockScenario;

    #[test]
    fn release_notes_language_fallback() {
        let notes = [("en", "English"), ("zh-Hans", "Chinese")];
        assert_eq!(notes_for("zh-Hans", &notes), Some("Chinese"));
        assert_eq!(notes_for("ja", &notes), Some("English"));
        assert_eq!(notes_for("ja", &notes[1..]), None);
    }

    #[test]
    fn release_notes_blocks() {
        let notes = render_notes("# New\n\nHello **world**\n\n- first\n- second\n\n3. third\n4. fourth\n\nEnd");
        assert_eq!(
            notes,
            vec![
                (true, "New".into()),
                (false, "Hello world".into()),
                (false, "• first\n• second\n3. third\n4. fourth".into()),
                (false, "End".into())
            ]
        );
    }

    #[gpui_kit::test]
    fn about_shots(cx: &mut gpui_kit::TestAppContext) {
        let shots = [
            (SettingsAbout, "about-notes-current"),
            (SettingsAboutAvailable, "about-notes-new"),
            (SettingsAboutDownloading, "about-update"),
            (SettingsAboutFailed, "about-update"),
            (SettingsAboutComponents, "sheet-release-notes"),
            (SettingsAboutComponentsFailed, "sheet-release-notes"),
            (SettingsAboutComponentsMissing, "sheet-release-notes"),
        ];
        if shot::check_output(&shots.map(|s| s.0)) {
            return;
        }
        for (page, id) in shots {
            let (store, shell, cx) = open(cx, MockScenario::Showcase);
            cx.update(|w, cx| shot::prepare(page, shell, w, cx));
            shot::wait_ready(cx);
            shot::finish_frames(cx);
            assert!(cx.debug_bounds(id).is_some() || cx.update(|w, _| w.try_find(id).is_some()), "{page:?}");
            if page == SettingsAbout {
                cx.update(|w, _| assert_ne!(w.find(id).disabled(), Some(true)));
                assert_eq!(store.read_with(cx, |s, _| s.core().mock_calls("components".into())), 0);
            }
            if page == SettingsAboutAvailable {
                cx.update(|w, cx| w.click(t(AUTO), cx));
                crate::bridge::wait_until(cx, |cx| store.read_with(cx, |s, _| s.settings().update_auto_download));
                cx.update(|w, cx| w.click(id, cx));
                crate::bridge::draw(cx);
                assert!(cx.debug_bounds("sheet-release-notes").is_some());
            }
            if page == SettingsAboutDownloading {
                cx.update(|w, _| assert_eq!(w.find(id).disabled(), Some(true)));
            }
            shutdown(&store, cx);
        }
    }

    #[gpui_kit::test]
    fn components_load_in_a_sheet(cx: &mut gpui_kit::TestAppContext) {
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let calls = || core.mock_calls("components".into());
        cx.update(|w, cx| shot::prepare(SettingsAbout, shell.clone(), w, cx));
        shot::wait_ready(cx);
        let view = shell.read_with(cx, |s, _| s.settings.clone());
        let load = |cx: &mut gpui_kit::VisualTestContext| {
            let doc = view.update_in(cx, |s, w, cx| s.components(w, cx));
            crate::bridge::wait_until(cx, |cx| doc.read_with(cx, |d, _| !matches!(d.notice, Some(Notice::Loading))));
            crate::bridge::draw(cx);
            doc
        };

        core.mock_components_missing(true);
        let doc = load(cx);
        assert!(doc.read_with(cx, |d, _| matches!(d.notice, Some(Notice::Missing))));
        core.mock_components_missing(false);
        core.mock_fail_next("components".into());
        doc.update(cx, |d, cx| d.load_components(cx));
        crate::bridge::wait_until(cx, |cx| doc.read_with(cx, |d, _| matches!(d.notice, Some(Notice::Failed(_)))));
        crate::bridge::draw(cx);

        cx.update(|w, cx| w.click("components-retry", cx));
        crate::bridge::wait_until(cx, |cx| doc.read_with(cx, |d, _| d.notice.is_none()));
        let start = std::time::Instant::now();
        crate::bridge::draw(cx);
        assert!(start.elapsed().as_secs() < 1);
        assert!(doc.read_with(cx, |d, _| d.blocks.len() > 10_000));
        assert!(doc.read_with(cx, |d, _| d.list.bounds_for_item(0).is_some() && d.list.bounds_for_item(9_000).is_none()));
        assert_eq!(calls(), 3);
        shutdown(&store, cx);
    }
}
