//! Adding a Windows computer: a command to run there and the line it ends with to paste here. The dialog opens from the
//! new connection editor, once that has played its exit. The core holds the state (rokan_app::windows_setup): every
//! edit goes to it at once, and an input only changes when the core has another value for it, as for a pasted line it
//! recognised, which it rewrites and names the connection after.
//! The core closes the dialog when the connection is saved or the app locks; the view then plays its exit.
//! `pending` is the save under way. The core reports `busy` only while it tries the connection.
use super::*;
use base::input::TextareaState;
use rokan_app::windows_setup::{SetupError, SetupField, SetupSnapshot, SetupSource, WindowsSetup};

const SOURCES: [(SetupSource, &str); 3] = [
    (SetupSource::Lan, "win-setup-source-lan"),
    (SetupSource::LanTailscale, "win-setup-source-tailscale"),
    (SetupSource::Any, "win-setup-source-any"),
];

pub(super) struct Setup {
    pub(super) store: Entity<Store>,
    core: Arc<Core>,
    pub(super) setup: Arc<WindowsSetup>,
    pub(super) port: Entity<InputState>,
    pub(super) info: Entity<TextareaState>,
    pub(super) name: Entity<InputState>,
    pub(super) pending: Option<bool>,
    content: gpui_kit::ScrollHandle,
    life: ui::SheetLife,
}

pub(super) fn open(store: Entity<Store>, group: Option<String>, shot: Option<crate::shot::ShotPage>, w: &mut Window, cx: &mut App) {
    let setup = store.read(cx).core().windows_setup();
    let opened = async move { setup.open(group).await };
    load(store, opened, move |store, w, cx| present(store, shot, w, cx), w, cx)
}

fn present(store: Entity<Store>, shot: Option<crate::shot::ShotPage>, w: &mut Window, cx: &mut App) {
    let core = store.read(cx).core().clone();
    if !core.windows_setup().state().open {
        return;
    }
    let view = cx.new(|cx| Setup::new(store, core, w, cx));
    if let Some(page) = shot {
        view.update(cx, |s, cx| shot::fill(s, page, w, cx))
    }
    crate::sheet::present(view.into(), w, cx);
}

fn follow<M: base::input::InputModeKind>(input: &Entity<base::input::InputBaseState<M>>, value: String, w: &mut Window, cx: &mut App) {
    if !input.read(cx).is_composing() && ui::input_value(input, cx).as_ref() != value {
        ui::fill_input(input, value, w, cx)
    }
}

impl Setup {
    fn new(store: Entity<Store>, core: Arc<Core>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let setup = core.windows_setup();
        let port = ui::input_state(t("ui-editor-port"), "", false, w, cx);
        let name = ui::input_state(t("ui-editor-name"), "", false, w, cx);
        let info = ui::command_input(t("win-setup-step-paste"), w, cx);
        info.update(cx, |i, cx| i.set_placeholder(t("win-setup-placeholder"), w, cx));
        ui::fill_input(&port, setup.state().port, w, cx);
        for (input, set) in [(&port, WindowsSetup::set_port as fn(&WindowsSetup, String)), (&name, WindowsSetup::set_name)] {
            cx.subscribe(input, move |s, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    set(&s.setup, ui::input_value(&input, cx).to_string())
                }
            })
            .detach();
        }
        cx.subscribe(&info, |s, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                s.setup.set_info(ui::input_value(&input, cx).to_string())
            }
        })
        .detach();
        cx.observe_in(&store.read(cx).pulse(ModelId::WindowsSetup).clone(), w, |s, _, w, cx| {
            let snapshot = s.setup.state();
            if !snapshot.open {
                s.life.close(cx);
                return;
            }
            follow(&s.port, snapshot.port, w, cx);
            follow(&s.info, snapshot.info, w, cx);
            follow(&s.name, snapshot.name, w, cx);
            cx.notify()
        })
        .detach();
        cx.on_release(|s, _| {
            if !s.life.closing() {
                s.setup.close()
            }
        })
        .detach();
        Self {
            store,
            core,
            setup,
            port,
            info,
            name,
            pending: None,
            content: Default::default(),
            life: Default::default(),
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.setup.close();
        self.life.close(cx);
    }

    fn set_pending(&mut self, pending: Option<bool>, cx: &mut Context<Self>) {
        self.pending = pending;
        for input in [&self.port, &self.name] {
            input.update(cx, |i, cx| i.set_disabled(pending.is_some(), cx))
        }
        self.info.update(cx, |i, cx| i.set_disabled(pending.is_some(), cx));
        cx.notify()
    }

    pub(super) fn save(&mut self, connect: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.life.closing() {
            return;
        }
        self.set_pending(Some(connect), cx);
        let (store, core, setup) = (self.store.clone(), self.core.clone(), self.setup.clone());
        let guard = crate::lock::Guard::new(store.read(cx));
        cx.spawn_in(w, async move |weak, cx| {
            let saved = crate::ai::approving(cx, |approval| setup.save(connect, approval)).await;
            let id = match saved.map(Option::flatten) {
                Ok(Some(id)) => id,
                unsaved => {
                    let _ = weak.update_in(cx, |s, w, cx| {
                        s.set_pending(None, cx);
                        if let Some(error) = s.setup.state().error {
                            s.focus(error.field, w, cx)
                        }
                        if let Err(error) = unsaved
                            && guard.valid()
                        {
                            failed(&s.store, error, cx)
                        }
                    });
                    return;
                }
            };
            if !connect || !guard.valid() {
                return;
            }
            core.hosts().select_host(Some(id.clone()));
            if let Err(error) = core.open_host(id).await {
                let _ = cx.update(|_, cx| failed(&store, error, cx));
            }
        })
        .detach()
    }

    fn focus(&self, field: SetupField, w: &mut Window, cx: &mut App) {
        let field = match field {
            SetupField::Port => self.port.focus_handle(cx),
            SetupField::Info | SetupField::Connection => self.info.focus_handle(cx),
        };
        field.focus(w, cx)
    }
}

