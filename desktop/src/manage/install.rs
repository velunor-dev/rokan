//! Mirrors RokanKit/ManageStore.JobOutput and RokanViews/Manage/Sites.swift.
//! JobOutput keeps the core's window of a run's output as bytes and reports what each read changed, for ui::LiveOutput.
//! A block may end inside a UTF-8 sequence; those bytes wait for the next one. The core trims the front at characters.
use super::*;
use gpui_kit::SharedString;

#[derive(Default)]
pub struct JobOutput {
    stream: u64,
    offset: u64,
    pub(super) bytes: Vec<u8>,
    pub(super) lines: common::Output,
    pub(super) truncated: bool,
}
impl JobOutput {
    pub(super) fn read(&mut self, model: &ManageModel, source: OutputSource, stream: u64, version: u64) -> ui::OutputChange {
        let end = if self.stream == stream { self.offset + self.bytes.len() as u64 } else { 0 };
        let block = model.text_block(source, end, 65536);
        if block.version == version {
            self.apply(stream, block)
        } else {
            ui::OutputChange::default()
        }
    }
    fn apply(&mut self, stream: u64, block: OutputBlock) -> ui::OutputChange {
        let reset = self.stream != stream;
        let mut change = ui::OutputChange {
            reset,
            truncated: block.truncated,
            ..Default::default()
        };
        self.truncated = block.truncated;
        if !reset && block.first == self.offset && block.bytes.is_empty() {
            return change;
        }
        let shown = if reset { 0 } else { self.lines.text.len() };
        let cut = if reset {
            self.bytes.len()
        } else {
            self.bytes.len().min((block.first - self.offset) as usize)
        };
        self.bytes.drain(..cut);
        self.bytes.extend_from_slice(&block.bytes);
        (self.stream, self.offset) = (stream, block.first);
        let whole = match std::str::from_utf8(&self.bytes) {
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            _ => self.bytes.len(),
        };
        let text = String::from_utf8_lossy(&self.bytes[..whole]);
        change.dropped = cut.min(shown);
        change.added = text[shown - change.dropped..].to_owned();
        self.lines.text = SharedString::new(text);
        change
    }
}
#[derive(Default)]
pub struct State {
    pub(super) pane: PackagePane,
    pub(super) output: JobOutput,
    expanded: bool,
    include_output: Option<common::Output>,
}
impl State {
    pub(super) fn sync(&mut self, m: &ManageModel, _: &ManageSnapshot, _: &ManageSnapshot, _: &mut Context<ManageStore>) -> bool {
        let next = m.package_state();
        if self.pane == next {
            return false;
        }
        if next.stream != self.pane.stream {
            self.expanded = false;
        }
        if next.include_output != self.pane.include_output {
            self.include_output = None;
        }
        if next.job.is_some() {
            self.output.read(m, OutputSource::Install, next.stream, next.version);
        } else {
            self.output = JobOutput::default()
        }
        self.pane = next;
        true
    }
    pub(super) fn clear(&mut self) {
        *self = Self::default()
    }
}
pub(super) fn wanted(s: &ManageStore, out: &mut Vec<SheetKey>) {
    if let Some(p) = &s.packages.pane.prompt {
        out.push(SheetKey::Package(p.ticket))
    }
}
pub(super) fn build(key: &SheetKey, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    let SheetKey::Package(ticket) = key else { return None };
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    let prompt = store.read(cx).packages.pane.prompt.clone().filter(|p| p.ticket == *ticket)?;
    Some(cx.new(|_| PackageDialog(root, prompt)).into())
}
struct PackageDialog(Entity<Store>, PackagePrompt);
impl Render for PackageDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.0.read(cx);
        let theme = s.theme();
        let m = s.features.manage.clone();
        let ticket = self.1.ticket;
        let text = &self.1.text;

        let answer = move |yes: bool, cx: &mut App| m.update(cx, |s, cx| s.started(s.model.answer_package(ticket, yes), cx));
        let reply = answer.clone();
        let has_line = self.1.line.is_some();
        let button = |yes, label: String| {
            let answer = answer.clone();
            ui::button(
                label,
                if yes == has_line {
                    ui::ButtonKind::Primary
                } else {
                    ui::ButtonKind::Secondary
                },
                ui::ControlSize::Regular,
            )
            .id(if yes { "package-confirm" } else { "package-cancel" })
            .on_click(move |_, _, cx| answer(yes, cx))
            .no_return()
            .build(theme)
        };
        let fields = div()
            .flex()
            .flex_col()
            .gap(px(theme.metrics.spacing[2]))
            .text_color(theme.color(TextSecondary))
            .child(text.message.clone())
            .when_some(self.1.line.as_ref(), |e, line| e.child(ui::command_line("package-line", line.clone(), theme)));
        let actions = ui::actions_row(theme)
            .child(button(false, t("ui-cancel")))
            .child(button(true, text.action.clone()));
        ui::form_dialog(text.title.clone(), None, fields, actions, theme, move |_, _, cx| reply(false, cx)).width(ui::FORM_COMPACT * theme.metrics.scale)
    }
}
fn request(store: &Entity<ManageStore>, package: Package, action: PackageAction, cx: &mut App) {
    store.update(cx, |s, cx| s.started(s.model.request_package(package, action), cx))
}
pub(super) fn checked_time(check: &PackageCheck) -> Option<String> {
    let at = jiff::Timestamp::try_from(check.at).ok()?;
    Some(rokan_app::format::day_time(at.as_second(), false, None))
}

