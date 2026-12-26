//! Mirrors TransferCells.swift and TransferPathCell.abbreviated.
use super::*;
pub(super) fn status_color(tone: TransferTone) -> crate::theme::ThemeColorName {
    match tone {
        TransferTone::Normal => TextSecondary,
        TransferTone::Warning => StatusWarn,
        TransferTone::Alert => StatusAlert,
    }
}

pub(super) fn directory(r: &TransferRow, remote: bool) -> std::borrow::Cow<'_, str> {
    let path = if remote == (r.direction == TransferDirection::Download) {
        &r.from
    } else {
        &r.to
    };
    if !remote && (cfg!(windows) || path.as_bytes().get(1) == Some(&b':')) && path.contains('/') {
        path.replace('/', "\\").into()
    } else {
        path.as_str().into()
    }
}
fn abbreviated(path: &str, sep: char, width: f32, theme: &Theme, w: &Window) -> String {
    let fits = |path: &str| {
        let mut run = w.text_style().to_run(path.len());
        run.font.family = theme.terminal_family.clone();
        f32::from(
            w.text_system()
                .shape_line(path.to_owned().into(), px(theme.metrics.caption), &[run], None)
                .width,
        ) <= width
    };
    if fits(path) {
        return path.into();
    }
    let trimmed = path.trim_end_matches(sep);
    let mut parts = trimmed.rsplitn(3, sep);
    let Some(last) = parts.next() else { return path.into() };
    let Some(prev) = parts.next() else { return path.into() };
    let Some(parent) = parts.next().filter(|p| !p.is_empty()) else {
        return path.into();
    };
    let root = if path.starts_with(sep) { &path[..1] } else { "" };
    let slash = &path[trimmed.len()..];
    let suffix = format!("…{sep}{prev}{sep}{last}{slash}");
    if let Some((first, _)) = parent.trim_start_matches(sep).split_once(sep) {
        let long = format!("{root}{first}{sep}{suffix}");
        if fits(&long) {
            return long;
        }
    }
    if !root.is_empty() {
        let short = format!("{root}{suffix}");
        if fits(&short) {
            return short;
        }
        let folder = format!("{root}…{sep}{last}{slash}");
        if fits(&folder) {
            return folder;
        }
    }
    path.into()
}
pub(super) fn progress(r: &TransferRow, theme: &Theme) -> Div {
    let mut d = div()
        .flex()
        .items_center()
        .gap(px(theme.metrics.spacing[1]))
        .min_w_0()
        .flex_1()
        .font_features(ui::numeric());
    if let Some(percent) = r.percent {
        d = d
            .child(
                div()
                    .flex_1()
                    .child(ui::meter::bar(percent as f64 / 100., rokan_app::monitor::MonitorLevel::Normal, false, theme)),
            )
            .child(format!("{percent}%"))
    } else {
        d = d.text_color(theme.color(status_color(r.tone))).child(r.status.clone())
    }
    d
}
pub(super) fn row(
    owner: &Entity<TransfersStore>,
    r: &TransferRow,
    cols: &[ui::table_layout::Column],
    theme: &Theme,
    (selected, focus): (bool, &ui::list_nav::ListFocus),
    w: &Window,
) -> AnyElement {
    let m = &theme.metrics;
    let percent = r.percent.filter(|_| {
        matches!(
            r.state,
            TransferState::Running | TransferState::Preparing | TransferState::Verifying | TransferState::Reconnecting
        )
    });
    let mut cells = div().size_full().flex().items_center().text_size(px(m.caption));
    for (index, col) in cols.iter().enumerate() {
        let cell = div().flex_none().flex().items_center().px(px(m.spacing[1])).w(px(col.width)).overflow_hidden();
        let text = |value: String| ui::clipped(("cell", index), value, theme).flex_1().min_w_0();
        let cell = match col.id.as_str() {
            "direction" => cell.child(icon(
                if r.direction == TransferDirection::Download {
                    Icon::ArrowDown
                } else {
                    Icon::ArrowUp
                },
                px(m.icon_small),
                theme.color(TextSecondary),
            )),
            "name" => cell.text_size(px(m.body)).child(text(r.name.clone())),
            "host" => cell.text_size(px(m.body)).text_color(theme.color(TextSecondary)).child(text(r.host.clone())),
            "from" | "to" => {
                let path = directory(r, col.id == "from");
                let sep = if col.id == "to" && path.contains('\\') { '\\' } else { '/' };
                let shown = abbreviated(&path, sep, col.width - 2. * m.spacing[1], theme, w);
                cell.font_family(theme.terminal_family.clone()).child(text(path.into_owned()).shown(shown))
            }
            "size" | "speed" => cell
                .font_family(theme.terminal_family.clone())
                .text_color(theme.color(TextSecondary))
                .text_right()
                .child(text(if col.id == "size" { r.size.clone() } else { r.speed.clone() })),
            "progress" => {
                if let Some(p) = percent {
                    cell.gap(px(m.spacing[1]))
                        .font_family(theme.terminal_family.clone())
                        .child(format!("{p}%"))
                        .when(!r.eta.is_empty(), |d| {
                            d.child(div().text_color(theme.color(TextTertiary)).child(format!("· {}", r.eta)))
                        })
                        .when(!r.status.is_empty(), |d| {
                            d.child(text(r.status.clone()).text_color(theme.color(status_color(r.tone))))
                        })
                } else {
                    cell.child(text(r.status.clone()).text_color(theme.color(status_color(r.tone))))
                }
            }
            "actions" => {
                let buttons = r
                    .actions
                    .iter()
                    .copied()
                    .filter(|a| r.state != TransferState::Done && *a != TransferAction::CopyRemotePath)
                    .map(|a| {
                        let (key, g) = actions::label(a);
                        let f = owner.clone();
                        let id = r.id.clone();
                        ui::icon_button(t(key), g, ui::IconButtonSize::Inline)
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                actions::perform(&f, &id, a, cx)
                            })
                            .build(theme)
                    });
                cells = cells.child(ui::row_actions(cell.children(buttons), selected, theme));
                continue;
            }
            _ => cell,
        };
        cells = cells.child(cell)
    }
    let f = owner.clone();
    let id = r.id.clone();
    let reveal = r.primary == Some(TransferAction::Reveal);
    let pick = {
        let (owner, id) = (owner.clone(), id.clone());
        move |cx: &mut App| owner.read(cx).model.select(Some(id.clone()))
    };
    let trigger = ui::control(gpui_kit::SharedString::from(id.clone()), format!("{} {}", r.name, r.status), theme)
        .w_full()
        .h(px(m.h32))
        .relative()
        .child(ui::RowHover)
        .map(|row| ui::row_rule(row, theme));
    let trigger = ui::selectable(trigger, selected, ui::RowKind::Table, theme)
        .when_some(percent, |d, p| {
            d.child(
                div()
                    .absolute()
                    .left_0()
                    .h_full()
                    .w(gpui_kit::relative(p as f32 / 100.))
                    .bg(theme.color(ButtonPrimary).opacity(0.08)),
            )
        })
        .child(cells)
        .on_click(move |e, _, cx| {
            f.read(cx).model.select(Some(id.clone()));
            if reveal && e.click_count() == 2 {
                actions::perform(&f, &id, TransferAction::Reveal, cx)
            }
        });
    ui::menu(actions::menu(owner, r))
        .rove(selected, focus, pick)
        .context(gpui_kit::SharedString::from(format!("transfer-menu-{}", r.id)), trigger, theme)
        .into_any_element()
}
