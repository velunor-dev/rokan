//! Mirrors SiteStats.swift and ManageSites.swift. Buckets use host-local labels,
//! request timestamps use the desktop clock. Format only on report or tab changes.
use super::*;
use gpui_kit::SharedString;
use rokan_app::format::{count, file_bytes};
use rokan_app::manage::{fraction, stats_share};
use ui::{ButtonKind, Choice, ControlSize, chart};
const RANGES: [(StatsRange, &str); 4] = [
    (StatsRange::Today, "ui-stats-today"),
    (StatsRange::Yesterday, "ui-stats-yesterday"),
    (StatsRange::Last7, "ui-stats-last7"),
    (StatsRange::Last30, "ui-stats-last30"),
];
const TABS: [(StatsDetail, &str); 8] = [
    (StatsDetail::Paths, "ui-stats-paths"),
    (StatsDetail::Referrers, "ui-stats-referrers"),
    (StatsDetail::Ips, "ui-stats-visitor-ips"),
    (StatsDetail::Countries, "ui-stats-countries"),
    (StatsDetail::Clients, "ui-stats-clients"),
    (StatsDetail::Statuses, "ui-stats-statuses"),
    (StatsDetail::Errors, "ui-stats-errors"),
    (StatsDetail::Slow, "ui-stats-slow"),
];
fn help(metric: StatsMetric) -> Option<&'static str> {
    match metric {
        StatsMetric::Pv => Some("ui-tip-stat-pv"),
        StatsMetric::Uv => Some("ui-tip-stat-uv"),
        StatsMetric::Ips => Some("ui-tip-stat-ips"),
        _ => None,
    }
}
fn explained(metric: StatsMetric, content: impl IntoElement, theme: &Theme) -> gpui_kit::AnyElement {
    match help(metric) {
        Some(help) => ui::tooltip(help, t(help), content, theme).flex().flex_1().min_w_0().into_any_element(),
        None => content.into_any_element(),
    }
}
struct Trend {
    series: chart::Series,
    top: f64,
    ticks: [SharedString; 2],
    labels: Vec<SharedString>,
}
fn short(label: &str) -> &str {
    label.get(label.len().saturating_sub(5)..).unwrap_or(label)
}
impl Trend {
    fn new(report: &SiteStats, view: &StatsMetricView) -> Self {
        Self {
            series: chart::Series {
                points: view.values.iter().enumerate().map(|(i, v)| (i as i64, Some(*v), false)).collect(),
                color: ChartBlue,
                dashed: false,
                rise: None,
            },
            top: view.ceiling,
            ticks: [&view.ticks[0], &view.ticks[1]].map(|text| text.clone().into()),
            labels: report.series.iter().map(|p| short(&p.label).to_string().into()).collect(),
        }
    }
}
pub(super) struct ErrorRow {
    time: SharedString,
    ip: SharedString,
    method: SharedString,
    path: SharedString,
    status: SharedString,
    server: bool,
    ua: SharedString,
}
#[derive(Default)]
pub struct State {
    pub(super) pane: StatsPane,
    pub(super) index: Option<usize>,
    pub(super) report: Option<SiteStats>,
    pub(super) errors: Option<Vec<ErrorRow>>,
    metric: usize,
    metrics: Vec<StatsMetricView>,
    trend: Option<Trend>,
    rows: Vec<DetailRow>,
    pub(super) editing: bool,
}
impl State {
    fn plot(&mut self) {
        self.trend = self.report.as_ref().map(|r| Trend::new(r, &self.metrics[self.metric]))
    }
    pub(super) fn clear(&mut self) {
        *self = Self::default()
    }
    pub(super) fn sync(&mut self, model: &ManageModel, _: &ManageSnapshot, n: &ManageSnapshot, _: &mut Context<ManageStore>) -> bool {
        if n.section != ManageSection::Sites {
            return false;
        }
        let pane = model.stats_state();
        let report = self.pane.report_version != pane.report_version;
        let errors = self.pane.errors_version != pane.errors_version;
        let data = report.then(|| model.current_report());
        let recent = errors.then(|| model.current_errors());
        if model.state().stats_version != n.stats_version {
            return false;
        }
        if let Some(data) = data {
            self.report = data;
            self.metrics = self.report.as_ref().map(|r| stats_metrics(&r.totals, &r.series)).unwrap_or_default();
            self.plot()
        }
        if let Some(recent) = recent {
            self.errors = recent.map(|rows| {
                rows.into_iter()
                    .map(|r| ErrorRow {
                        time: manage_time((r.at_ms / 1000).max(0) as u64, true).into(),
                        ip: r.ip.into(),
                        method: r.method.into(),
                        path: r.path.into(),
                        status: r.status.to_string().into(),
                        server: r.status >= 500,
                        ua: r.ua.into(),
                    })
                    .collect()
            });
        }
        if report || pane.detail != self.pane.detail {
            self.rows = self.report.as_ref().map(|r| detail_rows(r, pane.detail)).unwrap_or_default()
        }
        self.editing &= pane.editing;
        self.pane = pane;
        true
    }
}
impl ManageStore {
    pub(super) fn show_stats(&mut self, index: Option<usize>, range: StatsRange, cx: &mut Context<Self>) {
        let row = index.and_then(|i| self.sites.view.as_ref()?.sites.get(i)).cloned();
        self.started(self.model.show_stats(row, range), cx)
    }
    pub(super) fn stats_detail(&mut self, detail: StatsDetail, cx: &mut Context<Self>) {
        self.started(self.model.show_stats_detail(detail), cx)
    }
    pub(super) fn stats_row(&self) -> Option<usize> {
        let row = self.stats.pane.row.as_ref()?;
        self.sites.view.as_ref()?.sites.iter().position(|r| r.file == row.file && r.line == row.line)
    }
    fn settings(&mut self, cx: &mut Context<Self>) {
        let work = self.model.open_stats_settings();
        self.after(async move { work.wait().await }, cx, |m, _, _| {
            let pane = m.model.stats_state();
            m.stats.editing = pane.editing && m.issue().is_none();
            m.stats.pane.retention = pane.retention;
            m.stats.pane.save_error = pane.save_error;
        })
    }
}
pub(super) fn toolbar(root: &Entity<Store>, w: &Window, cx: &App) -> common::ManageToolbar {
    let store = &root.read(cx).features.manage;
    let theme = root.read(cx).theme();
    let m = store.read(cx);
    let met = &theme.metrics;
    let width = sheet::root(w, cx)
        .and_then(|shell| shell.read(cx).dock().map(|d| d.read(cx).center_width(w, cx)))
        .unwrap_or_default();
    let owner = store.clone();
    let ranges = RANGES.map(|(_, key)| Choice::new(t(key))).into();
    let active = m.stats.pane.range as usize;
    let change = move |i: &usize, _: &mut Window, cx: &mut App| owner.update(cx, |m, cx| m.show_stats(m.stats.index, RANGES[*i].0, cx));
    let range = if width < met.h56 * 12. {
        ui::dropdown(t("ui-panel-filter"), ranges, active, theme, change).into_any_element()
    } else {
        ui::seg_control("stats-range", ranges, active, ControlSize::Compact, theme, change).into_any_element()
    };
    let site = sites::stats_picker(store, root, cx);
    let owner = store.clone();
    let settings = ui::MenuItem::new(t("ui-stats-settings"), Glyph::Gear, move |_, cx| owner.update(cx, |m, cx| m.settings(cx)));
    let more = ui::menu(vec![settings]).build(
        "stats-menu",
        ui::icon_button(t("ui-more"), Glyph::DotsThree, ui::IconButtonSize::Inline)
            .id("stats-more")
            .look(ui::IconLook::Bare)
            .boxed(false)
            .trigger(theme),
        theme,
    );
    let actions = div()
        .flex()
        .items_center()
        .gap(px(met.spacing[2]))
        .child(range)
        .child(div().w(px(met.h56 * 3.)).flex_none().child(site))
        .child(more);
    common::ManageToolbar {
        filters: None,
        actions: Some(actions.into_any_element()),
    }
}
pub(super) fn page(store: &Entity<ManageStore>, width: f32, root: &Entity<Store>, cx: &App) -> AnyElement {
    let theme = root.read(cx).theme();
    let m = store.read(cx);
    let s = &m.stats;
    let p = &s.pane;
    let met = &theme.metrics;
    let mut body = div().size_full().flex().flex_col().text_color(theme.color(Text)).text_size(px(met.body));
    let empty = |title: String, note: Option<String>, glyph| sites::empty(title, note.map(|text| (text, met.h48 * 5.)), glyph, theme);
    if let Some(f) = &p.failure {
        body = body.child(empty(
            t("ui-stats-unavailable"),
            Some(f.detail.clone().unwrap_or_else(|| f.message.clone())),
            Glyph::Warning,
        ));
    } else if p.row.as_ref().is_some_and(|r| r.name.is_none()) {
        body = body.child(empty(t("ui-stats-manual"), Some(t("ui-stats-manual-note")), Glyph::Globe))
    } else if !m.sites.has_managed() {
        let absent = m.sites.view.as_ref().is_some_and(|v| matches!(v.state, SitesState::Absent { .. }));
        let mut blank = empty(
            t(if absent { "ui-site-absent" } else { "ui-stats-no-sites" }),
            Some(t("ui-stats-no-sites-note")),
            Glyph::Globe,
        );
        if m.sites.permissions().form {
            blank = blank.child(sites::create_button(store, theme, cx))
        }
        body = body.child(blank)
    } else if let Some(report) = &s.report {
        if p.disabled {
            let owner = store.clone();
            let mut b = ui::panel_banner(t("ui-stats-disabled"), theme);
            if report.totals.requests > 0 {
                b = b.detail(t("ui-stats-disabled-note"))
            }
            if m.can_edit() {
                b = b.button("stats-edit", t("ui-issue-site-edit"), move |_, w, cx| {
                    let m = owner.read(cx);
                    let Some(row) = m.stats.pane.row.clone() else { return };
                    let work = m.model.select_site(&row);
                    let store = owner.clone();
                    w.spawn(cx, async move |cx| {
                        work.wait().await;
                        let _ = cx.update(|w, cx| {
                            store.update(cx, |m, cx| m.update(cx));
                            let m = store.read(cx);
                            let detail = m.sites.pane.detail.as_ref().map(|d| &d.settings.name);
                            if m.stats.pane.visible && m.stats.pane.row.as_ref() == Some(&row) && detail == row.name.as_ref() {
                                sites::edit(&store, false, w, cx)
                            }
                        });
                    })
                    .detach()
                })
            }
            body = body.child(b)
        }
        if report.dropped > 0 {
            body = body.child(ui::panel_banner(tf("ui-stats-dropped", &[("count", Arg::Str(count(report.dropped)))]), theme))
        }
        if report.totals.requests == 0 {
            body = body.child(empty(t("ui-stats-empty"), (!p.disabled).then(|| t("ui-stats-empty-note")), Glyph::ListBullets))
        } else {
            body = body.child(dashboard(store, s, report, width, root, cx))
        }
    } else {
        body = body.child(ui::spinner(theme))
    }
    body.into_any_element()
}
fn dashboard(store: &Entity<ManageStore>, s: &State, r: &SiteStats, width: f32, root: &Entity<Store>, cx: &App) -> AnyElement {
    let theme = root.read(cx).theme();
    let met = &theme.metrics;
    let gap = met.spacing[3];
    let errors = s.pane.detail == StatsDetail::Errors;
    let dates = if r.hourly {
        short(&r.from).to_owned()
    } else {
        tf(
            "ui-stats-dates",
            &[("from", Arg::Str(short(&r.from).into())), ("to", Arg::Str(short(&r.to).into()))],
        )
    };
    let interval = t(if r.hourly { "ui-stats-hourly" } else { "ui-stats-daily" });
    let mut note = if errors { t("ui-stats-recent") } else { t("ui-stats-host") };
    if !errors && r.hourly {
        note.push_str(" · ");
        note.push_str(&interval)
    }
    let mut summary = div().flex().flex_col().px(px(gap)).child(
        div()
            .py(px(met.spacing[1]))
            .text_size(px(met.caption))
            .text_color(theme.color(TextTertiary))
            .child(format!("{dates} · {note}")),
    );
    let mut metrics = div()
        .rounded(px(met.radius_panel))
        .overflow_hidden()
        .border_1()
        .border_color(theme.color(Hairline))
        .bg(theme.color(Hairline))
        .flex()
        .flex_col()
        .gap(px(met.separator));
    let columns = if width < met.h56 * 12. { 3 } else { 6 };
    let views: Vec<_> = s.metrics.iter().enumerate().collect();
    for row in views.chunks(columns) {
        let mut line = div().flex().gap(px(met.separator));
        for &(metric, view) in row {
            let (title, value) = (view.title.clone(), view.total.clone());
            let selected = metric == s.metric;
            let owner = store.clone();
            let button = ui::control(("stats-metric", metric), format!("{title} {value}"), theme)
                .aria_selected(selected)
                .flex_1()
                .min_w_0()
                .h(px(met.h32 * 2.))
                .justify_start()
                .px(px(met.spacing[2]))
                .bg(theme.color(Panel))
                .when(selected, |e| e.border_b(px(met.accent_line)).border_color(theme.color(TextEmphasis)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(met.spacing[0]))
                        .child(div().text_size(px(met.caption)).text_color(theme.color(TextSecondary)).child(title))
                        .child(
                            div()
                                .text_size(px(met.dialog_title))
                                .font_weight(ui::SEMIBOLD)
                                .text_color(theme.color(TextEmphasis))
                                .truncate()
                                .child(value),
                        ),
                )
                .on_click(move |_, _, cx| {
                    owner.update(cx, |m, cx| {
                        if m.stats.metric != metric {
                            m.stats.metric = metric;
                            m.stats.plot();
                            cx.notify()
                        }
                        if m.stats.pane.detail == StatsDetail::Errors {
                            m.stats_detail(StatsDetail::Paths, cx)
                        }
                    })
                });
            line = line.child(explained(view.metric, button, theme))
        }
        metrics = metrics.child(line)
    }
    summary = summary.child(metrics);
    if !errors && let Some(trend) = &s.trend {
        let StatsMetricView { metric, title, total, .. } = &s.metrics[s.metric];
        let range = t(RANGES.iter().find(|(range, _)| *range == s.pane.range).unwrap().1);
        let last = trend.labels.len().saturating_sub(1);
        let steps = last.min((width / met.h56) as usize).max(1);
        let chart = chart::line(std::slice::from_ref(&trend.series), (0, last as i64), trend.top, theme);
        let top = met.spacing[3];
        let plot = met.chart_height - top - 2. * met.scale;
        let grid = gpui_kit::Hsla {
            a: 0.06,
            ..theme.color(Hairline)
        };
        summary = summary
            .child(
                div()
                    .mt(px(met.spacing[2]))
                    .flex()
                    .items_center()
                    .gap(px(met.spacing[1]))
                    .child(div().font_weight(ui::SEMIBOLD).child(explained(*metric, title.clone(), theme)))
                    .child(
                        div()
                            .text_color(theme.color(TextTertiary))
                            .text_size(px(met.caption))
                            .child(format!("{range} · {interval}")),
                    ),
            )
            .child(
                div()
                    .id("stats-chart")
                    .debug_selector(|| "stats-chart".into())
                    .aria_label(format!("{title} {total}"))
                    .mt(px(met.spacing[0]))
                    .relative()
                    .h(px(met.chart_height))
                    .children((0..=2).map(|i| div().absolute().top(px(top + plot * 0.5 * i as f32)).w_full().h(px(met.separator)).bg(grid)))
                    .child(div().absolute().top(px(top)).w_full().h(px(plot)).child(chart))
                    .children(trend.ticks.iter().enumerate().map(|(i, tick)| {
                        div()
                            .absolute()
                            .left(px(gap))
                            .top(px(plot * 0.5 * i as f32))
                            .text_color(theme.color(TextTertiary))
                            .text_size(px(met.count))
                            .line_height(px(met.caption))
                            .child(tick.clone())
                    })),
            )
            .when(last > 0, |e| {
                e.child(
                    div()
                        .flex()
                        .justify_between()
                        .mt(px(met.spacing[0]))
                        .text_color(theme.color(TextTertiary))
                        .text_size(px(met.caption))
                        .children((0..=steps).map(|i| trend.labels[i * last / steps].clone())),
                )
            })
    }
    let tabs = base::Tabs::new("stats-details")
        .flex()
        .gap(px(gap))
        .children(TABS.into_iter().enumerate().map(|(i, (detail, key))| {
            let owner = store.clone();
            let mut choice = Choice::new(t(key));
            if detail == StatsDetail::Slow {
                choice = choice.help(t("ui-tip-stat-slow"))
            }
            ui::panel_tab(key, choice, detail == s.pane.detail, theme)
                .set_position(i + 1, TABS.len())
                .on_click(move |_, _, cx| owner.update(cx, |m, cx| m.stats_detail(detail, cx)))
        }));
    let dashboard = div()
        .flex_1()
        .min_h_0()
        .child(summary)
        .child(
            ui::scroll("stats-tabs", div().pt(px(met.spacing[1])), ui::ScrollAxis::Horizontal)
                .bare()
                .px(px(gap))
                .border_b(px(met.separator))
                .border_color(theme.color(Hairline))
                .child(tabs),
        )
        .child(details(store, root, s, r, theme));
    if errors {
        dashboard.id("stats-dashboard").flex().flex_col().into_any_element()
    } else {
        ui::scroll("stats-dashboard", dashboard, ui::ScrollAxis::Vertical).into_any_element()
    }
}
enum DetailRow {
    Header(&'static str, &'static str),
    Group(&'static str),
    Empty,
    Value {
        title: SharedString,
        count: SharedString,
        extra: SharedString,
        ratio: f32,
        mono: bool,
        muted: bool,
        warn: bool,
    },
}
fn detail_rows(report: &SiteStats, detail: StatsDetail) -> Vec<DetailRow> {
    use DetailRow::*;
    use StatsDetail::*;
    let mut rows = vec![];
    let mut table = |items: &[StatsRow], group: Option<&'static str>| {
        if let Some(key) = group {
            rows.push(Group(key))
        }
        let bytes = matches!(detail, Paths | Ips);
        let share = detail == Statuses;
        rows.push(Header(
            "ui-stats-requests",
            if bytes {
                "ui-stats-bytes"
            } else if share {
                "ui-stats-share"
            } else {
                ""
            },
        ));
        let Some(top) = items.iter().map(|r| r.count).max() else {
            rows.push(Empty);
            return;
        };
        for item in items {
            let title = match &item.key {
                StatsKey::Value { text } => text.clone(),
                StatsKey::Direct => t("ui-stats-direct"),
                StatsKey::Other => t("ui-stats-other"),
            };
            let extra = if bytes {
                file_bytes(item.bytes)
            } else if share {
                stats_share(item.count, report.totals.requests)
            } else {
                "—".into()
            };
            rows.push(Value {
                title: title.into(),
                count: count(item.count).into(),
                extra: extra.into(),
                ratio: fraction(item.count, top) as f32,
                mono: matches!(detail, Paths | Ips | Referrers) && matches!(item.key, StatsKey::Value { .. }),
                muted: item.key == StatsKey::Other,
                warn: group == Some("ui-stats-spider"),
            });
        }
    };
    match detail {
        Paths => table(&report.paths, None),
        Referrers => table(&report.referrers, None),
        Ips => table(&report.ips, None),
        Statuses => table(&report.statuses, None),
        Clients => {
            table(&report.clients, Some("ui-stats-client"));
            table(&report.spiders, Some("ui-stats-spider"))
        }
        Countries => {
            rows.push(Header("ui-stats-uv", "ui-stats-share"));
            let top = report.countries.first().map_or(0, |r| r.visitors);
            if report.countries.is_empty() {
                rows.push(Empty)
            }
            for r in &report.countries {
                let name = r.code.as_ref().map(|code| crate::os::region_name(code).unwrap_or_else(|| code.clone()));
                rows.push(Value {
                    muted: name.is_none(),
                    title: name.unwrap_or_else(|| t("ui-stats-country-unknown")).into(),
                    count: count(r.visitors).into(),
                    extra: stats_share(r.visitors, report.totals.uv).into(),
                    ratio: fraction(r.visitors, top) as f32,
                    mono: false,
                    warn: false,
                })
            }
        }
        Slow => {
            rows.push(Header("ui-stats-count", "ui-stats-average"));
            let top = report.slow.iter().map(|r| r.count).max().unwrap_or(0);
            if report.slow.is_empty() {
                rows.push(Empty)
            }
            for r in &report.slow {
                rows.push(Value {
                    title: r.path.clone().into(),
                    count: count(r.count).into(),
                    extra: tf("ui-stats-duration", &[("time", Arg::Str(count(r.avg_ms.into())))]).into(),
                    ratio: fraction(r.count, top) as f32,
                    mono: true,
                    muted: false,
                    warn: true,
                })
            }
        }
        Errors => {}
    }
    rows
}
fn error_line(r: Option<&ErrorRow>, i: usize, theme: &Theme) -> Div {
    let met = &theme.metrics;
    let mut text = div().truncate().text_ellipsis_middle();
    if r.is_some() {
        text = text.font_family(theme.terminal_family.clone())
    }
    let path = r.map_or_else(|| t("ui-files-path").into(), |v| v.path.clone());
    ui::panel_table_row(r.is_none(), false, theme)
        .child(
            div()
                .w(px(met.h44 * 3.))
                .child(r.map_or_else(|| SharedString::from(t("ui-manage-time")), |v| v.time.clone())),
        )
        .child(
            div()
                .w(px(met.h56 * 3.))
                .truncate()
                .text_ellipsis_middle()
                .when(r.is_some(), |e| e.font_family(theme.terminal_family.clone()))
                .child(r.map_or_else(|| t("ui-stats-ips").into(), |v| v.ip.clone())),
        )
        .child(
            div()
                .w(px(met.h32 * 2.))
                .child(r.map_or_else(|| t("ui-stats-method").into(), |v| v.method.clone())),
        )
        .child(ui::tooltip(("error-path", i), path.clone(), text.child(path), theme).flex_1().min_w_0())
        .child(
            div()
                .w(px(met.h44 * 2.))
                .text_right()
                .flex_none()
                .truncate()
                .text_color(theme.color(r.map_or(TextTertiary, |v| if v.server { TextAlert } else { StatusWarn })))
                .child(r.map_or_else(|| t("ui-stats-statuses").into(), |v| v.status.clone())),
        )
}
fn details(store: &Entity<ManageStore>, root: &Entity<Store>, s: &State, report: &SiteStats, theme: &Theme) -> Div {
    let met = &theme.metrics;
    let col = || div().w(px(met.h44 * 2.)).font_features(ui::numeric()).text_right().flex_none().truncate();
    let mut body = div().flex().flex_col().text_color(theme.color(TextSecondary));
    let empty = || {
        div()
            .p(px(met.spacing[3]))
            .text_center()
            .text_color(theme.color(TextTertiary))
            .child(t("ui-stats-no-rows"))
    };
    if s.pane.detail == StatsDetail::Errors {
        let Some(rows) = &s.errors else { return body.child(ui::spinner(theme)) };
        body = body.flex_1().min_h_0().child(error_line(None, rows.len(), theme));
        if rows.is_empty() {
            return body.child(empty());
        }
        let owner = store.clone();
        let root = root.clone();
        return body.child(
            ui::uniform_list("stats-errors", rows.len(), move |range, _, cx| {
                let theme = root.read(cx).theme();
                let rows = owner.read(cx).stats.errors.as_ref().unwrap();
                range
                    .map(|i| {
                        let row = &rows[i];
                        ui::tooltip(("error-ua", i), row.ua.clone(), error_line(Some(row), i, theme), theme).w_full()
                    })
                    .collect()
            })
            .size_full(),
        );
    }
    let countries = s.pane.detail == StatsDetail::Countries;
    if countries {
        body = match report.geo {
            GeoState::Pending => body.child(ui::panel_banner(t("ui-stats-geo-pending"), theme)),
            GeoState::Failed => body.child(ui::panel_banner(t("ui-stats-geo-failed"), theme).alert()),
            _ => body,
        };
    }
    let row = || div().flex().px(px(met.spacing[3])).items_center().gap(px(met.spacing[1]));
    for (i, r) in s.rows.iter().enumerate() {
        use DetailRow::*;
        body = match r {
            Group(key) => body.child(row().h(px(met.h32)).font_weight(ui::SEMIBOLD).child(t(key))),
            Empty => body.child(empty()),
            Header(first, second) => body.child(
                row()
                    .h(px(met.h24))
                    .text_color(theme.color(TextTertiary))
                    .text_size(px(met.caption))
                    .child(div().flex_1())
                    .child(col().child(t(first)))
                    .child(col().child(if second.is_empty() { String::new() } else { t(second) })),
            ),
            Value {
                title,
                count,
                extra,
                ratio,
                mono,
                muted,
                warn,
            } => {
                let ink = theme.color(if *warn { StatusWarn } else { ChartBlue });
                body.child(
                    row()
                        .h(px(met.h24 + met.spacing[0]))
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_w_0()
                                .h(px(met.h24))
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .h_full()
                                        .w(gpui_kit::relative(*ratio))
                                        .rounded(px(met.radius_bar))
                                        .bg(gpui_kit::Hsla { a: 0.1, ..ink }),
                                )
                                .child(
                                    ui::tooltip(
                                        ("stat", i),
                                        title.clone(),
                                        div()
                                            .truncate()
                                            .text_ellipsis_middle()
                                            .when(*mono, |e| e.font_family(theme.terminal_family.clone()))
                                            .text_color(theme.color(if *muted { TextTertiary } else { Text }))
                                            .child(title.clone()),
                                        theme,
                                    )
                                    .min_w_0(),
                                ),
                        )
                        .child(col().child(count.clone()))
                        .child(col().child(extra.clone())),
                )
            }
        }
    }
    if countries {
        let label = t("ui-stats-geo-credit");
        let credit = ui::control("stats-credit", label.clone(), theme)
            .h(px(met.h24))
            .text_size(px(met.caption))
            .text_color(theme.link)
            .child(label)
            .on_click(|_, _, cx| cx.open_url("https://db-ip.com/"));
        body = body.child(div().flex().px(px(met.spacing[3])).child(credit))
    }
    body
}