pub struct PackageControls {
    pub package: Package,
    pub installer: Installer,
}
impl PackageControls {
    pub fn view(self, store: &Entity<ManageStore>, theme: &Theme, cx: &App) -> Div {
        let s = store.read(cx);
        let package = self.package;
        let check = s.model.package_check(package);
        let update = check.as_ref().is_some_and(|c| c.version.available.is_some());
        let checking = s.packages.pane.job.as_ref().is_some_and(|j| j.package == package && j.checking);
        let time = check.as_ref().and_then(checked_time);
        let labels = package_labels(package, self.installer, PackageAction::Update, check, time, PackageSource::System, checking);
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(theme.metrics.spacing[1]))
            .text_size(px(theme.metrics.caption));
        if checking {
            return row.child(ui::spinner(theme)).child(labels.check_title);
        }
        if let (Some(version), Some(checked)) = (labels.version, labels.checked) {
            row = row.child(ui::tooltip(
                "package-version",
                checked,
                div().text_color(theme.color(if update { Text } else { TextTertiary })).child(version),
                theme,
            ));
        }
        let button = if update {
            ui::button(labels.update_title, ui::ButtonKind::Secondary, ui::ControlSize::Compact).id("package-update")
        } else {
            ui::button(labels.check_title, ui::ButtonKind::Text, ui::ControlSize::Compact)
                .icon(Glyph::ArrowClockwise)
                .id("package-check")
        };
        let owner = store.clone();
        row.child(
            button
                .disabled(s.refused(ManageAction::Package { package }))
                .on_click(move |_, _, cx| request(&owner, package, if update { PackageAction::Update } else { PackageAction::Check }, cx))
                .build(theme),
        )
    }
    pub fn install(self, id: &'static str, label: String, store: &Entity<ManageStore>, theme: &Theme, cx: &App) -> ui::ButtonFace {
        let owner = store.clone();
        ui::button(label, ui::ButtonKind::Secondary, ui::ControlSize::Regular)
            .id(id)
            .disabled(store.read(cx).refused(ManageAction::Package { package: self.package }))
            .on_click(move |_, _, cx| request(&owner, self.package, PackageAction::Install, cx))
            .build(theme)
    }
}
fn success(title: String, detail: Option<String>, backup: Option<String>, model: Arc<ManageModel>, include: bool, theme: &Theme) -> Div {
    let mut banner = ui::panel_banner(title, theme).symbol(Glyph::Check);
    if let Some(text) = detail {
        banner = banner.detail(text)
    }
    if let Some(path) = backup {
        banner = banner.button(
            if include { "copy-include-backup" } else { "copy-install-backup" },
            t("ui-files-copy-path"),
            move |_, _, cx| ui::clipboard::copy(path.clone(), cx),
        );
    }
    div().child(banner.dismiss(if include { "include-dismiss" } else { "install-dismiss" }, move |_, _, _| {
        if include { model.dismiss_include() } else { model.dismiss_install() }
    }))
}
pub(super) fn view(store: &Entity<ManageStore>, theme: &Theme, cx: &App) -> Div {
    let s = store.read(cx);
    let state = &s.packages;
    let mut body = div().flex().flex_col().flex_none();
    match &state.pane.banner {
        Some(InstallBanner::Running { title, detail }) => {
            let mut banner = ui::panel_banner(title.clone(), theme).progress();
            if let Some(detail) = detail {
                banner = banner.detail(detail.clone())
            }
            body = body
                .when(state.pane.job.as_ref().is_some_and(|j| j.slow), |e| e.debug_selector(|| "ui-site-slow".into()))
                .child(banner)
                .when(state.output.truncated, |e| e.child(t("ui-cert-truncated")))
                .child(state.output.lines.view("install-output", theme))
        }
        Some(InstallBanner::Done { title, detail, backup }) => {
            body = body.child(success(title.clone(), detail.clone(), backup.clone(), s.model.clone(), false, theme))
        }
        Some(InstallBanner::Failed {
            title,
            detail,
            button,
            toggles_output,
            shows_output,
            command,
        }) => {
            let mut banner = ui::panel_banner(title.clone(), theme).alert();
            if let Some(detail) = detail {
                banner = banner.detail(detail.clone())
            }
            let (owner, toggle) = (store.clone(), *toggles_output);
            let retry = banner.button("package-retry", button.clone(), move |_, _, cx| {
                owner.update(cx, |m, cx| {
                    if toggle {
                        m.packages.expanded = !m.packages.expanded;
                        cx.notify()
                    } else {
                        m.started(m.model.retry_package(), cx)
                    }
                })
            });
            let output = &state.output;
            let below = if let Some(command) = command {
                Some(ui::command_line("copy-keyring", command.clone(), theme).into_any_element())
            } else if state.expanded {
                Some(output.lines.with_copy("install-output", "copy-output", theme).into_any_element())
            } else if *shows_output && !output.bytes.is_empty() {
                Some(output.lines.view("install-output", theme).into_any_element())
            } else {
                None
            };
            let failure = div().debug_selector(|| "package-failure".into()).flex().flex_col();
            body = body.child(failure.child(retry).children(below))
        }
        None => {}
    }
    if let Some(path) = &state.pane.include_backup {
        body = body.child(success(
            tf("manage-include-done", &[("path", Arg::Str(path.clone()))]),
            None,
            Some(path.clone()),
            s.model.clone(),
            true,
            theme,
        ))
    }
    if state.pane.include_output.is_some() {
        let owner = store.clone();
        body = body
            .child(
                ui::panel_banner(t("ui-include-reverted"), theme)
                    .detail(t("ui-site-not-reloaded"))
                    .alert()
                    .button("include-output", t("ui-site-output"), move |_, _, cx| {
                        owner.update(cx, |s, cx| {
                            let state = &mut s.packages;
                            if state.include_output.take().is_none() {
                                state.include_output = state.pane.include_output.clone().map(Into::into)
                            }
                            cx.notify()
                        })
                    }),
            )
            .when_some(state.include_output.as_ref(), |e, text| {
                e.child(text.with_copy("include-output-text", "copy-include", theme))
            })
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_character_is_held_back() {
        let mut job = JobOutput::default();
        let mut live = ui::LiveOutput::new();
        let mut read = |stream: u64, first: u64, bytes: &[u8]| {
            let change = job.apply(
                stream,
                OutputBlock {
                    version: 1,
                    first,
                    next: 0,
                    bytes: bytes.into(),
                    truncated: first > 0,
                },
            );
            let summary = (change.reset, change.dropped, change.truncated, change.added.clone());
            live.apply(change);
            assert_eq!(live.text(), job.lines.text().as_ref());
            (summary, job.lines.text().to_string())
        };
        let text = "安装完成".as_bytes();
        let change = |reset, dropped, truncated, added: &str, shown: &str| ((reset, dropped, truncated, added.to_owned()), shown.to_owned());
        assert_eq!(read(1, 0, &text[..4]), change(true, 0, false, "安", "安"));
        assert_eq!(read(1, 0, &text[4..5]), change(false, 0, false, "", "安"));
        assert_eq!(read(1, 0, &text[5..]), change(false, 0, false, "装完成", "安装完成"));
        assert_eq!(read(1, 0, b""), change(false, 0, false, "", "安装完成"));
        assert_eq!(read(1, 6, &text[..2]), change(false, 6, true, "", "完成"));
        assert_eq!(read(1, 9, &text[2..3]), change(false, 3, true, "安", "成安"));
        assert_eq!(read(1, 90, b"later"), change(false, 6, true, "later", "later"));
        assert_eq!(read(2, 0, b"next"), change(true, 0, false, "next", "next"));
    }
}
