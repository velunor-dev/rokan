//! Mirrors RokanViews/Containers/ContainerInspector.swift. The forward editor takes a connection ID.
use super::*;
use rokan_app::{
    format::{DateStyle, display_date},
    monitor::MonitorLevel,
};
pub struct Inspector(Entity<Store>, Option<Shown>);
struct Shown {
    id: String,
    row: ResourceRow,
    details: Option<ContainerDetails>,
    activity: Vec<ContainerActivity>,
    message: String,
    users: Vec<String>,
}
impl Inspector {
    pub fn new(store: Entity<Store>) -> Self {
        Self(store, None)
    }
    fn group(&self, key: &'static str, meta: Option<String>, content: Div) -> ui::DetailSection {
        ui::detail_section(&self.0, key, t(key), meta, content)
    }
}
pub fn mounts(items: &[Mount], theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .when(items.is_empty(), |e| e.child("—"))
        .children(items.iter().enumerate().map(|(i, mount)| {
            let label = format!("{} → {}", mount.source, mount.destination);
            let kind = t(if mount.kind == "volume" {
                "ui-container-volume"
            } else {
                "ui-container-folder"
            }) + if mount.read_only { " · ro" } else { "" };
            let row = div()
                .flex()
                .items_center()
                .h(px(m.h28))
                .gap(px(m.spacing[1]))
                .font_family(theme.terminal_family.clone())
                .child(div().min_w_0().truncate().text_ellipsis_middle().child(mount.source.clone()))
                .child("→")
                .child(div().min_w_0().truncate().text_ellipsis_middle().child(mount.destination.clone()))
                .child(div().flex_1())
                .child(div().flex_none().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(kind));
            ui::tooltip(("mount", i), label, row, theme)
        }))
}
fn line(key: &'static str, value: &str, theme: &Theme) -> AnyElement {
    let name = match key {
        "ID" | "CPU" => key.into(),
        _ => t(key),
    };
    ui::key_value_line(
        key,
        name,
        if value.is_empty() { "—" } else { value }.to_owned(),
        !matches!(key, "ui-container-restart" | "ui-container-health"),
        theme,
    )
    .into_any_element()
}
fn pull(key: &'static str, image: String, c: &ContainersStore, theme: &Theme) -> AnyElement {
    let model = c.model.clone();
    let button = ui::button(t(key), Secondary, Compact)
        .icon(Glyph::ArrowLineDown)
        .on_click(move |_, _, _| model.present(Some(ContainerSheet::Pull), image.clone()));
    match key {
        "ui-container-new-version" => button.help(t("ui-tip-image-update")),
        _ => button,
    }
    .build(theme)
    .into_any_element()
}
impl Inspector {
    fn container(&self, item: &ContainerRow, shown: &Shown, c: &ContainersStore, theme: &Theme) -> Div {
        let m = &theme.metrics;
        let details = shown.details.as_ref().filter(|d| d.id == item.id);
        let mut bar = div().flex().flex_wrap().gap(px(m.spacing[1])).p(px(m.spacing[2]));
        if let Some(port) = details.and_then(|d| d.forward.as_ref()) {
            let connection = c.snapshot.connection.clone();
            let (name, host_ip, host_port) = (item.name.clone(), port.host_ip.clone(), port.host_port.clone());
            bar = bar.child(
                ui::button(format!("{} {}", t("ui-container-forward"), port.host_port), Secondary, Compact)
                    .icon(Glyph::ArrowsLeftRight)
                    .help(t("ui-tip-container-forward"))
                    .on_click(move |_, w, cx| {
                        crate::forwards::open_sheet(w, cx, |model| {
                            model.begin_from_container(connection.clone(), name.clone(), host_ip.clone(), host_port.clone())
                        })
                    })
                    .build(theme),
            )
        }
        let meter = |title: &str, value: &str, share: Option<f64>| {
            let share = share.map(|n| (n * 1000.) as u16);
            crate::monitor::usage(title, value, share, MonitorLevel::Normal, false, theme)
        };
        let resources = div()
            .debug_selector(|| "container-meters".into())
            .child(meter("CPU", &item.cpu, item.cpu_share))
            .child(meter(&t("ui-container-memory"), &item.memory_usage, item.memory_share));
        let limit = &item.memory_limit;
        let meta = (!limit.is_empty()).then(|| format!("{} {limit}", t("ui-container-limit")));
        let mut body = div()
            .child(line("ui-container-image", &item.image, theme))
            .child(line("ID", &item.short_id, theme));
        if let Some(d) = details {
            body = body
                .child(line("ui-container-image-created", &d.image_created, theme))
                .child(line("ui-container-command", &d.command, theme))
                .child(line("ui-container-ports", &d.ports, theme))
                .child(line("ui-container-restart", &d.restart, theme))
                .child(ui::tooltip(
                    "health-tip",
                    t("ui-tip-health"),
                    line("ui-container-health", &d.health, theme),
                    theme,
                ))
                .child(line("ui-container-restarts", &d.restart_count.to_string(), theme));
            let mut networks = d.networks.iter().collect::<Vec<_>>();
            networks.sort();
            for (name, ip) in networks {
                body = body.child(
                    div()
                        .id(name.clone())
                        .child(line("ui-monitor-network", name, theme))
                        .child(line("ui-container-ip", ip, theme)),
                )
            }
        } else if !shown.message.is_empty() {
            body = body.child(div().child(shown.message.clone()))
        }
        let history = div()
            .when(shown.activity.is_empty(), |e| e.child("—"))
            .children(shown.activity.iter().enumerate().map(|(i, event)| {
                let when = display_date((event.at / 1000) as i64, DateStyle::Collected, None);
                let (date, time) = when.split_once(' ').unwrap_or((&when, ""));
                let row = div()
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[2]))
                    .h(px(m.h28))
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextSecondary))
                    .child(date.to_owned())
                    .when(!event.success, |e| e.child(icon(Glyph::Warning, px(m.icon_small), theme.color(StatusWarn))))
                    .child(
                        div()
                            .text_size(px(m.body))
                            .font_weight(ui::SEMIBOLD)
                            .text_color(theme.color(Text))
                            .flex_1()
                            .truncate()
                            .child(event.action.clone()),
                    )
                    .child(time.to_owned());
                ui::tooltip(("activity", i), event.target.clone(), row, theme)
            }));
        div()
            .child(bar.child(pull("ui-container-update", item.image.clone(), c, theme)))
            .child(self.group("ui-container-resources", meta, resources).flush())
            .child(self.group("ui-container-details", None, body))
            .when_some(details, |e, d| {
                e.child(self.group("ui-container-mounts", Some(d.mounts.len().to_string()), mounts(&d.mounts, theme)))
            })
            .child(self.group("ui-panel-activity", Some(shown.activity.len().to_string()), history))
    }
    fn attached(&self, key: &'static str, mut links: Vec<(&String, &str)>, c: &ContainersStore, theme: &Theme) -> ui::DetailSection {
        links.sort();
        links.dedup();
        let m = &theme.metrics;
        self.group(
            key,
            Some(links.len().to_string()),
            div()
                .when(links.is_empty(), |e| e.child(t("ui-container-no-users")))
                .children(links.into_iter().map(|(name, meta)| {
                    let item = c.containers.iter().find(|(_, r)| matches!(r,ResourceRow::Container(v) if &v.name==name));
                    let id = item.map(|r| r.0.clone());
                    let running = matches!(item, Some((_, ResourceRow::Container(v))) if v.running);
                    let meta = if c.snapshot.tab == Tab::Images && item.is_some() {
                        t(if running { "ui-forwards-scope-running" } else { "ui-forwards-scope-stopped" })
                    } else {
                        meta.to_owned()
                    };
                    let conn = c.snapshot.connection.clone();
                    let model = c.model.clone();
                    ui::control(name.clone(), name.clone(), theme)
                        .w_full()
                        .h(px(theme.metrics.h28))
                        .disabled(id.is_none())
                        .gap(px(m.spacing[1]))
                        .child(ui::status_dot("status", if running { ui::Status::Ok } else { ui::Status::Offline }, theme))
                        .child(div().flex_1().truncate().child(name.clone()))
                        .child(
                            div()
                                .text_size(px(m.caption))
                                .text_color(theme.color(TextTertiary))
                                .max_w(px(m.dock_min))
                                .truncate()
                                .text_ellipsis_middle()
                                .child(meta),
                        )
                        .on_click(move |_, _, _| {
                            if let Some(id) = &id {
                                model.show(conn.clone(), id.clone())
                            }
                        })
                })),
        )
    }
}
fn notice(reason: &str, theme: &Theme) -> Div {
    div()
        .text_size(px(theme.metrics.caption))
        .text_color(theme.color(TextSecondary))
        .child(reason.to_owned())
}
impl Render for Inspector {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.0.read(cx);
        let c = s.features.containers.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        if let Some((id, row)) = c.snapshot.row_selection.clone().zip(c.selected().cloned()) {
            self.1 = Some(Shown {
                id,
                row,
                details: c.snapshot.details.clone(),
                activity: c.snapshot.activity.clone(),
                message: c.snapshot.message.clone(),
                users: c.image_users.clone(),
            })
        }
        let Some(shown) = &self.1 else { return div() };
        let (id, row) = (&shown.id, &shown.row);
        let details = |content| self.group("ui-container-details", None, content);
        let reason = |text: &String| notice(text, theme).px(px(m.spacing[3])).py(px(m.spacing[2]));
        let (name, glyph, body) = match row {
            ResourceRow::Container(v) => (v.name.clone(), None, self.container(v, shown, c, theme)),
            ResourceRow::Image(i) => {
                let v = &i.image;
                let (name, image) = (i.name.clone(), i.reference.clone());
                let model = c.model.clone();
                let actions = div()
                    .flex()
                    .flex_wrap()
                    .gap(px(m.spacing[1]))
                    .child(
                        ui::button(t("ui-container-run-image"), Secondary, Compact)
                            .icon(Glyph::Plus)
                            .id("container-image-create")
                            .on_click(move |_, _, _| model.present(Some(ContainerSheet::Run), image.clone()))
                            .build(theme),
                    )
                    .when(!v.dangling, |e| e.child(pull("ui-container-new-version", name.clone(), c, theme)));
                let body = div()
                    .child(
                        div()
                            .p(px(m.spacing[2]))
                            .child(actions)
                            .when_some(i.disabled_reason.as_ref(), |e, r| e.child(notice(r, theme).mt(px(m.spacing[1])))),
                    )
                    .child(details(
                        div()
                            .child(line("ID", &format!("sha256:{}", i.short_id), theme))
                            .child(line("ui-container-size", &i.size, theme))
                            .child(line("ui-container-created", &v.created_at, theme))
                            .child(line("ui-container-architecture", &v.architecture, theme))
                            .child(line("ui-container-layers", &v.layers.map(|n| n.to_string()).unwrap_or_default(), theme))
                            .child(line("ui-container-default-command", &v.command, theme))
                            .child(line("ui-container-workdir", &v.workdir, theme)),
                    ))
                    .child(self.attached("ui-container-users", shown.users.iter().map(|n| (n, "")).collect(), c, theme));
                (name, Some(Glyph::Cube), body)
            }
            ResourceRow::Volume(r) => {
                let v = &r.volume;
                (
                    v.name.clone(),
                    Some(Glyph::Folder),
                    div()
                        .when_some(r.disabled_reason.as_ref(), |e, r| e.child(reason(r)))
                        .child(details(
                            div()
                                .child(line("ui-container-driver", &v.driver, theme))
                                .child(line("ui-container-size", &r.size, theme))
                                .child(line("ui-container-created", &v.created_at, theme))
                                .child(line("ui-container-location", &v.mountpoint, theme))
                                .when_some(v.project.as_ref(), |e, p| e.child(line("ui-container-project", p, theme))),
                        ))
                        .child(self.attached("ui-container-mounted", r.mounts.iter().map(|(k, v)| (k, v.as_str())).collect(), c, theme)),
                )
            }
            ResourceRow::Network(r) => {
                let v = &r.network;
                (
                    v.name.clone(),
                    Some(Glyph::Network),
                    div()
                        .when_some(r.disabled_reason.as_ref(), |e, r| e.child(reason(r)))
                        .child(details(
                            div()
                                .child(line("ui-container-driver", &v.driver, theme))
                                .child(line("ui-container-subnet", &v.subnet, theme))
                                .child(line("ui-container-gateway", &v.gateway, theme))
                                .child(line("ui-container-scope", &v.scope, theme))
                                .when_some(v.project.as_ref(), |e, p| e.child(line("ui-container-project", p, theme)))
                                .child(line("ID", &r.short_id, theme)),
                        ))
                        .child(self.attached("ui-container-attached", r.addresses.iter().map(|(k, v)| (k, v.as_str())).collect(), c, theme)),
                )
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                ui::panel_header(theme)
                    .h(px(m.h44))
                    .pr(px(m.h32))
                    .when_some(glyph, |e, g| e.child(icon(g, px(m.icon), theme.color(Icon))))
                    .map(|e| match row {
                        ResourceRow::Container(v) => e.child(ui::status_dot(
                            "container-status",
                            if v.running { ui::Status::Ok } else { ui::Status::Offline },
                            theme,
                        )),
                        _ => e,
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(glyph.is_some(), |e| e.text_ellipsis_middle().font_family(theme.terminal_family.clone()))
                            .when(glyph.is_none(), |e| e.font_weight(ui::SEMIBOLD).text_size(px(m.title)))
                            .child(name),
                    )
                    .child(table::controls(c, id, row, true, theme)),
            )
            .child(
                ui::scroll(
                    "container-details",
                    div().debug_selector(|| "container-details".into()).flex_1().min_h_0(),
                    ui::ScrollAxis::Vertical,
                )
                .edge_fade(Panel, theme)
                .bg(theme.color(Panel))
                .child(body),
            )
    }
}
