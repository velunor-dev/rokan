//! Mirrors TransferDetailModel in TransferDetail.swift. Derive finish time on new samples only.
use super::*;
pub(super) fn view(owner: &Entity<TransfersStore>, store: &Entity<Store>, cx: &App) -> AnyElement {
    let theme = store.read(cx).theme();
    let tr = owner.read(cx);
    let h = &tr.header;
    let m = &theme.metrics;
    let Some(r) = h.selected.clone().and_then(|id| tr.model.row(id)) else {
        return div().into_any_element();
    };
    let down = r.direction == TransferDirection::Download;
    let clock = |at| rokan_app::format::day_time(at, true, Some(at));
    let finish = transfer_finish(r.total, r.moved, r.rate, jiff::Timestamp::now().as_second());

    let group = |key, body| ui::detail_section(store, key, t(key), None, body);
    let mut title = div()
        .flex()
        .items_center()
        .pl(px(m.spacing[2]))
        .pr(px(m.h32))
        .flex_none()
        .h(px(m.h40))
        .child(div().flex_1().truncate().text_size(px(m.title)).child(r.name.clone()));
    for &a in &r.actions {
        if a == TransferAction::CopyRemotePath {
            continue;
        }
        let (key, g) = actions::label(a);
        let (f, id) = (owner.clone(), r.id.clone());
        title = title.child(
            ui::icon_button(t(key), g, ui::IconButtonSize::Inline)
                .on_click(move |_, _, cx| actions::perform(&f, &id, a, cx))
                .build(theme),
        )
    }
    let amount = if r.size.is_empty() {
        r.transferred.clone()
    } else {
        format!("{} / {}", r.transferred, r.size)
    };
    let mut progress = div()
        .flex()
        .flex_col()
        .gap(px(m.spacing[1]))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .child(cells::progress(&r, theme))
                .child(amount),
        )
        .when(r.percent.is_some() && !r.status.is_empty(), |d| {
            d.child(div().text_color(theme.color(cells::status_color(r.tone))).child(r.status.clone()))
        })
        .when(!r.note.is_empty(), |d| d.child(r.note.clone()));
    if !r.rates.is_empty() {
        let series = ui::chart::Series {
            points: r.rates.iter().enumerate().map(|(i, n)| (i as i64, n.map(|n| n as f64), false)).collect(),
            color: TextSecondary,
            dashed: false,
            rise: None,
        };
        let top = r.rates.iter().flatten().max().copied().unwrap_or(1).max(1) as f64 * 1.2;
        let end = r.rates.len() as i64 - 1;
        let speeds = [("ui-transfers-speed-current", &r.speed), ("ui-transfers-speed-average", &r.average)]
            .into_iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(key, v)| arg(key, "speed", v.clone()))
            .collect::<Vec<_>>()
            .join(" · ");
        progress = progress
            .child(speeds)
            .child(
                div()
                    .debug_selector(|| "transfer-chart".into())
                    .h(px(m.chart_height))
                    .child(ui::chart::line(&[series], (end - 59, end), top, theme)),
            );
    }
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(m.spacing[2]))
        .px(px(m.spacing[3]))
        .py(px(m.spacing[2]))
        .text_size(px(m.caption))
        .child(group("ui-transfers-progress", progress));
    let mut rows = div().flex().flex_col().gap(px(m.spacing[1]));
    let detail = h.detail.as_ref();
    for (key, v) in [
        ("ui-forward-host", r.host.clone()),
        ("ui-transfers-remote-directory", cells::directory(&r, true).into_owned()),
        ("ui-transfers-local-directory", cells::directory(&r, false).into_owned()),
        ("ui-transfers-started", r.started.map(clock).unwrap_or_default()),
        ("ui-transfers-finish", finish.map(clock).unwrap_or_default()),
        (
            "ui-transfers-files",
            detail.filter(|d| r.folder && d.files > 0).map(|d| d.files.to_string()).unwrap_or_default(),
        ),
        ("ui-transfers-protocol", t("ui-transfers-protocol-sftp")),
        ("ui-transfers-connection", t("ui-transfers-reuse")),
        ("ui-transfers-rate", transfer_rate_text(h.rate)),
        ("ui-transfers-resume", t("ui-transfers-resume-supported")),
        (
            "ui-transfers-check",
            t(if detail.is_some_and(|d| d.verified) {
                "ui-transfers-check-sha256"
            } else {
                "ui-transfers-check-size"
            }),
        ),
    ] {
        if !v.is_empty() {
            rows = rows.child(ui::key_value_line(
                key,
                t(key),
                v,
                matches!(
                    key,
                    "ui-transfers-remote-directory" | "ui-transfers-local-directory" | "ui-transfers-started" | "ui-transfers-finish" | "ui-transfers-rate"
                ),
                theme,
            ))
        }
    }

    body = body.child(group("ui-transfers-detail", rows));
    if let Some(d) = detail.filter(|_| r.folder) {
        if !d.skipped.is_empty() {
            body = body.child(group("ui-transfers-skipped", div().children(d.skipped.clone())))
        }
        if !d.failures.is_empty() {
            body = body.child(group(
                "ui-transfers-failures",
                div().children(d.failures.iter().map(|e| format!("{} · {}", e.name, e.reason))),
            ))
        }
    }
    let s = store.read(cx);
    let mut after = div().flex().items_center().gap(px(m.spacing[2]));
    if down {
        let f = owner.clone();
        let id = r.id.clone();
        after = after.child(
            ui::button(t("ui-transfers-action-reveal"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                .icon(Icon::Folder)
                .disabled(!r.actions.contains(&TransferAction::Reveal))
                .on_click(move |_, _, cx| actions::perform(&f, &id, TransferAction::Reveal, cx))
                .truncate()
                .build(theme),
        )
    }
    let settings = s.core().settings();
    let f = owner.clone();
    let notify = t("ui-transfers-notify");
    body = body.child(group(
        "ui-transfers-after",
        after.child(
            div()
                .flex()
                .flex_none()
                .ml_auto()
                .items_center()
                .gap(px(m.spacing[2]))
                .text_size(px(m.body))
                .child(notify.clone())
                .child(
                    ui::toggle(notify, s.settings().transfer_notice, ui::ButtonState::Normal, theme).on_change(move |on, _, _, cx| {
                        let settings = settings.clone();
                        f.update(cx, |s, cx| s.run(async move { settings.set_transfer_notice(on).await }, cx))
                    }),
                ),
        ),
    ));
    let mut peers = div();
    for p in &h.peers {
        let time = match p.state {
            TransferState::Done => p.done_at.clone(),
            TransferState::Failed => t("ui-transfers-scope-failed"),
            TransferState::Paused => t("transfer-status-paused"),
            TransferState::Queued | TransferState::Waiting => t("ui-transfers-scope-queued"),
            _ => t("ui-transfers-scope-running"),
        };
        let label = if p.size.is_empty() {
            p.name.clone()
        } else {
            format!("{} · {}", p.name, p.size)
        };
        peers = peers.child(
            div()
                .flex()
                .h(px(m.h28))
                .child(div().w(px(m.time_column_width)).text_color(theme.color(TextTertiary)).child(time))
                .child(div().truncate().child(label)),
        )
    }
    if !h.peers.is_empty() {
        body = body.child(ui::detail_section(
            store,
            "ui-transfers-same-host",
            t("ui-transfers-same-host"),
            Some(h.peers.len().to_string()),
            peers,
        ));
    }
    let policies = [ConflictPolicy::Ask, ConflictPolicy::Overwrite, ConflictPolicy::Skip];
    let f = owner.clone();
    let footer = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(m.spacing[2]))
        .border_t(px(m.separator))
        .border_color(theme.color(Separator))
        .bg(theme.color(Panel))
        .px(px(m.spacing[3]))
        .py(px(m.spacing[2]))
        .child(
            div()
                .text_size(px(m.caption))
                .text_color(theme.color(TextTertiary))
                .child(t("ui-transfers-conflict")),
        )
        .child(ui::dropdown(
            t("ui-transfers-conflict"),
            ["ui-transfers-conflict-ask", "ui-transfers-conflict-overwrite", "ui-transfers-conflict-skip"]
                .map(|k| ui::Choice::new(t(k)))
                .into(),
            policies.iter().position(|p| *p == h.conflict).unwrap(),
            theme,
            move |i, _, cx| {
                let policy = policies[*i];
                f.update(cx, |s, cx| {
                    let m = s.model.clone();
                    s.run(async move { m.set_conflict(policy).await }, cx)
                })
            },
        ));

    div()
        .flex()
        .flex_col()
        .size_full()
        .child(title)
        .child(
            ui::scroll("transfer-detail-list", div().min_h_0().flex_1(), ui::ScrollAxis::Vertical)
                .edge_fade(Panel, theme)
                .child(body),
        )
        .child(footer)
        .into_any_element()
}
