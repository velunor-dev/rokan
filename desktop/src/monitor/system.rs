//! Mirrors RokanViews/Monitor/SystemPanel.swift.
use super::*;
use crate::bench;
use rokan_app::settings::LocalShell;

const GROUPS: [(InfoGroup, &str, &str); 5] = [
    (InfoGroup::Cpu, "cpu", "ui-monitor-cpu"),
    (InfoGroup::Memory, "memory", "ui-monitor-memory"),
    (InfoGroup::Disk, "disk", "ui-system-disk"),
    (InfoGroup::Gpu, "gpu", "ui-monitor-gpu"),
    (InfoGroup::System, "system", "hosts-column-os"),
];

fn shell_name(choice: LocalShell) -> &'static str {
    static AUTO: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    match choice {
        LocalShell::Cmd => "cmd.exe",
        LocalShell::PowerShell => "powershell.exe",
        LocalShell::Wsl => "wsl.exe",
        LocalShell::Auto => AUTO.get_or_init(|| {
            if std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|p| p.is_absolute() && p.join("pwsh.exe").is_file())) {
                "pwsh.exe"
            } else {
                "powershell.exe"
            }
        }),
    }
}
pub struct System {
    root: Entity<Store>,
    connection: Option<String>,
    open: [bool; 3],
    refreshing: bool,
    error: Option<String>,
    info: [Vec<InfoLine>; GROUPS.len()],
    collected: Option<String>,
    version: Option<u64>,
    language: String,
    history: Vec<rokan_app::bench::BenchRecord>,
    last: Option<i64>,
}
impl System {
    pub fn new(root: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&root, |_, _, _: &crate::bridge::SettingsChanged, cx| cx.notify()).detach();
        cx.observe(&root, |s: &mut Self, r, cx| {
            if r.read(cx).boot().lock.locked {
                s.history.clear();
                s.connection = None;
                s.error = None;
                s.info = Default::default();
                s.collected = None;
            }
        })
        .detach();
        Self {
            root,
            connection: None,
            open: [true; 3],
            refreshing: false,
            error: None,
            info: Default::default(),
            collected: None,
            version: None,
            language: String::new(),
            history: vec![],
            last: None,
        }
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.connection.clone() else { return };
        let model = self.root.read(cx).core().monitor();
        self.open[0] = true;
        self.refreshing = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = model.refresh_info(id.clone()).await;
            let _ = weak.update(cx, |s, cx| {
                if s.connection.as_ref() == Some(&id) {
                    s.refreshing = false;
                    s.error = result.err().map(|e| e.to_string());
                    cx.notify()
                }
            });
        })
        .detach()
    }
    fn config(&self, theme: &Theme) -> Div {
        let m = &theme.metrics;
        let mut body = div()
            .px(px(m.spacing[3]))
            .when_some(self.error.as_ref(), |e, v| e.child(ui::error_text("system-error", v.clone(), theme)));
        for ((_, id, key), rows) in GROUPS.into_iter().zip(&self.info) {
            if rows.is_empty() {
                continue;
            }
            body = body.child(
                div()
                    .id(id)
                    .py(px(m.spacing[1]))
                    .debug_selector(move || format!("system-config-{id}"))
                    .child(
                        div()
                            .text_size(px(m.caption))
                            .line_height(px(m.caption * 1.2))
                            .text_color(theme.color(TextTertiary))
                            .child(t(key)),
                    )
                    .children(rows.iter().enumerate().map(|(i, row)| {
                        let help = row.model.as_ref().map(|model| format!("{} · {model}", row.label));
                        let line = div().child(ui::key_value_line("config-value", row.label.clone(), row.value.clone(), false, theme));
                        let wrap = div().id(("config-row", i));
                        if let Some(help) = help {
                            wrap.child(ui::tooltip("config-model", help, line, theme))
                        } else {
                            wrap.child(line)
                        }
                    })),
            )
        }
        body
    }
    fn details(&self, id: &str, s: &Store, cx: &App) -> Div {
        let theme = s.theme();
        let m = s.features.monitor.read(cx);
        let local = id == m.local;
        let line = |id: String, title: String, value: String, mono| {
            ui::key_value_line(id.clone(), title, value, mono, theme)
                .h(px(theme.metrics.h24))
                .debug_selector(move || format!("system-detail-{id}"))
        };
        let mut body =
            div()
                .px(px(theme.metrics.spacing[3]))
                .py(px(theme.metrics.spacing[2]))
                .child(
                    div()
                        .font_weight(crate::ui::SEMIBOLD)
                        .child(t(if local { "ui-system-runtime" } else { "ui-editor-connection" })),
                );
        if local {
            let uptime = m.summary.local_usage.as_ref().map_or("", |usage| &usage.uptime_text);
            return body
                .child(line("uptime".into(), t("hosts-column-uptime"), display::shown(uptime).to_owned(), false))
                .child(line(
                    "shell".into(),
                    t("ui-system-shell"),
                    shell_name(s.settings().local_shell).to_owned(),
                    true,
                ));
        }
        if let Some(row) = s.core().hosts().row(id.into()) {
            let known = |key| self.info.iter().flatten().any(|field| field.key == key);
            let lines = host_details(row, m.usage.get(id).cloned())
                .lines
                .into_iter()
                .filter(|line| match line.id.as_str() {
                    "os" => !known("monitor-info-os"),
                    "kernel" => !known("monitor-info-kernel"),
                    _ => true,
                });
            body = body.children(lines.map(|l| line(l.id, l.title, l.value, l.mono)));
        }
        if let Some(a) = s.core().monitor().agent(id.into()).filter(|a| show_system_agent(a.state, a.failed)) {
            let id = id.to_owned();
            body = body
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme.metrics.spacing[1]))
                        .debug_selector(|| "system-agent-row".into())
                        .text_size(px(theme.metrics.body))
                        .child(div().flex_none().text_color(theme.color(TextTertiary)).child(t("ui-system-agent")))
                        .child(
                            div()
                                .debug_selector(|| "monitor-agent-text".into())
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_right()
                                .font_weight(crate::ui::SEMIBOLD)
                                .text_color(theme.color(Text))
                                .child(a.text),
                        )
                        .when(a.state == MonitorAgentState::Running, |e| {
                            e.child(
                                ui::button(t("monitor-agent-uninstall-action"), ui::ButtonKind::Text, ui::ControlSize::Compact)
                                    .id("monitor-agent-uninstall")
                                    .on_click(move |_, w, cx| agent::confirm(id.clone(), w, cx))
                                    .build(theme)
                                    .text_color(theme.color(TextTertiary)),
                            )
                        }),
                )
                .when(!a.note.is_empty(), |e| e.child(div().text_color(theme.color(TextTertiary)).child(a.note)));
            if let Some((_, msg)) = m.error.as_ref().filter(|(host, _)| Some(host) == self.connection.as_ref()) {
                body = body.child(ui::error_text("system-change-error", msg.clone(), theme))
            }
        }
        body
    }
}
impl Render for System {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.root.read(cx);
        let m = s.features.monitor.read(cx);
        let Some(id) = store::target(s, m) else {
            return div().child(t("ui-monitor-none"));
        };
        let bench = s.features.bench.read(cx);
        let changed = self.connection.as_deref() != Some(id);
        if changed {
            self.connection = Some(id.into());
            self.open = [!bench.preview, true, true];
            self.error = None;
            self.refreshing = false
        }
        let reload = changed || m.summary.language != self.language;
        if reload || self.version != Some(m.summary.info_version) {
            let info = s.core().monitor().info(id.into());
            self.info = GROUPS.map(|(group, _, _)| info.iter().filter(|f| f.group == group).cloned().collect());
            self.collected = s.core().monitor().info_at(id.into()).map(|at| {
                tf(
                    "ui-system-collected",
                    &[(
                        "time",
                        Arg::Str(rokan_app::format::display_date(at, rokan_app::format::DateStyle::Collected, None)),
                    )],
                )
            });
            self.version = Some(m.summary.info_version);
            self.language.clone_from(&m.summary.language)
        }
        let last = bench.entry(id).and_then(|e| {
            if let rokan_app::bench::BenchState::Done { record_id } = e.state {
                Some(record_id)
            } else {
                None
            }
        });
        if reload || self.last != last {
            self.history = s.core().bench().history(id.into());
            self.last = last
        }
        let local = id == m.local;
        let motion = s.theme().motion;
        let keys = ["ui-system-config", "bench-title", if local { "ui-system-local" } else { "ui-system-host" }];
        let mut list = ui::scroll("system-scroll", div().size_full(), ui::ScrollAxis::Vertical).edge_fade(Panel, s.theme());
        for (i, key) in keys.into_iter().enumerate() {
            let open = self.open[i];
            let progress = ui::motion::expansion(("system-section", i), open, motion, w, cx);
            let s = self.root.read(cx);
            let theme = s.theme();
            let m = &theme.metrics;
            let id = self.connection.as_deref().unwrap();
            let meta = match i {
                0 => self.collected.clone(),
                1 if !self.history.is_empty() => Some(tf("ui-bench-runs", &[("count", Arg::Str(self.history.len().to_string()))])),
                _ => None,
            };
            let title = t(key);
            let trigger = ui::disclosure(key, title.clone(), open)
                .build(theme)
                .justify_start()
                .flex_1()
                .min_w_0()
                .gap(px(m.spacing[1]))
                .h(px(m.h32))
                .child(div().font_weight(crate::ui::SEMIBOLD).child(title))
                .when_some(meta, |e, text| {
                    e.child(div().truncate().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(text))
                })
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.open[i] = !s.open[i];
                    cx.notify()
                }));
            let header = ui::panel_header(theme).child(trigger).when(i == 0, |e| {
                e.child(
                    ui::icon_button(t("ui-system-refresh"), Glyph::ArrowClockwise, ui::IconButtonSize::Inline)
                        .animate_icon()
                        .id("system-config-refresh")
                        .look(ui::IconLook::Bare)
                        .disabled(self.refreshing)
                        .on_click(cx.listener(|s, _, _, cx| s.refresh(cx)))
                        .build(theme),
                )
            });
            list = list.child(header);
            if progress.shown() {
                let body = match i {
                    0 => self.config(theme),
                    1 => bench::group::body(id, &self.history, &self.root, cx),
                    _ => self.details(id, s, cx),
                };
                let rows = match i {
                    0 => self.info.iter().map(Vec::len).sum::<usize>() + GROUPS.len(),
                    1 => self.history.len() + 2,
                    _ => 9,
                };
                list = list.child(progress.reveal(("system-body", i), body, m.h28 * rows as f32))
            }
        }
        div().size_full().child(list)
    }
}