struct Body<'a, 'b> {
    s: &'a Setup,
    row: &'a SetupSnapshot,
    theme: &'a Theme,
    cx: &'a Context<'b, Setup>,
}
impl Body<'_, '_> {
    fn error(&self, at: impl Fn(SetupField) -> bool) -> Option<&SetupError> {
        self.row.error.as_ref().filter(|e| at(e.field))
    }

    fn note(&self, key: &str) -> Div {
        let id = key.to_owned();
        div()
            .debug_selector(move || id)
            .text_size(px(self.theme.metrics.caption))
            .text_color(self.theme.color(TextTertiary))
            .child(t(key))
    }

    fn step(&self, n: usize, title: &str) -> Div {
        let (theme, m) = (self.theme, &self.theme.metrics);
        ui::vstack(m.spacing[1])
            .relative()
            .pl(px(m.h20 + m.spacing[2]))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(m.h20))
                    .rounded_full()
                    .bg(theme.color(SelectionSegment))
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextEmphasis))
                    .font_weight(ui::SEMIBOLD)
                    .child(n.to_string()),
            )
            .child(
                div()
                    .id(("win-setup-step", n))
                    .role(gpui_kit::Role::Heading)
                    .aria_label(t(title))
                    .line_height(px(m.h20))
                    .text_color(theme.color(TextEmphasis))
                    .font_weight(ui::SEMIBOLD)
                    .child(t(title)),
            )
    }

    fn select(&self, label: &str, choices: Vec<String>, selected: usize, change: impl Fn(&WindowsSetup, usize) + 'static) -> Div {
        let (theme, busy) = (self.theme, self.s.pending.is_some());
        let choices = choices.into_iter().map(|title| ui::Choice::new(title).disabled(busy)).collect();
        ui::vstack(theme.metrics.spacing[1])
            .child(self.note(label).text_color(theme.color(TextSecondary)))
            .child(ui::dropdown(
                t(label),
                choices,
                selected,
                theme,
                self.cx.listener(move |s, n: &usize, _, _| change(&s.setup, *n)),
            ))
    }

    fn run(&self) -> Div {
        let (theme, m) = (self.theme, &self.theme.metrics);
        let does = ["win-setup-does-install", "win-setup-does-keep"].map(|key| {
            ui::hstack(m.spacing[1])
                .items_start()
                .child(icon(Glyph::Check, px(m.icon_small), theme.color(TextTertiary)).flex_none())
                .child(self.note(key).flex_1().min_w_0().text_color(theme.color(TextSecondary)))
        });
        let source = SOURCES.iter().position(|(source, _)| *source == self.row.source).unwrap_or(0);
        let mut port = ui::text_input(&self.s.port, theme).label(t("ui-editor-port")).mono(true);
        if let Some(error) = self.error(|field| field == SetupField::Port) {
            port = port.error(error.text.clone())
        }
        self.step(2, "win-setup-step-run")
            .child(ui::command_below("win-setup-copy", self.row.command.clone(), t("win-setup-run-note"), theme))
            .child(ui::vstack(m.spacing[0]).children(does))
            .child(
                ui::hstack(m.spacing[2])
                    .items_start()
                    .child(
                        self.select("win-setup-source", SOURCES.iter().map(|(_, title)| t(title)).collect(), source, |setup, n| {
                            setup.set_source(SOURCES[n].0)
                        })
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(div().debug_selector(|| "win-setup-port".into()).w(px(m.h44 * 2.)).child(port.build())),
            )
            .when(self.row.source == SetupSource::Any, |d| {
                d.child(
                    ui::warning_text("win-setup-any-warning", t("win-setup-any-warning"), theme)
                        .debug_selector(|| "win-setup-any-warning".into())
                        .text_size(px(m.caption)),
                )
            })
    }

    fn paste(&self) -> Div {
        let (theme, m) = (self.theme, &self.theme.metrics);
        let error = self.error(|field| field != SetupField::Port);
        let submit = self.cx.listener(|s, _: &gpui_kit::KeyDownEvent, w, cx| s.save(true, w, cx));
        self.step(3, "win-setup-step-paste")
            .child(
                div()
                    .debug_selector(|| "win-setup-info".into())
                    .flex()
                    .child(ui::command_field("win-setup-info", &self.s.info, m.h32, theme, self.cx, submit).framed(error.is_some(), theme)),
            )
            .child(match error {
                Some(error) => ui::error_text_small("win-setup-error", error.text.clone(), theme)
                    .debug_selector(|| "win-setup-error".into())
                    .into_any_element(),
                None => self.note("win-setup-paste-hint").into_any_element(),
            })
    }

    fn identity(&self) -> Div {
        let (store, m) = (self.s.store.read(self.cx), &self.theme.metrics);
        let ids: Vec<_> = std::iter::once(None).chain(store.hosts().groups.iter().map(|g| Some(g.id.clone()))).collect();
        let titles = std::iter::once(t("ui-editor-group-none")).chain(store.group_paths()).collect();
        let selected = ids.iter().position(|id| *id == self.row.group).unwrap_or(0);
        ui::hstack(m.spacing[2])
            .items_start()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(ui::text_input(&self.s.name, self.theme).label(t("ui-editor-name")).build()),
            )
            .child(
                self.select("ui-editor-group", titles, selected, move |setup, n| setup.set_group(ids[n].clone()))
                    .w(px(m.h40 * 5.)),
            )
    }

    fn agent(&self) -> Div {
        let state = if self.s.pending.is_some() {
            ButtonState::Disabled
        } else {
            ButtonState::Normal
        };
        let (note, setup, on) = (t("win-setup-agent-note"), self.s.setup.clone(), self.row.install_agent);
        ui::hstack(self.theme.metrics.spacing[1])
            .child(
                ui::labeled_checkbox(t("win-setup-agent"), on, false, state, self.theme)
                    .description(note)
                    .on_change(move |_, _, _, _| setup.set_install_agent(!on)),
            )
            .child(self.note("win-setup-agent-note").flex_1().min_w_0())
    }

    fn footer(&self) -> Div {
        let (theme, m) = (self.theme, &self.theme.metrics);
        ui::hstack(m.spacing[1])
            .flex_none()
            .h(px(m.editor_footer_height))
            .px(px(m.spacing[4]))
            .child(
                ui::hstack(m.spacing[1])
                    .flex_1()
                    .min_w_0()
                    .text_color(theme.color(TextSecondary))
                    .when_some(self.row.busy.clone(), |d, busy| {
                        d.child(ui::spinner(theme))
                            .child(div().debug_selector(|| "win-setup-busy".into()).truncate().child(busy))
                    }),
            )
            .child(
                ui::button(t("ui-cancel"), Secondary, Regular)
                    .id("win-setup-cancel")
                    .on_click(self.cx.listener(|s, _, _, cx| s.cancel(cx)))
                    .build(theme),
            )
            .children([false, true].map(|connect| {
                ui::button(
                    t(if connect { "ui-save-connect" } else { "ui-save" }),
                    if connect { Primary } else { Secondary },
                    Regular,
                )
                .id(if connect { "win-setup-save-connect" } else { "win-setup-save" })
                .disabled(self.s.pending.is_some())
                .on_click(self.cx.listener(move |s, _, w, cx| s.save(connect, w, cx)))
                .build(theme)
            }))
    }
}

