//! Mirrors RokanViews/Import/ImportSheet.swift ImportModel and ImportForm.
//! Shell.swift windowSheets dims the shell behind the importer.
//! The core keeps the shown source and discards its preview with it. Bind approval to the exact commit target.
//! gpui-fast has no file-type filters. The importer validates the selected file.
//! A user close ends the import at once and drops the importer when its exit ends; hiding and locking drop it at once.
mod rows;

use crate::{
    bridge::Store,
    shell::Shell,
    shortcuts::OpenImporter,
    theme::{Theme, ThemeColorName::*},
    ui::{self, ButtonKind, ButtonState, ControlSize},
};
use gpui_kit::{
    App, Context, Div, Entity, Focusable as _, PathPromptOptions, SharedString, WeakEntity, Window,
    base::{
        self,
        input::{InputEvent, InputState},
    },
    div,
    prelude::*,
    px,
};
use rokan_app::{
    ai::MoveApproval,
    app::{AppError, BootScreen},
    backend::SourceKind,
    i18n::{label_args, label_count, t},
    icons::Icon as Glyph,
    import::{DuplicateMode, Import, ImportApproval, ImportSnapshot, ImportStep, ImportTarget, RowAction},
    sessions::ConfirmText,
};
use rows::Section;
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::Duration,
};

pub fn open(action: &OpenImporter, w: &mut Window, cx: &mut App) {
    let Some(root) = crate::sheet::root(w, cx) else {
        return;
    };
    root.update(cx, |shell, cx| {
        if shell.importer.is_some()
            || shell.sheet.is_some()
            || shell.quit.is_some()
            || !matches!(shell.store.read(cx).boot().screen, BootScreen::Shell | BootScreen::Welcome)
        {
            return;
        }
        let owner = cx.weak_entity();
        shell.importer = Some(cx.new(|cx| Importer::new(owner, shell.store.clone(), action.kind, w, cx)));
        cx.notify();
    });
}

fn picker(kind: SourceKind) -> PathPromptOptions {
    let directories = kind == SourceKind::FinalShell;
    PathPromptOptions {
        files: !directories,
        directories,
        multiple: false,
        prompt: Some(t("ui-import-choose").into()),
    }
}

fn abbreviate(path: &str, home: Option<&str>) -> String {
    if let Some(rest) = home.filter(|h| !h.is_empty()).and_then(|h| path.strip_prefix(h))
        && (rest.is_empty() || rest.starts_with(['/', '\\']))
    {
        format!("~{rest}")
    } else {
        path.into()
    }
}

pub(crate) struct Importer {
    owner: WeakEntity<Shell>,
    store: Entity<Store>,
    import: Arc<Import>,
    snapshot: ImportSnapshot,
    home: Option<String>,
    delay: Option<gpui_kit::Task<()>>,
    reading: bool,
    committing: bool,
    closed: bool,
    life: ui::SheetLife,
    error: Option<String>,
    sections: Vec<Section>,
    list: gpui_kit::ListState,
    folded: HashSet<String>,
    opened: HashSet<u32>,
    destination: String,
    name: Entity<InputState>,
    passphrases: BTreeMap<u32, Entity<InputState>>,
    confirm: Option<(ImportApproval, ImportTarget)>,
    exiting: Option<ConfirmText>,
}

