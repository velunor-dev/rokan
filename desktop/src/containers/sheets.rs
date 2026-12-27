//! Mirrors RokanViews/Containers/ContainerSheets.swift. Only the core can issue a confirmation.
//! Run previews use the core's stdin form. Environment values never enter preview or clipboard text.
use super::*;
use ContainerSheet::*;
use ui::{
    ButtonKind::{Danger, Primary},
    ButtonState::Normal,
    ControlSize::Regular,
};
pub fn present(root: &Entity<Store>, w: &mut Window, cx: &mut App) {
    let Some(shell) = sheet::root(w, cx) else { return };
    if shell.read(cx).sheet.is_some() {
        return;
    }
    let s = root.read(cx);
    let store = s.features.containers.clone();
    let c = store.read(cx);
    if let Some(request) = c.snapshot.pending.clone() {
        let view = cx.new(|_| Confirm {
            root: root.clone(),
            request,
            volumes: false,
            life: Default::default(),
        });
        sheet::present(view.into(), w, cx);
    } else if let Some(kind) = c.snapshot.sheet {
        let image = if kind == Pull && c.pull.running {
            c.pull.image.clone()
        } else {
            c.snapshot.image.clone()
        };
        let sample = kind == Run && c.sample_run;
        if sample {
            store.update(cx, |s, _| s.sample_run = false)
        }
        let view = cx.new(|cx| Form::new(root.clone(), kind, image, sample, w, cx));
        sheet::present(view.into(), w, cx);
    }
}
struct Confirm {
    root: Entity<Store>,
    request: ContainerRequest,
    volumes: bool,
    life: ui::SheetLife,
}
impl Render for Confirm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.request.id;
        if self.root.read(cx).features.containers.read(cx).snapshot.pending.as_ref().map(|r| r.id) != Some(id) {
            self.life.close(cx);
        }
        let r = &self.request;
        let theme = self.root.read(cx).theme();
        let c = &r.confirmation;
        let mut dialog = ui::confirm_dialog(c.title.clone(), c.consequence.clone(), c.action.clone(), true);
        if !c.items.is_empty() {
            let remove = matches!(r.action, ContainerAction::Remove { volumes: false });
            let mut detail = div().mt(px(theme.metrics.spacing[2]));
            if remove {
                let mut text = t("ui-container-anonymous");
                if c.items.len() == 1 {
                    text.push(' ');
                    text.push_str(&c.items[0])
                }
                let view = cx.entity();
                detail = detail.child(div().debug_selector(|| "container-anonymous".into()).child(ui::tooltip(
                    "container-anonymous-tip",
                    t("ui-tip-anonymous-volume"),
                    ui::labeled_checkbox(text, self.volumes, false, Normal, theme).on_change(move |_, _, _, cx| {
                        view.update(cx, |s, cx| {
                            s.volumes = !s.volumes;
                            cx.notify()
                        })
                    }),
                    theme,
                )))
            }
            if !remove || c.items.len() > 1 {
                detail = detail.child(
                    ui::scroll("removal-items", div(), ui::ScrollAxis::Vertical)
                        .max_h(px(theme.metrics.dock_min))
                        .font_family(theme.terminal_family.clone())
                        .children(c.items.iter().map(|v| div().child(v.clone()))),
                )
            }
            dialog = dialog.detail(detail)
        }
        dialog.life(self.life).build(
            theme,
            cx.listener(|s, yes: &bool, _, cx| {
                if s.life.close(cx) {
                    s.root.read(cx).core().containers().answer_request(s.request.id, *yes, s.volumes);
                }
            }),
        )
    }
}
type Input = Entity<InputState>;
struct Pair {
    a: Input,
    b: Input,
    option: bool,
}
struct Form {
    root: Entity<Store>,
    kind: ContainerSheet,
    image: Input,
    name: Input,
    driver: Input,
    subnet: Input,
    images: Vec<String>,
    rows: [Vec<Pair>; 3],
    restart: usize,
    enter: bool,
    busy: bool,
    error: Option<String>,
    life: ui::SheetLife,
}
const RESTART: [&str; 4] = ["no", "always", "unless-stopped", "on-failure"];
const LABELS: [(&str, &str); 3] = [
    ("ui-container-port-map", "ui-container-add-port"),
    ("ui-container-env", "ui-container-add-env"),
    ("ui-container-mount-map", "ui-container-add-mount"),
];
fn field(key: &str, value: &str, w: &mut Window, cx: &mut Context<Form>) -> Input {
    let input = ui::input_state(t(key), if key == "ui-container-image" { "nginx:latest" } else { "" }, false, w, cx);
    if !value.is_empty() {
        ui::fill_input(&input, value.to_owned(), w, cx)
    }
    cx.subscribe(&input, |_, _, ev: &InputEvent, cx| {
        if matches!(ev, InputEvent::Change) {
            cx.notify()
        }
    })
    .detach();
    input
}
fn value(input: &Input, cx: &App) -> String {
    ui::input_value(input, cx).to_string()
}
fn input(field: &Input, t: &Theme) -> Div {
    div().flex_1().min_w_0().child(ui::text_input(field, t).mono(true).build())
}
impl Form {
    fn new(root: Entity<Store>, kind: ContainerSheet, image: String, sample: bool, w: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::lock::on_lock(&root, w, cx, |s, w, cx| {
            for input in [&s.image, &s.name, &s.driver, &s.subnet]
                .into_iter()
                .chain(s.rows.iter().flatten().flat_map(|r| [&r.a, &r.b]))
            {
                ui::fill_input(input, "", w, cx);
            }
            s.rows = Default::default();
            s.life.close(cx);
            s.enter = false;
        });
        let sample = sample.then(shot::sample);
        let mut form = Self {
            root,
            kind,
            image: field("ui-container-image", &image, w, cx),
            name: field("ui-container-name", sample.as_ref().map_or("", |s| s.name.as_str()), w, cx),
            driver: field("ui-container-driver", if kind == Network { "bridge" } else { "local" }, w, cx),
            subnet: field("ui-container-subnet", "", w, cx),
            images: vec![],
            rows: Default::default(),
            restart: 2,
            enter: false,
            busy: false,
            error: None,
            life: Default::default(),
        };
        if kind == Run {
            let model = form.root.read(cx).core().containers();
            cx.spawn(async move |weak, cx| {
                let result = model.available_images().await;
                let _ = weak.update(cx, |s, cx| {
                    match result {
                        Ok(images) => s.images = images,
                        Err(e) => s.error = Some(e.to_string()),
                    }
                    cx.notify()
                });
            })
            .detach();
            if let Some(spec) = sample {
                for (i, rows) in [spec.ports, spec.env, spec.mounts].into_iter().enumerate() {
                    for v in rows {
                        if let Some((a, b)) = v.split_once(if i == 1 { '=' } else { ':' }) {
                            form.add(i, a, b.trim_end_matches("/tcp"), w, cx)
                        }
                    }
                }
            }
        }
        form
    }
    fn add(&mut self, i: usize, a: &str, b: &str, w: &mut Window, cx: &mut Context<Self>) {
        let key = LABELS[i].0;
        self.rows[i].push(Pair {
            a: field(key, a, w, cx),
            b: field(key, b, w, cx),
            option: false,
        })
    }
    fn spec(&self, cx: &App) -> RunSpec {
        let rows = |i: usize| {
            self.rows[i]
                .iter()
                .map(|r| {
                    let separator = if i == 1 { "=" } else { ":" };
                    let suffix = match (i, r.option) {
                        (0, true) => "/udp",
                        (0, false) => "/tcp",
                        (2, true) => ":ro",
                        _ => "",
                    };
                    format!("{}{separator}{}{suffix}", value(&r.a, cx), value(&r.b, cx))
                })
                .collect()
        };
        RunSpec {
            image: value(&self.image, cx),
            name: value(&self.name, cx),
            ports: rows(0),
            env: rows(1),
            mounts: rows(2),
            restart: RESTART[self.restart].into(),
        }
    }
    fn submit(&mut self, yes: bool, cx: &mut Context<Self>) {
        let s = self.root.read(cx);
        let c = s.features.containers.read(cx);
        if self.life.closing() || self.busy || s.boot().lock.locked || c.snapshot.sheet != Some(self.kind) {
            return;
        }
        if !yes {
            self.rows[1].clear();
            c.model.present(None, String::new());
            self.life.close(cx);
            return;
        }
        let model = &c.model;
        let name = value(&self.name, cx);
        if matches!(self.kind, Volume | Network) && !resource_ready(name.clone(), value(&self.driver, cx)) {
            return;
        }
        let job = match self.kind {
            Run => {
                let spec = self.spec(cx);
                if model.run_preview(spec.clone()).is_err() {
                    return;
                }
                model.run_selected(spec, self.enter)
            }
            Pull => {
                let image = value(&self.image, cx);
                if !image.is_empty() && !c.pull.running {
                    model.pull(image)
                }
                return;
            }
            Volume => model.create_volume(name, value(&self.driver, cx)),
            Network => model.create_network(name, value(&self.driver, cx), value(&self.subnet, cx)),
        };
        match job {
            Err(e) => self.error = Some(e.to_string()),
            Ok(job) => {
                self.busy = true;
                self.error = None;
                cx.spawn(async move |weak, cx| {
                    let result = job.finish().await;
                    let _ = weak.update(cx, |s, cx| {
                        s.busy = false;
                        s.error = result.err().map(|e| e.to_string());
                        if s.error.is_none() {
                            s.life.close(cx);
                            s.rows[1].clear();
                        }
                        cx.notify()
                    });
                })
                .detach()
            }
        }
        cx.notify()
    }
    fn pairs(&self, i: usize, theme: &Theme, cx: &Context<Self>) -> Div {
        let (key, add) = LABELS[i];
        let m = &theme.metrics;
        let mut fields = div().flex().flex_col().gap(px(m.spacing[1])).child(t(key));
        for (j, r) in self.rows[i].iter().enumerate() {
            let owner = cx.entity();
            let mut row = div()
                .id((key, j))
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .child(input(&r.a, theme))
                .child(if i == 1 { "=" } else { "→" })
                .child(input(&r.b, theme));
            if i == 0 {
                row = row.child(ui::dropdown(
                    t("ui-transfers-protocol"),
                    vec![ui::Choice::new("tcp"), ui::Choice::new("udp")],
                    usize::from(r.option),
                    theme,
                    cx.listener(move |s, k: &usize, _, cx| {
                        s.rows[i][j].option = *k == 1;
                        cx.notify()
                    }),
                ))
            }
            if i == 2 {
                row = row.child(
                    ui::labeled_checkbox(t("ui-container-readonly"), r.option, false, Normal, theme).on_change(move |_, _, _, cx| {
                        owner.update(cx, |s, cx| {
                            let v = &mut s.rows[i][j].option;
                            *v = !*v;
                            cx.notify()
                        })
                    }),
                )
            }
            fields = fields.child(
                row.child(
                    ui::icon_button(t("ui-delete"), Glyph::X, ui::IconButtonSize::Inline)
                        .id("remove")
                        .look(ui::IconLook::Bare)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.rows[i].remove(j);
                            cx.notify()
                        }))
                        .build(theme),
                ),
            )
        }
        fields.child(
            div().flex().child(
                ui::button(t(add), ui::ButtonKind::Text, Compact)
                    .icon(Glyph::Plus)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.add(i, "", "", w, cx);
                        cx.notify()
                    }))
                    .build(theme),
            ),
        )
    }
    fn run(&self, theme: &Theme, w: &Window, cx: &Context<Self>) -> (Div, bool) {
        let s = self.root.read(cx);
        let c = s.features.containers.read(cx);
        let m = &theme.metrics;
        let host = c
            .sample_hosts
            .get(&c.snapshot.connection)
            .cloned()
            .or_else(|| s.core().hosts().row(c.snapshot.connection.clone()).map(|r| r.name))
            .unwrap_or_default();
        let current = ui::input_value(&self.image, cx).clone();
        let images = self
            .images
            .iter()
            .map(|name| {
                let name = name.clone();
                let image = self.image.clone();
                ui::MenuItem::choice(name.clone(), name == current.as_ref(), move |w, cx| ui::fill_input(&image, name.clone(), w, cx))
            })
            .collect();
        let image = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[1]))
            .flex_1()
            .min_w_0()
            .child(t("ui-container-image"))
            .child(
                div().flex().items_center().child(input(&self.image, theme)).child(
                    ui::menu(images).build(
                        "images",
                        ui::icon_button(t("ui-container-image"), Glyph::CaretDown, ui::IconButtonSize::Inline)
                            .id("image-picker")
                            .look(ui::IconLook::Bare)
                            .disabled(self.images.is_empty())
                            .trigger(theme),
                        theme,
                    ),
                ),
            );
        let owner = cx.entity();
        let mut body = div().flex().flex_col().px(px(m.spacing[1])).gap(px(m.spacing[3])).child(
            div().flex().gap(px(m.spacing[2])).child(image).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(m.spacing[1]))
                    .child(t("ui-container-name"))
                    .child(input(&self.name, theme)),
            ),
        );
        for i in 0..3 {
            body = body.child(self.pairs(i, theme, cx))
        }
        body = body
            .child(div().debug_selector(|| "run-restart-label".into()).child(t("ui-container-restart")))
            .child(ui::dropdown(
                t("ui-container-restart"),
                RESTART.iter().map(|r| ui::Choice::new(restart_label((*r).into()))).collect(),
                self.restart,
                theme,
                cx.listener(|s, i: &usize, _, cx| {
                    s.restart = *i;
                    cx.notify()
                }),
            ))
            .child(div().flex().items_center().justify_between().child(t("ui-container-enter-after")).child(
                ui::toggle(t("ui-container-enter-after"), self.enter, Normal, theme).on_change(move |on, _, _, cx| {
                    owner.update(cx, |s, cx| {
                        s.enter = on;
                        cx.notify()
                    })
                }),
            ));
        let body = div()
            .line_height(px(m.spacing[3]))
            .flex()
            .flex_col()
            .h(px((f32::from(crate::frame::inner_size(w).height) - m.editor_footer_height - m.h44 * 3.)
                .min(m.editor_advanced_height)
                .max(m.h44)))
            .gap(px(m.spacing[2]))
            .child(ui::scroll(
                "run-fields",
                div().debug_selector(|| "run-fields".into()).flex_1().min_h_0().child(body),
                ui::ScrollAxis::Vertical,
            ))
            .child(label("ui-container-preview", "host", &host));
        match c.model.run_preview(self.spec(cx)) {
            Ok(command) => (
                body.child(ui::command_line("copy-preview", command, theme).debug_selector(|| "run-preview".into())),
                true,
            ),
            Err(RunError::Invalid { message }) => (
                body.when(!ui::input_value(&self.image, cx).is_empty(), |e| {
                    e.child(ui::alert_text("image-error", message, theme))
                }),
                false,
            ),
        }
    }
    fn pull(&self, p: &PullState, theme: &Theme, cx: &App) -> (Div, bool) {
        let m = &theme.metrics;
        let image = value(&self.image, cx);
        let error = p.failure.as_ref().filter(|_| p.image == image);
        let mut body = div().child(t("ui-container-image")).child(if p.running {
            div().child(p.image.clone())
        } else {
            let mut field = ui::text_input(&self.image, theme).mono(true);
            if let Some(error) = error {
                field = field.error(error.clone())
            }
            div().child(field.build())
        });
        if error.is_none() {
            body = body.child(div().text_color(theme.color(TextSecondary)).child(t("ui-container-image-hint")))
        }
        if p.running || p.ended.is_some() && p.image == image {
            let mut layers = ui::scroll("layer-list", div(), ui::ScrollAxis::Vertical)
                .max_h(px(m.center_min_height))
                .font_family(theme.terminal_family.clone());
            if !p.layers.is_empty() {
                layers = layers.child(tf(
                    "ui-container-layers-progress",
                    &[
                        ("n", Arg::Str(p.layers.len().to_string())),
                        ("done", Arg::Str(p.layers.iter().filter(|l| display::complete(l)).count().to_string())),
                    ],
                ));
                for layer in &p.layers {
                    layers = layers.child(
                        div()
                            .relative()
                            .flex()
                            .justify_between()
                            .p(px(m.spacing[1]))
                            .child(
                                div()
                                    .absolute()
                                    .h_full()
                                    .w(gpui_kit::relative(display::fraction(layer) as f32))
                                    .bg(theme.color(SelectionRow)),
                            )
                            .child(layer.id.clone())
                            .child(display::layer(layer)),
                    )
                }
            }
            layers = layers.children(p.other.iter().map(|v| div().child(v.clone())));
            if let Some(end) = &p.ended {
                layers = layers.child(
                    div()
                        .text_color(theme.color(if p.success { StatusOk } else { TextSecondary }))
                        .child(end.clone()),
                )
            }
            body = body.child(layers).when(!p.layers.is_empty(), |body| body.child(p.summary.clone()))
        }
        (body, !image.is_empty())
    }
}
impl Render for Form {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.root.read(cx).features.containers.read(cx).snapshot.sheet != Some(self.kind) {
            self.life.close(cx);
        }
        let s = self.root.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let c = s.features.containers.read(cx);
        let pulling = self.kind == Pull && c.pull.running;
        let title = t(match self.kind {
            Run => "containers-run",
            Pull => "containers-pull",
            Volume => "containers-create-volume",
            Network => "containers-create-network",
        });
        let (body, enabled) = match self.kind {
            Run => self.run(theme, w, cx),
            Pull => self.pull(&c.pull, theme, cx),
            Volume | Network => (
                div()
                    .flex()
                    .flex_col()
                    .gap(px(m.spacing[2]))
                    .child(t("ui-container-name"))
                    .child(input(&self.name, theme))
                    .child(t("ui-container-driver"))
                    .child(input(&self.driver, theme))
                    .when(self.kind == Network, |e| {
                        e.child(t("ui-container-optional-subnet")).child(input(&self.subnet, theme))
                    }),
                resource_ready(value(&self.name, cx), value(&self.driver, cx)),
            ),
        };
        let label = match self.kind {
            Run => "ui-container-create",
            Pull if pulling => "ui-container-stop-pull",
            Pull if c.pull.ended.is_some() && c.pull.image == value(&self.image, cx) => "ui-container-repull",
            Pull => "containers-pull",
            _ => "ui-create",
        };
        let actions = ui::actions_row(theme)
            .child(
                ui::button(t(if pulling { "ui-container-background" } else { "ui-cancel" }), Secondary, Regular)
                    .disabled(self.busy)
                    .on_click(cx.listener(|s, _, _, cx| s.submit(false, cx)))
                    .build(theme),
            )
            .child(
                ui::button(t(label), if pulling { Danger } else { Primary }, Regular)
                    .id(if self.kind == Run { "run-submit" } else { "container-submit" })
                    .disabled(!enabled || self.busy)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if pulling {
                            s.root.read(cx).core().containers().cancel_pull()
                        } else {
                            s.submit(true, cx)
                        }
                    }))
                    .when(pulling, |b| b.own_enter())
                    .build(theme),
            );
        let height = (f32::from(crate::frame::inner_size(w).height) - m.editor_footer_height - m.h44 * 3.)
            .min(m.editor_advanced_height)
            .max(m.h44);
        let fields = div()
            .max_h(px(height))
            .child(body)
            .when_some(self.error.clone(), |e, msg| e.child(ui::alert_text("container-sheet-error", msg, theme)));
        let fields = ui::scroll("container-form", fields, ui::ScrollAxis::Vertical);
        let width = if self.kind == Run { m.sheet_width } else { m.editor_simple_width }.min(f32::from(crate::frame::inner_size(w).width) - m.spacing[4]);
        ui::form_dialog_framed(
            title,
            None,
            fields,
            actions,
            if self.kind == Run { ui::FormFrame::Open } else { ui::FormFrame::Ruled },
            theme,
            cx.listener(|s, yes: &bool, _, cx| s.submit(*yes, cx)),
        )
        .life(self.life)
        .width(width)
    }
}

#[cfg(test)]
pub(super) fn assert_run_inputs(sheet: AnyView, w: &Window, cx: &App) {
    use gpui_kit::Focusable;
    let form = sheet.downcast::<Form>().ok().unwrap();
    let form = form.read(cx);
    let image = form.image.read(cx);
    assert!(image.focus_handle(cx).is_focused(w));
    assert_eq!(image.selected_range(), 0..shot::sample().image.len());
    assert_eq!(form.rows[1].len(), 2);
    for pair in &form.rows[1] {
        assert!(!pair.b.read(cx).presentation().is_masked());
    }
}

#[cfg(test)]
pub(super) fn run_buffers(sheet: AnyView, w: &mut Window, cx: &mut App) -> [Input; 3] {
    sheet.downcast::<Form>().ok().unwrap().update(cx, |f, cx| {
        f.add(1, "TOKEN", "fixture", w, cx);
        [f.image.clone(), f.rows[1][0].a.clone(), f.rows[1][0].b.clone()]
    })
}