impl Render for Setup {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = self.setup.state();
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let b = Body { s: self, row: &row, theme, cx };
        let title = t("win-setup-title");
        let width = m.h40 * 16.;
        let line = || div().flex_none().h(px(m.separator)).bg(theme.color(Separator));
        let head = ui::sheet_header(title.clone(), None, theme).flex_none().child(div().flex_1()).child(
            ui::icon_button(t("ui-close"), Glyph::X, ui::IconButtonSize::Toolbar)
                .id("win-setup-close")
                .on_click(cx.listener(|s, _, _, cx| s.cancel(cx)))
                .build(theme),
        );
        let body = ui::vstack(m.spacing[3])
            .p(px(m.spacing[4]))
            .line_height(px(m.spacing[3]))
            .child(b.step(1, "win-setup-step-open").child(b.note("win-setup-step-open-note")))
            .child(b.run())
            .child(b.paste())
            .child(b.identity())
            .when(row.agent_available, |d| d.child(b.agent()));
        let popup = ui::floating(theme)
            .debug_selector(|| "sheet-windows-setup".into())
            .flex()
            .flex_col()
            .overflow_hidden()
            .max_h(ui::dialog_room(w, theme).height - px(2. * m.spacing[4]))
            .child(head)
            .child(line())
            .child(
                div().flex().min_h_0().child(
                    ui::scroll("win-setup-body", div().flex_1().min_w_0(), ui::ScrollAxis::Vertical)
                        .handle(&self.content)
                        .child(body),
                ),
            )
            .child(line())
            .child(b.footer());
        let reply = cx.listener(|s, yes: &bool, w, cx| if *yes { s.save(true, w, cx) } else { s.cancel(cx) });
        ui::form_popup(title.into(), popup, std::rc::Rc::new(reply), theme)
            .dimmed()
            .fit_window(gpui_kit::size(px(width), px(0.)))
            .width(width)
            .pages(&self.content)
            .life(self.life)
    }
}