impl Importer {
    fn new(owner: WeakEntity<Shell>, store: Entity<Store>, chosen: Option<SourceKind>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let import = store.read(cx).core().import();
        let mut snapshot = import.state();
        snapshot.kind = chosen.unwrap_or(snapshot.kind);
        let name = ui::input_state(t("ui-import-target-name"), t("ui-import-target-name"), false, w, cx);
        cx.subscribe(&name, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify()
            }
        })
        .detach();
        cx.on_release_in(w, |s, w, cx| s.dismiss(w, cx)).detach();
        let model = import.clone();
        cx.spawn_in(w, async move |weak, cx| {
            let result = model.begin().await;
            let _ = weak.update_in(cx, |s, w, cx| {
                if s.closed {
                    return;
                }
                s.reading = false;
                s.refresh(result, cx);
                if s.error.is_none() {
                    s.select(chosen.unwrap_or(s.snapshot.kind), None, w, cx)
                }
            });
        })
        .detach();
        Self {
            owner,
            store,
            import,
            snapshot,
            home: std::env::var("USERPROFILE").ok(),
            delay: None,
            reading: true,
            committing: false,
            closed: false,
            life: Default::default(),
            error: None,
            sections: vec![],
            list: gpui_kit::ListState::new(0, gpui_kit::ListAlignment::Top, w.viewport_size().height / 2.),
            folded: HashSet::new(),
            opened: HashSet::new(),
            destination: "keep".into(),
            name,
            passphrases: BTreeMap::new(),
            confirm: None,
            exiting: None,
        }
    }

    fn refresh(&mut self, result: Result<(), AppError>, cx: &mut Context<Self>) {
        self.error = result.err().map(|e| e.to_string());
        self.snapshot = self.import.state();
        cx.notify();
    }

    pub(crate) fn shows_preview(&self) -> bool {
        !self.reading && !matches!(self.snapshot.step, ImportStep::Choose | ImportStep::Reading)
    }
    fn busy(&self) -> bool {
        self.reading || self.committing || self.snapshot.committing || self.snapshot.step == ImportStep::Reading
    }
    fn can_commit(&self, cx: &App) -> bool {
        !self.closed && self.snapshot.step == ImportStep::Preview && !self.busy() && (self.destination != "new" || !ui::input_value(&self.name, cx).is_empty())
    }
    fn target(&self, cx: &App) -> ImportTarget {
        match self.destination.as_str() {
            "keep" => ImportTarget::Keep,
            "new" => ImportTarget::New {
                name: ui::input_value(&self.name, cx).to_string(),
            },
            _ => ImportTarget::Existing { id: self.destination.clone() },
        }
    }

    fn choose_target(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.destination = if index == 0 {
            "keep".into()
        } else if let Some(group) = self.snapshot.groups.get(index - 1) {
            group.id.clone()
        } else {
            self.name.focus_handle(cx).focus(w, cx);
            "new".into()
        };
        cx.notify();
    }

    fn choose(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let kind = self.snapshot.kind;
        let paths = cx.prompt_for_paths(picker(kind));
        cx.spawn_in(w, async move |weak, cx| {
            let result = paths.await;
            let _ = weak.update_in(cx, |s, w, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.first() {
                        if let Some(path) = path.to_str() {
                            s.select(kind, Some(path.into()), w, cx);
                        } else {
                            s.error = Some(t("error-file-invalid"));
                            cx.notify();
                        }
                    }
                }
                Ok(Ok(None)) => {}
                _ => {
                    s.error = Some(t("error-file-local"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn select(&mut self, kind: SourceKind, path: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        if self.closed || self.busy() || path.is_none() && kind == self.snapshot.kind && self.shows_preview() {
            return;
        }
        self.clear(w, cx);
        self.opened.clear();
        let request = self.import.begin_read(kind, path);
        self.refresh(request.as_ref().map(|_| ()).map_err(Clone::clone), cx);
        let Ok(Some(request)) = request else { return };
        self.reading = true;
        self.start_delay(cx);
        cx.spawn_in(w, async move |weak, cx| {
            let result = request.finish().await;
            let _ = weak.update_in(cx, |s, w, cx| {
                if s.closed {
                    return;
                }
                s.reading = false;
                s.delay = None;
                s.refresh(result, cx);
                if s.snapshot.step == ImportStep::Preview {
                    s.preview(w, cx);
                }
            });
        })
        .detach();
    }

    fn preview(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.sections = rows::sections(&self.snapshot, self.home.as_deref());
        let keys = self.snapshot.keys.len();
        self.list.reset(self.sections.len() + keys + usize::from(keys != 0));
        for key in self.snapshot.keys.iter().filter(|k| k.encrypted) {
            let index = key.index;
            let hint = if key.passphrase_set { t("ui-editor-password-saved") } else { String::new() };
            let field = ui::input_state(t("ui-import-passphrase"), hint, true, w, cx);
            ui::on_commit(&field, w, cx, move |s, text, w, cx| {
                if !text.is_empty() && !s.busy() && !s.closed {
                    let result = s.send_secret(index, w, cx);
                    s.refresh(result, cx)
                }
            });
            self.passphrases.insert(index, field);
        }
    }

    fn clear(&mut self, w: &mut Window, cx: &mut App) {
        for field in self.passphrases.values() {
            ui::fill_input(field, "", w, cx);
        }
        self.passphrases.clear();
    }

    fn key_import(&mut self, index: u32, on: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !on && let Some(input) = self.passphrases.get(&index) {
            ui::fill_input(input, "", w, cx);
            input.update(cx, |i, cx| i.set_placeholder(String::new(), w, cx));
        }
        self.refresh(self.import.set_key_import(index, on), cx)
    }

    fn send_secret(&self, index: u32, w: &mut Window, cx: &mut App) -> Result<(), AppError> {
        let input = &self.passphrases[&index];
        let mut value = ui::input_secret(input, cx);
        if !value.is_empty() {
            self.import.set_passphrase(index, Some(std::mem::take(&mut *value)))?;
            ui::fill_input(input, "", w, cx);
            input.update(cx, |i, cx| i.set_placeholder(t("ui-editor-password-saved"), w, cx));
        }
        Ok(())
    }

    fn commit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_commit(cx) || self.name.read(cx).is_composing() || self.passphrases.values().any(|f| f.read(cx).is_composing()) {
            return;
        }
        self.committing = true;
        self.start_delay(cx);
        self.error = None;
        self.name.update(cx, |i, cx| i.set_disabled(true, cx));
        for input in self.passphrases.values() {
            input.update(cx, |i, cx| i.set_disabled(true, cx));
        }
        cx.notify();
        self.ask(self.target(cx), w, cx);
    }

    fn ask(&mut self, target: ImportTarget, w: &mut Window, cx: &mut Context<Self>) {
        let import = self.import.clone();
        cx.spawn_in(w, async move |weak, cx| {
            let result = import.approval(target.clone()).await;
            let _ = weak.update_in(cx, |s, w, cx| {
                if s.closed {
                    return;
                }
                match result {
                    Ok(Some(approval)) => {
                        s.confirm = Some((approval, target));
                        cx.notify();
                    }
                    Ok(None) => s.write(target, None, w, cx),
                    Err(e) => s.resume(Err(e), cx),
                }
            });
        })
        .detach();
    }

    fn reply(&mut self, yes: &bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some((ImportApproval { text, approval }, target)) = self.confirm.take() else {
            return;
        };
        self.exiting = Some(text);
        if *yes {
            self.write(target, Some(approval), w, cx)
        } else {
            self.resume(Ok(()), cx)
        }
    }

    fn write(&mut self, target: ImportTarget, approval: Option<Arc<MoveApproval>>, w: &mut Window, cx: &mut Context<Self>) {
        let result = self
            .passphrases
            .keys()
            .try_for_each(|&index| self.send_secret(index, w, cx))
            .and_then(|()| self.import.begin_commit(target.clone(), approval));
        let ticket = match result {
            Ok(ticket) => ticket,
            Err(error) => return self.finished(Err(error), w, cx),
        };
        cx.notify();
        let import = self.import.clone();
        cx.spawn_in(w, async move |weak, cx| {
            let result = import.finish_commit(ticket).await;
            let _ = weak.update_in(cx, |s, w, cx| match result {
                _ if s.closed => {}
                Err(AppError::Unapproved { .. }) => s.ask(target, w, cx),
                result => s.finished(result, w, cx),
            });
        })
        .detach();
    }

    fn resume(&mut self, result: Result<(), AppError>, cx: &mut Context<Self>) {
        for input in self.passphrases.values() {
            input.update(cx, |i, cx| i.set_disabled(false, cx));
        }
        self.delay = None;
        self.committing = false;
        self.name.update(cx, |i, cx| i.set_disabled(false, cx));
        self.error = result.err().map(|e| e.to_string());
        cx.notify();
    }

    fn finished(&mut self, result: Result<(), AppError>, w: &mut Window, cx: &mut Context<Self>) {
        self.delay = None;
        self.committing = false;
        self.name.update(cx, |i, cx| i.set_disabled(false, cx));
        self.refresh(result, cx);
        self.clear(w, cx);
        if self.snapshot.step == ImportStep::Preview {
            self.preview(w, cx)
        }
    }

    pub(crate) fn dismiss(&mut self, w: &mut Window, cx: &mut App) {
        if !self.closed {
            self.closed = true;
            self.delay = None;
            self.clear(w, cx);
            self.import.dismiss(self.snapshot.form);
        }
    }

    fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.closed || self.busy() || !self.import.close(self.snapshot.form) {
            return;
        }
        self.closed = true;
        for field in self.passphrases.values() {
            ui::fill_input(field, "", w, cx);
        }
        self.life.close(cx);
    }
}

impl Importer {
    const SPINNER_DELAY: Duration = Duration::from_millis(300);

    fn start_delay(&mut self, cx: &Context<Self>) {
        self.delay = Some(cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Self::SPINNER_DELAY).await;
            let _ = weak.update(cx, |_, cx| cx.notify());
        }));
    }

    fn activity(&self, busy: bool, w: &Window) -> ui::ActionState {
        if busy && ui::motion::active(w) && self.delay.as_ref().is_some_and(gpui_kit::Task::is_ready) {
            ui::ActionState::Busy(Self::SPINNER_DELAY)
        } else {
            ui::ActionState::Idle
        }
    }

    fn source(&self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let choices: Vec<_> = self
            .snapshot
            .sources
            .iter()
            .map(|p| {
                ui::Choice::new(t(match p.kind {
                    SourceKind::SshConfig => "ui-import-source-ssh",
                    SourceKind::FinalShell => "ui-import-source-finalshell",
                    SourceKind::Csv => "ui-import-source-csv",
                    SourceKind::Json => "ui-import-source-json",
                }))
                .disabled(self.busy())
            })
            .collect();
        let selected = self.snapshot.sources.iter().position(|p| p.kind == self.snapshot.kind).unwrap_or_default();
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let control = div()
            .id("import-sources")
            .role(gpui_kit::Role::Group)
            .aria_label(t("ui-import-source"))
            .flex_none();
        let source = ui::seg_control(
            "import-source",
            choices,
            selected,
            ControlSize::Regular,
            theme,
            cx.listener(|s, i: &usize, w, cx| s.select(s.snapshot.sources[*i].kind, None, w, cx)),
        );
        let path = abbreviate(self.snapshot.path.as_deref().unwrap_or_default(), self.home.as_deref());
        let hint = if self.snapshot.kind == SourceKind::SshConfig {
            t("ui-import-wildcards")
        } else {
            path.clone()
        };
        let field = div()
            .flex()
            .items_center()
            .h(px(m.h32))
            .px(px(m.spacing[2]))
            .bg(theme.color(Background))
            .rounded(px(m.radius))
            .border(px(m.separator))
            .border_color(theme.color(Border))
            .text_size(px(m.caption))
            .text_color(theme.color(TextSecondary))
            .font_family(theme.terminal_family.clone())
            .child(div().truncate().child(base::SelectableText::new("import-location", path)));
        let choose = ui::button(t("ui-import-choose"), ButtonKind::Secondary, ControlSize::Regular)
            .icon(Glyph::Folder)
            .id("import-choose")
            .disabled(self.busy())
            .on_click(cx.listener(|s, _, w, cx| s.choose(w, cx)));
        div()
            .flex()
            .flex_none()
            .gap(px(m.spacing[2]))
            .px(px(m.spacing[4]))
            .items_center()
            .h(px(m.h56))
            .child(control.child(source))
            .child(div().flex_1().min_w_0().child(ui::tooltip("import-path", hint, field, theme)))
            .child(ui::action_button(choose, self.activity(self.reading, w), theme))
    }

    fn summary(&self, cx: &Context<Self>) -> Div {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let summary = &self.snapshot.summary;
        let counts = div().flex().gap(px(m.spacing[3])).children(
            [Text, TextSecondary, TextTertiary, TextTertiary]
                .into_iter()
                .zip(&summary.counts)
                .map(|(color, text)| div().text_color(theme.color(color)).child(text.clone())),
        );
        let selected = match self.destination.as_str() {
            "keep" => 0,
            "new" => self.snapshot.groups.len() + 1,
            id => self.snapshot.groups.iter().position(|g| g.id == id).map_or(0, |i| i + 1),
        };
        let mut targets = vec![ui::Choice::new(t("ui-import-target-keep"))];
        targets.extend(self.snapshot.groups.iter().map(|g| ui::Choice::new(g.title.clone())));
        targets.push(ui::Choice::new(t("ui-import-target-new")));
        let caption = |key| div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(t(key));
        let disabled = self.busy();
        let target = ui::dropdown(
            t("ui-import-target"),
            targets.into_iter().map(|c| c.disabled(disabled)).collect(),
            selected,
            theme,
            cx.listener(|s, i: &usize, w, cx| s.choose_target(*i, w, cx)),
        );
        let mut options = div()
            .flex()
            .flex_wrap()
            .max_w_full()
            .items_center()
            .gap(px(m.spacing[2]))
            .child(caption("ui-import-target"))
            .child(target);
        if self.destination == "new" {
            options = options.child(div().w(px(m.sheet_width / 4.)).child(ui::text_input(&self.name, theme).build()));
        }
        if let Some(mode) = summary.duplicates {
            let mut choices = vec![
                ui::Choice::new(t("ui-import-duplicates-skip")).disabled(disabled),
                ui::Choice::new(t("ui-import-overwrite")).disabled(disabled),
            ];
            if mode == DuplicateMode::Mixed {
                choices.push(ui::Choice::new(t("ui-import-duplicates-mixed")).disabled(true));
            }
            options = options.child(caption("ui-import-duplicates").ml(px(m.spacing[2]))).child(ui::dropdown(
                t("ui-import-duplicates"),
                choices,
                mode as usize,
                theme,
                cx.listener(|s, i: &usize, _, cx| {
                    s.import.overwrite_duplicates(*i == DuplicateMode::Overwrite as usize);
                    s.refresh(Ok(()), cx)
                }),
            ));
        }
        div()
            .debug_selector(|| "import-summary".into())
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(m.spacing[2]))
            .px(px(m.spacing[4]))
            .py(px(m.spacing[2]))
            .bg(theme.color(Panel))
            .child(counts)
            .child(options)
    }

    fn footer(&self, preview: bool, done: bool, w: &Window, cx: &Context<Self>) -> Div {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let mut footer = div()
            .flex()
            .flex_none()
            .items_center()
            .pl(px(m.spacing[4]))
            .pr(px(m.spacing[3]))
            .gap(px(m.spacing[2]))
            .min_h(px(m.editor_footer_height))
            .border_t(px(m.separator))
            .border_color(theme.color(Separator));
        if preview {
            footer = footer.child(self.snapshot.summary.selection.clone()).child(
                div()
                    .truncate()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(t("ui-import-encrypted")),
            );
        }
        let (id, key, kind) = if done {
            ("import-done", "ui-done", ButtonKind::Primary)
        } else {
            ("import-cancel", "ui-cancel", ButtonKind::Secondary)
        };
        footer = footer.child(div().flex_1()).child(
            ui::button(t(key), kind, ControlSize::Regular)
                .id(id)
                .disabled(self.busy())
                .on_click(cx.listener(|s, _, w, cx| s.close(w, cx)))
                .build(theme),
        );
        if preview {
            let commit = ui::button(t("ui-import-commit"), ButtonKind::Primary, ControlSize::Regular)
                .id("import-commit")
                .disabled(!self.can_commit(cx))
                .on_click(cx.listener(|s, _, w, cx| s.commit(w, cx)))
                .own_enter();
            footer = footer.child(ui::action_button(commit, self.activity(self.committing && self.confirm.is_none(), w), theme));
        }
        footer
    }
}