pub(super) fn wanted(s: &ManageStore, out: &mut Vec<SheetKey>) {
    if s.stats.editing {
        out.push(SheetKey::StatsSettings)
    }
}
pub(super) fn build(key: &SheetKey, _: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    if !matches!(key, SheetKey::StatsSettings) {
        return None;
    }
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    let text = root.read(cx).features.manage.read(cx).stats.pane.retention.clone();
    let input = ui::input_state(t("ui-stats-retention"), "", false, w, cx);
    ui::fill_input(&input, text, w, cx);
    Some(
        cx.new(|cx| {
            cx.subscribe(&input, |_, _, _: &base::input::InputEvent, cx| cx.notify()).detach();
            Settings { root, input }
        })
        .into(),
    )
}
struct Settings {
    root: Entity<Store>,
    input: Entity<base::input::InputState>,
}
impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let r = self.root.read(cx);
        let theme = r.theme();
        let met = &theme.metrics;
        let store = r.features.manage.clone();
        let m = store.read(cx);
        let value = ui::input_value(&self.input, cx).to_string();
        let valid = check_retention(value.clone()).is_some();
        let fields = div()
            .flex()
            .flex_col()
            .gap(px(met.spacing[2]))
            .text_color(theme.color(TextSecondary))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(met.spacing[1]))
                    .child(t("ui-stats-retention"))
                    .child(div().w(px(met.h32 * 3.)).child(ui::text_input(&self.input, theme).build())),
            )
            .child(
                div()
                    .text_size(px(met.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(t("ui-stats-retention-note")),
            )
            .when_some(m.stats.pane.save_error.clone(), |e, msg| e.child(ui::panel_banner(msg, theme).alert()));
        let reply = move |yes: bool, cx: &mut App| {
            store.update(cx, |m, cx| {
                if yes && valid {
                    m.started(m.model.save_stats_settings(value.clone()), cx)
                } else if !yes {
                    m.stats.editing = false;
                    cx.notify()
                }
            })
        };
        let mut actions = div().flex().gap(px(met.spacing[1]));
        for (save, key, kind) in [(false, "ui-cancel", ButtonKind::Secondary), (true, "ui-save", ButtonKind::Primary)] {
            let action = reply.clone();
            actions = actions.child(
                ui::button(t(key), kind, ControlSize::Regular)
                    .id(key)
                    .disabled(save && (!valid || m.refused(ManageAction::Statistics)))
                    .on_click(move |_, _, cx| action(save, cx))
                    .build(theme),
            )
        }
        ui::form_dialog(t("ui-stats-settings").replace('…', ""), None, fields, actions, theme, move |yes, _, cx| {
            reply(*yes, cx)
        })
        .width(ui::FORM_COMPACT * met.scale)
    }
}
pub(super) use super::sites::shot;
pub(super) fn sample(page: ShotPage, m: &mut ManageStore, cx: &mut Context<ManageStore>) {
    use ShotPage::*;
    match page {
        ManageSiteStats => m.show_stats(None, StatsRange::Last7, cx),
        ManageSiteStatsEmpty => {
            let i = m.sites.view.as_ref().unwrap().sites.iter().position(|r| r.kind == Some(SiteType::Redirect));
            m.show_stats(i, StatsRange::Last7, cx)
        }
        ManageSiteStatsErrors => {
            m.stats.metric = StatsMetric::ErrorRate as usize;
            m.show_stats(m.sites.pane.selected.map(|i| i as usize), StatsRange::Today, cx)
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Scene;
    use super::*;
    use crate::shell::tests::shutdown;
    use futures::executor::block_on;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn statistics_bindings_clear_after_leaving_the_host(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        s.store.update(cx, |m, cx| m.show_stats(Some(1), StatsRange::Today, cx));
        s.wait(cx, |m| m.model.settled() && m.stats.report.as_ref().is_some_and(|r| r.hourly));
        s.store.update(cx, |m, cx| m.stats_detail(StatsDetail::Errors, cx));
        s.wait(cx, |m| m.model.settled() && m.stats.errors.as_ref().is_some_and(|v| !v.is_empty()));
        s.store.update(cx, |m, cx| {
            assert!(!m.snapshot.detail_shown);
            m.model.hide_stats();
            m.sync(m.model.state(), cx);
            assert!(m.snapshot.detail_shown);
            m.set_visible(false, false, cx);
            assert!(!m.stats.pane.visible && m.stats.report.is_none() && m.stats.errors.is_none() && m.stats.pane.row.is_none());
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn statistics_distinguish_manual_empty_and_disabled_sites(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        for (index, key) in [(0, "ui-stats-manual"), (3, "ui-stats-empty"), (1, "ui-stats-disabled")] {
            if index == 1 {
                let model = s.core.manage();
                model.hide_stats();
                s.store.update(cx, |m, cx| m.select_site(1, cx));
                s.wait(cx, |m| m.sites.pane.detail.is_some());
                let editor = site_editor(model.sites_pane(0).detail);
                editor.edit(SiteEdit::Stats { enabled: false });
                model.bind_site(Some(editor.clone()));
                let work = model.save_site(editor, vec![]);
                block_on(work.wait());
                assert!(model.edit_result(work).saved.is_some());
                s.store.update(cx, |m, cx| m.refresh(false, cx));
                s.wait(cx, |m| m.sites.pane.detail.as_ref().is_some_and(|d| !d.settings.stats));
            }
            s.store.update(cx, |m, cx| m.show_stats(Some(index), StatsRange::Today, cx));
            s.wait(cx, |m| m.model.settled() && m.stats.index == Some(index) && m.stats.pane.message.is_some());
            s.store.read_with(cx, |m, _| {
                assert_eq!(m.stats.index, Some(index));
                assert_eq!(m.stats.pane.message, Some(t(key)));
                if index != 0 {
                    assert!(m.stats.pane.disabled);
                }
                if index == 1 {
                    assert!(m.stats.report.as_ref().unwrap().totals.requests > 0);
                }
            });
        }
        assert_eq!(stats_message(true, false, false, false), Some(t("ui-stats-unavailable")));
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn statistics_toolbar_and_localized_regions(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        crate::shot::finish_frames(cx);
        cx.update(|w, cx| w.click("site-stats-tab", cx));
        s.wait(cx, |m| m.stats.report.is_some() && m.model.settled());
        s.store.update(cx, |m, cx| {
            m.packages.pane.include_output = Some("nginx".into());
            cx.notify();
        });
        crate::shot::finish_frames(cx);
        assert_eq!(cx.debug_bounds("stats-chart").unwrap().size.height, px(96.));
        let toolbar = cx.debug_bounds("manage-toolbar").unwrap();
        cx.update(|w, _| {
            assert!(toolbar.contains(&w.find("stats-more").bounds().center()));
            let picker = w.find(t("ui-site-tab-sites")).bounds();
            assert!(toolbar.contains(&picker.center()));
            assert_eq!(picker.size.width, px(168.));
            assert!(w.try_find("site-new").is_none());
            assert!(w.try_find("include-output").is_none());
        });
        cx.update(|w, cx| w.click("ui-stats-countries", cx));
        s.wait(cx, |m| m.stats.pane.detail == StatsDetail::Countries && m.model.settled());
        s.store.read_with(cx, |m, _| {
            let countries = &m.stats.report.as_ref().unwrap().countries;
            assert!(!countries.is_empty());
            assert_eq!(m.stats.rows.len(), countries.len() + 1);
            for (row, country) in m.stats.rows[1..].iter().zip(countries) {
                let DetailRow::Value { title, muted, .. } = row else { panic!() };
                if let Some(code) = &country.code {
                    assert!(!muted && !title.is_empty() && (title.as_ref() == code) == cfg!(target_os = "linux"));
                } else {
                    assert!(*muted);
                    assert_eq!(title.as_ref(), t("ui-stats-country-unknown"));
                }
            }
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn statistics_settings_close_after_saving(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Sites);
        s.store.update(cx, |m, cx| m.show_stats(None, StatsRange::Today, cx));
        s.wait(cx, |m| m.model.settled() && m.stats.report.is_some());
        for days in ["30", "365"] {
            s.store.update(cx, |m, cx| m.settings(cx));
            s.wait(cx, |m| m.model.settled() && m.stats.editing);
            crate::bridge::draw(cx);
            assert!(s.shell.read_with(cx, |sh, _| sh.sheet.is_some()));
            s.store.update(cx, |m, cx| {
                assert_eq!(m.stats.pane.retention, days);
                m.started(m.model.save_stats_settings("365".into()), cx)
            });
            s.wait(cx, |m| m.model.settled() && !m.stats.editing);
            crate::shot::finish_frames(cx);
            assert!(s.shell.read_with(cx, |sh, _| sh.sheet.is_none()));
        }
        shutdown(&s.root, cx)
    }

    #[gpui_kit::test]
    fn stats_shots(cx: &mut TestAppContext) {
        use ShotPage::*;
        let pages = [ManageSiteStats, ManageSiteStatsErrors, ManageSiteStatsEmpty];
        if crate::shot::check_output(&pages) {
            return;
        }
        for page in pages {
            let (s, cx) = Scene::open(cx, rokan_app::backend::mock::MockScenario::Management);
            cx.update(|w, cx| crate::shot::prepare(page, s.shell.clone(), w, cx));
            crate::shot::wait_ready(cx);
            s.store.read_with(cx, |m, _| match page {
                ManageSiteStats => assert!(!m.stats.report.as_ref().unwrap().hourly),
                ManageSiteStatsErrors => assert!(!m.stats.errors.as_ref().unwrap().is_empty()),
                _ => assert_eq!(m.stats.pane.message, Some(t("ui-stats-empty"))),
            });
            shutdown(&s.root, cx)
        }
    }
}