impl Render for Importer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let done = self.snapshot.step == ImportStep::Done;
        let preview = !done && self.shows_preview();
        let title = t(if done { "ui-import-report" } else { "ui-import-title" });
        let source = (!done).then(|| self.source(w, cx));
        let width = self.store.read(cx).theme().metrics.import_width;
        let rows = preview.then(|| self.rows(width, w, cx));
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let height = f32::from(ui::dialog_room(w, theme).height) - 2. * m.spacing[4];
        let close = ui::icon_button(t("ui-close"), Glyph::X, ui::IconButtonSize::Toolbar)
            .id("import-close")
            .disabled(self.busy())
            .on_click(cx.listener(|s, _, w, cx| s.close(w, cx)))
            .press()
            .build(theme);
        let header = ui::sheet_header(title.clone(), Some(t("ui-import-read-only").into()), theme)
            .flex_none()
            .child(close);
        let line = || div().flex_none().h(px(m.separator)).bg(theme.color(Separator));
        let mut popup = ui::floating(theme)
            .debug_selector(|| "sheet-importer".into())
            .flex()
            .flex_col()
            .flex_none()
            .max_h(px(height.max(m.min_window_height - m.h44 - 2. * m.spacing[4])))
            .child(header)
            .child(line());
        if let Some(source) = source {
            popup = popup.child(source).child(line());
        }
        let empty = self.snapshot.kind == SourceKind::SshConfig && preview && self.snapshot.sections.is_empty();
        let error = self.error.as_ref().or(self.snapshot.error.as_ref());
        let notes = [
            (empty.then(|| t("ui-import-wildcards")), TextSecondary),
            (self.snapshot.notice.clone(), StatusWarn),
        ];
        if error.is_some() || notes.iter().any(|(text, _)| text.is_some()) {
            popup = popup
                .child(
                    ui::scroll("import-messages", div().max_h(px(m.h56 * 2.)), ui::ScrollAxis::Vertical)
                        .px(px(m.spacing[4]))
                        .py(px(m.spacing[2]))
                        .children(error.map(|e| ui::error_text("import-error", e.clone(), theme)))
                        .children(
                            notes
                                .into_iter()
                                .filter_map(|(text, color)| text.map(|text| div().text_color(theme.color(color)).child(text))),
                        ),
                )
                .child(line());
        }
        if let Some(rows) = rows {
            popup = popup
                .child(self.summary(cx))
                .child(line())
                .child(self.columns(width, cx))
                .child(line())
                .child(rows);
            popup = ui::reveal(popup, std::rc::Rc::new(self.list.clone()), ui::ScrollAxis::Vertical);
        } else if let Some(report) = &self.snapshot.report {
            popup = popup.child(ui::scroll("import-results", div().min_h_0(), ui::ScrollAxis::Vertical).child(rows::report(report, theme)));
        }
        popup = popup.child(self.footer(preview, done, w, cx));
        let confirmation = self.confirm.as_ref().map(|(approval, _)| &approval.text).or(self.exiting.as_ref());
        let reply = cx.listener(move |s, yes: &bool, w, cx| {
            if !yes || done {
                s.close(w, cx)
            }
        });
        let dialog = ui::form_popup(title.into(), popup, std::rc::Rc::new(reply), theme)
            .width(width)
            .dimmed()
            .covered(confirmation.is_some())
            .fit_window(gpui_kit::size(px(width), px(m.min_window_height - m.h44)))
            .life(self.life)
            .on_exit(cx.listener(|s, _, _, cx| {
                let id = cx.entity_id();
                let _ = s.owner.update(cx, |s, cx| {
                    if s.importer.as_ref().is_some_and(|v| v.entity_id() == id) {
                        s.importer = None;
                        cx.notify()
                    }
                });
            }));
        div().child(dialog).when_some(confirmation, |e, text| {
            e.child(
                ui::confirm_dialog(text.title.clone(), text.message.clone(), text.action.clone(), false)
                    .layered()
                    .life(ui::SheetLife::exiting(self.confirm.is_none()))
                    .on_exit(cx.listener(|s, _, _, _| s.exiting = None))
                    .build(theme, cx.listener(Self::reply)),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open as shell, shutdown},
    };
    use futures::executor::block_on;
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
    use rokan_app::{
        ai::{DesktopTier, Scope, Tier},
        backend::mock::{MockScenario, SHOWCASE_PRODUCTION},
    };

    fn preview(cx: &mut TestAppContext) -> (Entity<Shell>, Entity<Importer>, &mut VisualTestContext) {
        let (_, root, cx) = shell(cx, MockScenario::Showcase);
        cx.update(|w, cx| w.dispatch_action(Box::new(OpenImporter { kind: None }), cx));
        wait_until(cx, |cx| {
            root.read_with(cx, |root, cx| root.importer.as_ref().is_some_and(|view| view.read(cx).shows_preview()))
        });
        draw(cx);
        let view = root.read_with(cx, |s, _| s.importer.clone().unwrap());
        (root, view, cx)
    }

    #[gpui_kit::test]
    fn sources_and_auto_read(cx: &mut TestAppContext) {
        let (_, view, cx) = preview(cx);
        let store = view.read_with(cx, |s, _| {
            assert_eq!(s.snapshot.kind, SourceKind::SshConfig);
            assert_eq!(s.snapshot.sources.len(), 4);
            assert_eq!(s.sections.len(), 1);
            s.store.clone()
        });
        for kind in [SourceKind::FinalShell, SourceKind::Csv, SourceKind::Json] {
            cx.update(|w, cx| w.click(("import-source", kind as usize), cx));
            draw(cx);
            view.update_in(cx, |s, w, cx| {
                assert_eq!(s.snapshot.kind, kind);
                assert!(!s.shows_preview() && !s.can_commit(cx));
                assert_eq!(picker(kind).directories, kind == SourceKind::FinalShell);
                s.select(kind, Some("mock-path".into()), w, cx);
            });
            wait_until(cx, |cx| view.read_with(cx, |s, _| s.shows_preview()));
            view.read_with(cx, |s, _| assert_eq!(s.snapshot.sections[0].group, "Imported"));
        }
        view.update(cx, |s, _| {
            s.snapshot.sections[0].group = r"C:\User\config".into();
            for (kind, group) in [(SourceKind::SshConfig, r"~\config"), (SourceKind::Json, r"C:\User\config")] {
                s.snapshot.kind = kind;
                let heading = &rows::sections(&s.snapshot, Some(r"C:\User"))[0].heading;
                assert!(heading.contains(group), "{heading}");
            }
        });
        assert_eq!(abbreviate(r"C:\Users", Some(r"C:\User")), r"C:\Users");
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn preview_select_and_targets(cx: &mut TestAppContext) {
        let (_, view, cx) = preview(cx);
        cx.update(|w, cx| w.click(("import-details", 2usize), cx));
        draw(cx);
        let store = view.update_in(cx, |s, w, cx| {
            assert!(s.opened.contains(&2));
            assert_eq!(s.target(cx), ImportTarget::Keep);
            s.choose_target(1, w, cx);
            assert_eq!(
                s.target(cx),
                ImportTarget::Existing {
                    id: s.snapshot.groups[0].id.clone()
                }
            );
            s.choose_target(s.snapshot.groups.len() + 1, w, cx);
            assert!(!s.can_commit(cx));
            ui::fill_input(&s.name, "Team", w, cx);
            assert!(s.can_commit(cx));
            assert_eq!(s.target(cx), ImportTarget::New { name: "Team".into() });
            s.store.clone()
        });
        cx.update(|w, cx| w.click(("import-section", 0usize), cx));
        draw(cx);
        view.read_with(cx, |s, _| assert!(s.folded.contains(&s.snapshot.sections[0].group)));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn duplicates_dropdown_maps_actions(cx: &mut TestAppContext) {
        let (_, view, cx) = preview(cx);
        for choice in [1usize, 0] {
            cx.update(|w, cx| w.click(SharedString::from(t("ui-import-duplicates")), cx));
            draw(cx);
            cx.update(|w, cx| w.click(("menu-item", choice), cx));
            draw(cx);
            view.read_with(cx, |s, _| {
                assert_eq!(s.snapshot.summary.duplicates.unwrap() as usize, choice);
                assert_eq!(s.snapshot.summary.selected as usize, 4 + choice);
            });
        }
        let store = view.read_with(cx, |s, _| s.store.clone());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_tall_preview_stays_below_the_title_bar_in_a_short_window(cx: &mut TestAppContext) {
        let (_, root, cx) = shell(cx, MockScenario::Showcase);
        cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
        cx.update(|w, cx| w.dispatch_action(Box::new(OpenImporter { kind: None }), cx));
        wait_until(cx, |cx| {
            root.read_with(cx, |root, cx| root.importer.as_ref().is_some_and(|view| view.read(cx).shows_preview()))
        });
        crate::shot::finish_frames(cx);
        let store = root.read_with(cx, |s, _| s.store.clone());
        let m = store.read_with(cx, |s, _| s.theme().metrics.clone());
        let sheet = cx.debug_bounds("sheet-importer").unwrap();
        assert!(
            sheet.size.height > px(600. - m.h44 - 3. * m.spacing[4]),
            "the preview fills the room: {sheet:?}"
        );
        assert!(sheet.top() >= px(m.h44) && sheet.bottom() <= px(600.), "{sheet:?}");
        let close = cx.update(|w, _| w.find("import-close").bounds());
        cx.simulate_click(close.origin + gpui_kit::point(close.size.width / 2., px(1.)), Default::default());
        wait_until(cx, |cx| root.read_with(cx, |root, _| root.importer.is_none()));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn passphrase_below_the_fold_leaves_focus_on_the_dialog(cx: &mut TestAppContext) {
        use gpui_kit::test::TestQueryExt;
        let (_, root, cx) = shell(cx, MockScenario::Showcase);
        cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
        cx.update(|w, cx| w.dispatch_action(Box::new(OpenImporter { kind: None }), cx));
        wait_until(cx, |cx| {
            root.read_with(cx, |root, cx| root.importer.as_ref().is_some_and(|view| view.read(cx).shows_preview()))
        });
        crate::shot::finish_frames(cx);
        let view = root.read_with(cx, |s, _| s.importer.clone().unwrap());
        let field = view.read_with(cx, |s, _| s.passphrases[&0].clone());
        cx.update(|w, cx| {
            assert!(
                w.find_all_by_role(gpui_kit::Role::TextInput)
                    .iter()
                    .all(|e| e.label() != Some(&*t("ui-import-passphrase")))
            );
            assert!(!field.focus_handle(cx).is_focused(w));
            assert!(w.focused(cx).is_some_and(|f| f.is_rendered(w)));
        });
        cx.update(|w, cx| w.press("tab", cx));
        crate::shot::finish_frames(cx);
        cx.update(|w, _| {
            let focused = w.elements().into_iter().find(|e| e.focused() == Some(true)).unwrap();
            assert!(focused.bounds().bottom() <= px(600.), "{focused:?}");
        });
        cx.update(|w, cx| w.press("escape", cx));
        wait_until(cx, |cx| root.read_with(cx, |root, _| root.importer.is_none()));
        let store = view.read_with(cx, |s, _| s.store.clone());
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn keys_passphrase_buffered(cx: &mut TestAppContext) {
        let (_, view, cx) = preview(cx);
        let field = view.read_with(cx, |s, _| s.passphrases[&0].clone());
        cx.update(|w, cx| assert!(field.focus_handle(cx).is_focused(w)));
        cx.update(|w, cx| ui::fill_input(&field, "temporary", w, cx));
        draw(cx);
        view.read_with(cx, |s, _| assert!(!s.import.state().keys[0].passphrase_set));
        cx.update(|w, cx| w.press("enter", cx));
        draw(cx);
        let store = view.update_in(cx, |s, w, cx| {
            assert_eq!(s.snapshot.step, ImportStep::Preview);
            assert!(!s.busy());
            assert!(ui::input_value(&field, cx).is_empty());
            assert!(s.import.state().keys[0].passphrase_set);
            ui::fill_input(&field, "discard", w, cx);
            s.key_import(0, false, w, cx);
            assert!(!s.import.state().keys[0].passphrase_set);
            assert!(ui::input_value(&field, cx).is_empty());
            s.store.clone()
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn approval_confirm_then_commit(cx: &mut TestAppContext) {
        let (_, view, cx) = preview(cx);
        let store = view.update_in(cx, |s, w, cx| {
            s.destination = s.snapshot.groups.iter().find(|g| g.title == "Production").unwrap().id.clone();
            s.commit(w, cx);
            s.store.clone()
        });
        wait_until(cx, |cx| view.read_with(cx, |s, _| s.confirm.is_some()));
        draw(cx);
        view.read_with(cx, |s, _| assert_eq!(s.import.state().step, ImportStep::Preview));
        cx.update(|w, cx| w.click("dialog-cancel", cx));
        draw(cx);
        view.update_in(cx, |s, w, cx| {
            assert!(!s.busy());
            assert_eq!(s.import.state().step, ImportStep::Preview);
            s.commit(w, cx);
        });
        wait_until(cx, |cx| view.read_with(cx, |s, _| s.confirm.is_some()));
        draw(cx);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let scope = Scope::Groups {
            ids: vec![SHOWCASE_PRODUCTION.to_string()],
        };
        let ai = core.ai();
        block_on(ai.create_key("Newcomer".into(), Tier::ReadOnly, DesktopTier::None, scope, None, vec![])).unwrap();
        cx.update(|w, cx| w.click("dialog-confirm", cx));
        let names = |s: &Importer| s.confirm.as_ref().is_some_and(|(question, _)| question.text.message.contains("Newcomer"));
        wait_until(cx, |cx| view.read_with(cx, |s, _| names(s)));
        assert_eq!(core.mock_calls("commit_import".into()), 0);
        draw(cx);
        cx.update(|w, cx| w.click("dialog-confirm", cx));
        wait_until(cx, |cx| view.read_with(cx, |s, _| s.snapshot.step == ImportStep::Done));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn report_shows_counts(cx: &mut TestAppContext) {
        let (_, view, cx) = preview(cx);
        let store = view.update_in(cx, |s, w, cx| {
            s.import.overwrite_duplicates(true);
            ui::fill_input(&s.passphrases[&0], "temporary", w, cx);
            s.store.clone()
        });
        crate::shot::tab_to("import-commit", cx);
        crate::shot::press("enter", cx);
        wait_until(cx, |cx| view.read_with(cx, |s, _| s.snapshot.report.is_some()));
        draw(cx);
        assert!(cx.debug_bounds("import-report").is_some());
        view.read_with(cx, |s, _| {
            let r = s.snapshot.report.as_ref().unwrap();
            assert_eq!((r.created, r.overwritten, r.keys, r.password_failed.len(), r.warnings.len()), (4, 1, 1, 1, 1));
            assert!(s.passphrases.is_empty());
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn close_refused_while_busy(cx: &mut TestAppContext) {
        let (root, view, cx) = preview(cx);
        let store = view.update_in(cx, |s, w, cx| {
            s.select(SourceKind::Json, Some("mock".into()), w, cx);
            s.close(w, cx);
            s.store.clone()
        });
        assert!(root.read_with(cx, |s, _| s.importer.is_some()));
        wait_until(cx, |cx| view.read_with(cx, |s, _| s.shows_preview()));
        draw(cx);
        cx.update(|w, cx| w.press("escape", cx));
        crate::shot::finish_frames(cx);
        assert!(root.read_with(cx, |s, _| s.importer.is_none()));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn escape_plays_the_exit_then_drops_the_importer(cx: &mut TestAppContext) {
        let (root, view, cx) = preview(cx);
        let store = view.read_with(cx, |s, _| s.store.clone());
        crate::ui::assert_exit_plays(
            cx,
            |cx| root.read_with(cx, |s, _| s.importer.is_some()),
            |cx| cx.update(|w, cx| w.press("escape", cx)),
        );
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn lock_closes_importer(cx: &mut TestAppContext) {
        let (root, view, cx) = preview(cx);
        let (store, field) = view.read_with(cx, |s, _| (s.store.clone(), s.passphrases[&0].clone()));
        let core = store.read_with(cx, |s, _| s.core().clone());
        block_on(core.set_password(None, "temporary-password".into())).unwrap();
        cx.update(|w, cx| ui::fill_input(&field, "temporary", w, cx));
        block_on(core.lock());
        wait_until(cx, |cx| root.read_with(cx, |s, _| s.importer.is_none()));
        assert!(cx.read(|cx| ui::input_value(&field, cx).is_empty()));
        shutdown(&store, cx);
    }
}
