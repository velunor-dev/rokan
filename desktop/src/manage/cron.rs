//! Mirrors ManageStore.sync and Cron.swift. Column widths follow CronTableView.columns.
use super::*;
use common::{ManageRow, ManageSearch, ManageToolbar};
use cron_sheets::{Draft, Question};
pub(super) use cron_sheets::{build, wanted};
use gpui_kit::UniformListScrollHandle;

#[derive(Default)]
pub struct State {
    pub(super) pane: CronPane,
    pub(super) draft: Option<Draft>,
    pub(super) question: Option<Question>,
    pub(super) account: String,
    pub(super) total: u32,
    last: Option<u64>,
    input: Option<ManageSearch>,
    search: String,
    paused: bool,
    collapsed: Vec<String>,
    view: Option<CronView>,
    scroll: UniformListScrollHandle,
}
impl State {
    pub(super) fn toolbar(root: &Entity<Store>, _: &mut Window, cx: &mut App) -> ManageToolbar {
        let root = root.read(cx);
        let theme = root.theme();
        let store = &root.features.manage;
        let m = store.read(cx);
        let s = &m.cron;
        let owner = store.clone();
        let choices = vec![
            ui::Choice {
                id: Some("cron-all"),
                ..ui::Choice::new(t("ui-manage-all")).detail(s.total.to_string())
            },
            ui::Choice {
                id: Some("cron-paused"),
                ..ui::Choice::new(t("ui-manage-paused")).detail(s.view.as_ref().map_or(0, |v| v.paused).to_string())
            },
        ];
        let filter = ui::seg_control("cron-filter", choices, s.paused as usize, ui::ControlSize::Compact, theme, move |i, _, cx| {
            owner.update(cx, |m, cx| {
                if m.cron.paused != (*i == 1) {
                    m.cron.paused = *i == 1;
                    m.cron.rebuild();
                    cx.notify()
                }
            })
        });
        let owner = store.clone();
        let actions = div()
            .flex()
            .items_center()
            .gap(px(theme.metrics.spacing[1]))
            .children(s.input.as_ref().map(|i| i.view(theme)))
            .child(
                ui::button(t("ui-manage-new"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                    .id("cron-new")
                    .icon(Glyph::Plus)
                    .disabled(locked(m, &CronSource::User))
                    .on_click(move |_, _, cx| owner.update(cx, |m, cx| edit(m, CronSource::User, None, None, cx)))
                    .build(theme),
            );
        ManageToolbar {
            filters: Some(filter.into_any_element()),
            actions: Some(actions.into_any_element()),
        }
    }
    pub(super) fn inspector_header(root: &Entity<Store>, _: &mut Window, cx: &mut App) -> Option<common::InspectorHeader> {
        let root = root.read(cx);
        let store = &root.features.manage;
        let m = store.read(cx);
        let job = m.cron.pane.job.as_ref()?;
        let theme = root.theme();
        let title = div()
            .debug_selector(|| "job-title".into())
            .flex()
            .items_center()
            .gap(px(theme.metrics.spacing[1]))
            .child(icon(Glyph::Clock, px(theme.metrics.icon), theme.color(Icon)).flex_none())
            .child(div().min_w_0().truncate().child(job_title(job)));
        Some(common::InspectorHeader {
            title: title.into_any_element(),
            actions: Some(job_actions(store, job, m, Placement::Header, theme).into_any_element()),
        })
    }
    pub(super) fn clear(&mut self) {
        *self = Self::default()
    }
    pub(super) fn sync(&mut self, model: &ManageModel, old: &ManageSnapshot, n: &ManageSnapshot, cx: &mut Context<ManageStore>) -> bool {
        let previous = self.pane.job.clone();
        let reload = self.pane.list.is_none() || old.cron_version != n.cron_version;
        let mut list_changed = false;
        if reload {
            let next = model.cron_state();
            list_changed = self.pane.list != next.list;
            if self.pane.editor != next.editor {
                self.draft = None
            }
            if self.pane.history != next.history {
                self.question = None
            }
            self.pane = next;
        } else {
            self.pane.job = model.selected_job()
        }
        if list_changed || previous != self.pane.job {
            self.last = None;
            if n.section == ManageSection::Cron {
                let store = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = store.update(cx, |m, cx| m.cron_backup(cx));
                })
            }
        }
        if list_changed {
            self.rebuild()
        }
        reload || previous != self.pane.job
    }
    pub(super) fn rebuild(&mut self) {
        self.view = self
            .pane
            .list
            .as_ref()
            .map(|list| cron_view(list, &self.account, &self.search, self.paused, &self.collapsed))
    }
    fn search(m: &mut ManageStore, text: String, cx: &mut Context<ManageStore>) {
        if m.cron.search != text {
            m.cron.search = text;
            m.cron.rebuild();
            cx.notify()
        }
    }
}
impl ManageStore {
    fn cron_backup(&mut self, cx: &mut Context<Self>) {
        let Some(ScheduleJob::Cron(source, _)) = &self.cron.pane.job else { return };
        if !self.visible || self.section() != ManageSection::Cron {
            return;
        }
        let source = source.clone();
        let model = self.model.clone();
        let task = source.clone();
        self.after(async move { model.last_backup(task).await }, cx, move |m, last, _| {
            if matches!(&m.cron.pane.job,Some(ScheduleJob::Cron(s,_)) if *s==source) {
                m.cron.last = last
            }
        })
    }
}
pub(super) fn edit(m: &mut ManageStore, source: CronSource, entry: Option<CronEntry>, change: Option<CronEdit>, cx: &mut Context<ManageStore>) {
    m.started(m.model.edit_cron(source, entry, change), cx)
}
fn edit_first(m: &mut ManageStore, cx: &mut Context<ManageStore>) {
    if let Some(e) = m
        .cron
        .pane
        .list
        .as_ref()
        .and_then(|l| l.groups.iter().find(|g| g.source == CronSource::User))
        .and_then(|g| g.entries.first())
    {
        edit(m, CronSource::User, Some(e.clone()), None, cx)
    }
}
fn history(m: &mut ManageStore, source: CronSource, cx: &mut Context<ManageStore>) {
    m.started(m.model.open_history(source), cx)
}
fn locked(m: &ManageStore, source: &CronSource) -> bool {
    m.refused(ManageAction::Cron { source: source.clone() })
}
fn columns(job: Option<&ScheduleJob>, m: &ManageStore, theme: &Theme) -> Div {
    let dim = &theme.metrics;
    let text = |key: &str, f: fn(&ScheduleJob) -> String| job.map(f).unwrap_or_else(|| t(key));
    let freq = text("ui-manage-frequency", job_schedule);
    let cmd = text("ui-manage-command", job_command);
    let user = job.map(|j| job_user(j, &m.cron.account)).unwrap_or_else(|| t("ui-manage-user"));
    let next = job.map(|j| job_next(j, m.now())).unwrap_or_else(|| t("ui-manage-next"));
    let state = job.map(job_state);
    common::columns(job.is_none(), theme)
        .when(state != Some(ScheduleState::Enabled), |d| d.text_color(theme.color(TextTertiary)))
        .child(
            ui::tooltip(
                "cron-schedule",
                text("ui-manage-frequency", job_expression),
                div().truncate().child(freq),
                theme,
            )
            .w(px(dim.h44 * 4.)),
        )
        .child(
            ui::clipped("cron-cmd", cmd, theme)
                .when(job.is_some(), |e| e.font_family(theme.terminal_family.clone()))
                .flex_1()
                .min_w_0(),
        )
        .child(div().w(px(dim.h32 * 2.)).truncate().child(user))
        .child(ui::clipped("cron-next", next, theme).w(px(dim.h40 * 3.)))
        .child(div().w(px(dim.h32 * 2.)).truncate().map(|d| {
            if state == Some(ScheduleState::Paused) {
                d.flex().items_center().child(ui::mark(t("ui-manage-paused"), theme))
            } else {
                d.child(text("ui-manage-status", job_status))
            }
        }))
        .when(job.is_none(), |d| d.child(div().w(px(dim.h28 * 3.))))
}
#[derive(PartialEq)]
enum Placement {
    Row,
    Header,
    Detail,
}
fn job_actions(store: &Entity<ManageStore>, job: &ScheduleJob, m: &ManageStore, placement: Placement, theme: &Theme) -> Div {
    let mut bar = div()
        .flex()
        .items_center()
        .when(placement != Placement::Row, |d| d.gap(px(theme.metrics.spacing[1])));
    let mut items = vec![];
    let busy = match job {
        ScheduleJob::Cron(source, _) => locked(m, source),
        ScheduleJob::Timer(scope, timer) => m.refused(ManageAction::Timer {
            scope: *scope,
            unit: timer.unit.clone(),
        }),
    };
    match job {
        ScheduleJob::Cron(source, e) => {
            let pause = e.state != ScheduleState::Paused;
            for (key, icon, change) in [
                ("ui-menu-edit", Glyph::PencilSimple, None),
                (
                    if pause { "ui-manage-pause" } else { "ui-manage-resume" },
                    if pause { Glyph::Pause } else { Glyph::Play },
                    Some(CronEdit::Pause { line: e.line, paused: pause }),
                ),
            ] {
                let (owner, source, e) = (store.clone(), source.clone(), e.clone());
                let run = move |cx: &mut App| owner.update(cx, |m, cx| edit(m, source.clone(), Some(e.clone()), change.clone(), cx));
                let title = if key == "ui-menu-edit" { t(key) + "…" } else { t(key) };
                if placement != Placement::Detail {
                    let menu = run.clone();
                    items.push(ui::MenuItem::new(title.clone(), icon, move |_, cx| menu(cx)));
                }
                if placement == Placement::Detail {
                    bar = bar.child(
                        ui::button(title, ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                            .icon(icon)
                            .disabled(busy)
                            .on_click(move |_, _, cx| run(cx))
                            .build(theme),
                    )
                } else if placement == Placement::Row || key == "ui-menu-edit" {
                    bar = bar.child(
                        ui::icon_button(title, icon, ui::IconButtonSize::Inline)
                            .id(if placement == Placement::Header { "manage-job-edit" } else { key })
                            .look(ui::IconLook::Bare)
                            .disabled(busy)
                            .on_click(move |_, _, cx| run(cx))
                            .build(theme),
                    )
                }
            }
            if placement == Placement::Detail {
                return bar;
            }
            let owner = store.clone();
            let src = source.clone();
            items.push(ui::MenuItem::new(t("ui-manage-backups") + "…", Glyph::ClockCounterClockwise, move |_, cx| {
                owner.update(cx, |m, cx| history(m, src.clone(), cx))
            }));
            let owner = store.clone();
            let q = Question::Delete(source.clone(), e.clone());
            let mut delete = ui::MenuItem::new(t("ui-manage-delete") + "…", Glyph::Trash, move |_, cx| {
                owner.update(cx, |m, cx| cron_sheets::ask(m, q.clone(), cx))
            });
            delete.destructive = true;
            items.push(delete)
        }
        ScheduleJob::Timer(scope, timer) => {
            let enabled = timer.state == ScheduleState::Enabled;
            for (key, glyph, action) in [
                (
                    if enabled { "manage-disable-timer" } else { "manage-enable-timer" },
                    Glyph::Power,
                    if enabled { TimerAction::Disable } else { TimerAction::Enable },
                ),
                ("manage-run", Glyph::Play, TimerAction::Run),
            ] {
                let (owner, scope, timer) = (store.clone(), *scope, timer.clone());
                items.push(ui::MenuItem::new(t(key), glyph, move |_, cx| {
                    owner.update(cx, |m, cx| m.started(m.model.run_timer(scope, timer.clone(), action), cx))
                }))
            }
        }
    }
    let trigger = ui::icon_button(format!("{} {}", t("ui-more"), job_title(job)), Glyph::DotsThree, ui::IconButtonSize::Inline)
        .id(if placement == Placement::Header { "manage-job-more" } else { "job-more" })
        .look(ui::IconLook::Bare)
        .boxed(false)
        .disabled(busy)
        .trigger(theme);
    bar.child(ui::menu(items).separators(vec![3]).build("job-menu", trigger, theme))
}

fn group_actions(store: &Entity<ManageStore>, source: &CronSource, m: &ManageStore, theme: &Theme) -> Div {
    let mut bar = div().flex().gap(px(theme.metrics.spacing[1]));
    for (key, icon) in [("ui-manage-backups", Glyph::ClockCounterClockwise), ("ui-manage-new", Glyph::Plus)] {
        let (owner, source) = (store.clone(), source.clone());
        bar = bar.child(
            ui::icon_button(t(key), icon, ui::IconButtonSize::Inline)
                .id(key)
                .look(ui::IconLook::Bare)
                .disabled(icon == Glyph::Plus && locked(m, &source))
                .on_click(move |_, _, cx| {
                    owner.update(cx, |m, cx| {
                        if icon == Glyph::Plus {
                            edit(m, source.clone(), None, None, cx)
                        } else {
                            history(m, source.clone(), cx)
                        }
                    })
                })
                .build(theme),
        )
    }
    bar
}
fn select(m: &mut ManageStore, job: ScheduleJob, cx: &mut Context<ManageStore>) {
    m.model.select_job(Some(job));
    m.sync(m.model.state(), cx)
}
pub(super) fn inputs(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) {
    if store.read(cx).cron.input.is_none() {
        let input = ManageSearch::new("ui-manage-search-command", store, w, cx, State::search);
        store.update(cx, |m, _| m.cron.input = Some(input));
    }
}
pub(super) fn page(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> AnyElement {
    let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
    let motion = root.read(cx).theme().motion;
    let mut groups = common::Groups::default();
    let len = store.read(cx).cron.view.as_ref().map_or(0, |v| v.groups.len());
    for g in 0..len {
        let s = &store.read(cx).cron;
        let group = &s.view.as_ref().unwrap().groups[g];
        let open = !s.collapsed.contains(&group.title);
        let count = group.jobs.len() + usize::from(group.error.is_some());
        let key = gpui_kit::ElementId::from(group.title.clone());
        groups.add(g, key.clone(), count, ui::motion::expansion((key, "expand"), open, motion, w, cx))
    }
    let m = store.read(cx);
    let theme = root.read(cx).theme();
    let s = &m.cron;

    let (owner, keys, root) = (store.clone(), store.clone(), root.clone());
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(columns(None, m, theme))
        .child(groups.table(
            "cron",
            &s.scroll,
            Some((
                &m.list,
                s.pane.job.as_ref().is_some_and(|j| s.view.as_ref().is_some_and(|v| v.visible.contains(j))),
                t("ui-manage-cron").into(),
            )),
            move |g, i, cx| {
                let m = owner.read(cx);
                let s = &m.cron;
                let theme = root.read(cx).theme();
                let group = &s.view.as_ref().unwrap().groups[g];
                let Some(i) = i else {
                    let title = group.title.clone();
                    let open = !s.collapsed.contains(&title);
                    let handle = owner.clone();
                    let head = common::header(
                        title.clone(),
                        group.error.is_none().then_some(group.jobs.len()),
                        open,
                        theme,
                        move |_, _, cx| {
                            handle.update(cx, |m, cx| {
                                if open {
                                    m.cron.collapsed.push(title.clone())
                                } else {
                                    m.cron.collapsed.retain(|v| v != &title)
                                }
                                m.cron.rebuild();
                                cx.notify()
                            })
                        },
                    );
                    return head.when_some(group.source.as_ref().filter(|_| group.error.is_none()), |d, source| {
                        d.child(group_actions(&owner, source, m, theme))
                    });
                };
                if i == 0
                    && let Some(error) = &group.error
                {
                    let owner = owner.clone();
                    let issue = ManageIssue::from(error.clone());
                    let label = format!("{} · {}", t("ui-manage-load-error"), issue.message);
                    return div().child(
                        ui::control("cron-issue", label.clone(), theme)
                            .h(px(theme.metrics.h32))
                            .child(label)
                            .on_click(move |_, _, cx| {
                                owner.update(cx, |m, cx| {
                                    m.local_issue = Some(issue.clone());
                                    cx.notify()
                                })
                            }),
                    );
                }
                let job = &group.jobs[i - usize::from(group.error.is_some())];
                let actions = job_actions(&owner, job, m, Placement::Row, theme);
                let owner = owner.clone();
                let selected = job.clone();
                let row = ManageRow {
                    current: s.pane.job.as_ref() == Some(job),
                    persistent: false,
                    list: m.list.clone(),
                };
                let key = match job {
                    ScheduleJob::Cron(_, entry) => ("job", entry.line).into(),
                    ScheduleJob::Timer(_, timer) => gpui_kit::ElementId::from(timer.unit.clone()),
                };
                div().child(row.view(key, job_title(job), columns(Some(job), m, theme), actions, theme, move |_, _, cx| {
                    owner.update(cx, |m, cx| select(m, selected.clone(), cx))
                }))
            },
            move |event, w, cx| {
                keys.update(cx, |m, cx| {
                    let s = &m.cron;
                    let view = s.view.as_ref()?;
                    let at = view.visible.iter().position(|j| Some(j) == s.pane.job.as_ref());
                    let next = view.visible[ui::arrows(at, view.visible.len()).focus(m.list.row()).key(event, w, cx)?].clone();
                    let pos = view
                        .groups
                        .iter()
                        .enumerate()
                        .find_map(|(g, v)| Some((g, v.jobs.iter().position(|j| j == &next)? + usize::from(v.error.is_some()))))?;
                    select(m, next, cx);
                    Some(pos)
                })
            },
        ))
        .into_any_element()
}
fn last_change(last: u64, now: i64) -> String {
    tf("ui-manage-last-change", &[("time", Arg::Str(revert_time(last, now)))])
}
pub(super) fn runs(dates: &[u64], now: i64, theme: &Theme) -> Div {
    let dim = &theme.metrics;
    div()
        .child(
            div()
                .h(px(dim.h28))
                .text_size(px(dim.caption))
                .text_color(theme.color(TextTertiary))
                .flex()
                .items_center()
                .child(t("ui-manage-next-three")),
        )
        .when(dates.is_empty(), |d| d.child("—"))
        .children(dates.iter().take(3).map(|stamp| {
            let label = run_label(*stamp, now);
            div()
                .h(px(dim.h28))
                .flex()
                .items_center()
                .justify_between()
                .child(div().font_family(theme.terminal_family.clone()).child(label.time))
                .child(div().text_size(px(dim.caption)).text_color(theme.color(TextTertiary)).child(label.day))
        }))
}
pub(super) fn inspector(store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    let motion = root.read(cx).theme().motion;
    let [schedule, command, source] = ["job-schedule", "job-command", "job-source"].map(|id| ui::DetailGroup::new(id, motion, w, cx));
    let theme = root.read(cx).theme();
    let dim = &theme.metrics;
    let m = store.read(cx);
    let job = m.cron.pane.job.as_ref()?;
    let mut body = ui::scroll("cron-inspector", div().size_full(), ui::ScrollAxis::Vertical)
        .edge_fade(Panel, theme)
        .bg(theme.color(Panel))
        .text_size(px(dim.body))
        .text_color(theme.color(Text));
    let line = |key, value: String| ui::key_value_line(key, t(key), if value.is_empty() { "—".into() } else { value }, false, theme);
    let mut info = div();
    match job {
        ScheduleJob::Cron(_, e) => {
            body = body.child(
                ui::panel_header(theme)
                    .h(px(dim.h44))
                    .child(job_actions(store, job, m, Placement::Detail, theme)),
            );
            info = info
                .when(!e.summary.is_empty(), |d| d.child(line("ui-manage-frequency", e.summary.clone())))
                .child(
                    ui::key_value_line("ui-manage-expression", t("ui-manage-expression"), e.expression.clone(), true, theme)
                        .when(!e.summary.is_empty(), |v| v.text_color(theme.color(TextSecondary))),
                )
                .child(runs(
                    if e.state == ScheduleState::Paused || e.expression == "@reboot" {
                        &[]
                    } else {
                        &e.next_runs
                    },
                    m.now(),
                    theme,
                ));
        }
        ScheduleJob::Timer(_, timer) => {
            info = info
                .child(line("ui-manage-expression", timer.expression.clone()))
                .child(line("ui-manage-next", job_next(job, m.now())))
                .child(line("ui-manage-related-service", timer.service.clone()))
                .child(line("ui-manage-last-result", timer.last_result.clone()))
                .child(line("ui-manage-status", job_status(job)));
        }
    }
    body = body.child(schedule.render(t("ui-manage-schedule"), None, info, theme));
    if let ScheduleJob::Cron(src, e) = job {
        let user = job_user(job, &m.cron.account);
        let info = div()
            .child(line("ui-manage-source", cron_source_description(src, &user)))
            .child(line("ui-manage-user", user))
            .child(line("ui-manage-comment", e.comment.clone()))
            .when_some(m.cron.last, |d, last| {
                d.child(
                    div()
                        .text_size(px(dim.caption))
                        .text_color(theme.color(TextTertiary))
                        .h(px(dim.h28))
                        .flex()
                        .items_center()
                        .child(last_change(last, m.now())),
                )
            });
        let (owner, src) = (store.clone(), src.clone());
        let action = ui::icon_button(t("ui-manage-backups"), Glyph::ClockCounterClockwise, ui::IconButtonSize::Inline)
            .id("job-history")
            .look(ui::IconLook::Bare)
            .on_click(move |_, _, cx| owner.update(cx, |m, cx| history(m, src.clone(), cx)))
            .build(theme);
        body = body
            .child(
                command.render(
                    t("ui-manage-command"),
                    None,
                    div()
                        .py(px(dim.spacing[1]))
                        .child(ui::command_line("job-command-line", e.command.clone(), theme)),
                    theme,
                ),
            )
            .child(source.with_action(action).render(t("ui-manage-source"), None, info, theme));
    }
    Some(body.into_any_element())
}
pub(super) fn shot(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    shot::section(page, shell, w, cx, move |m, attached, cx| {
        if page == ShotPage::ManageCron {
            return m.cron.pane.job.is_some();
        }
        if m.cron.pane.editor.is_none() {
            edit_first(m, cx);
            return false;
        }
        attached && m.cron.draft.is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::draw,
        manage::{
            cron_sheets::{self, Question},
            tests::Scene,
        },
        shell::tests::shutdown,
    };
    use gpui_kit::{
        TestAppContext, VisualTestContext,
        test::{TestQueryExt, TestWindowExt},
    };
    fn editor(cx: &mut TestAppContext) -> (Scene, &mut VisualTestContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Cron);
        cx.update(|w, cx| w.click("manage-job-edit", cx));
        s.wait(cx, |m| m.cron.draft.is_some() && m.model.settled());
        draw(cx);
        (s, cx)
    }
    #[gpui_kit::test]
    fn tray_keeps_cron_editor(cx: &mut TestAppContext) {
        for (hidden, page) in [(true, None), (false, Some(AppPage::Transfers)), (true, Some(AppPage::Terminal))] {
            let (s, cx) = editor(cx);
            let input = s.store.read_with(cx, |m, _| m.cron.draft.as_ref().unwrap().command.clone());
            cx.update(|w, cx| ui::fill_input(&input, "echo local", w, cx));
            if hidden {
                s.hide(cx)
            }
            s.raise(page, cx);
            s.store.read_with(cx, |m, cx| {
                assert_eq!(ui::input_value(&m.cron.draft.as_ref().unwrap().command, cx), "echo local")
            });
            shutdown(&s.root, cx)
        }
    }
    #[cfg(not(windows))]
    #[gpui_kit::test]
    fn a_draft_is_asked_about_before_its_window_closes(cx: &mut TestAppContext) {
        let (s, cx) = editor(cx);
        crate::main_window::tests::own(&s.root, cx);
        for button in ["dialog-cancel", "dialog-confirm"] {
            for _ in 0..2 {
                cx.update(|w, cx| crate::shell::close_with_tray(true, w, cx));
                crate::shot::finish_frames(cx);
            }
            assert!(s.shell.read_with(cx, |sh, _| sh.sheet.is_some() && sh.underlays.len() == 1));
            assert!(s.store.read_with(cx, |m, _| m.has_editor()));
            cx.update(|w, cx| w.click(button, cx));
            cx.run_until_parked();
            assert_eq!(cx.windows().is_empty(), button == "dialog-confirm");
            if button == "dialog-cancel" {
                crate::shot::finish_frames(cx)
            }
        }
        s.core.shutdown()
    }
    #[cfg(not(windows))]
    #[gpui_kit::test]
    fn a_tray_that_goes_while_a_draft_is_asked_about_keeps_the_window(cx: &mut TestAppContext) {
        let (s, cx) = editor(cx);
        crate::main_window::tests::own(&s.root, cx);
        cx.update(|w, cx| crate::shell::close_with_tray(true, w, cx));
        crate::shot::finish_frames(cx);
        cx.update(|w, cx| {
            crate::shell::set_tray(false, cx);
            w.click("dialog-confirm", cx)
        });
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        assert!(s.core.tray().quit_pending(), "closing without a tray asks to quit");
        s.core.shutdown()
    }
    #[gpui_kit::test]
    fn quit_blocks_cron_rebuild_until_cancel(cx: &mut TestAppContext) {
        let (s, cx) = editor(cx);
        let input = s.store.read_with(cx, |m, _| m.cron.draft.as_ref().unwrap().command.clone());
        cx.update(|w, cx| ui::fill_input(&input, "echo local", w, cx));
        s.hide(cx);
        let builds = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = builds.clone();
        let _watch = cx.update(|_, cx| {
            cx.observe_new::<cron_sheets::Sheet>(move |_, _, _| {
                count.set(count.get() + 1);
                assert!(count.get() <= 1, "repeated cron sheet construction");
            })
        });
        cx.update(crate::quit::request);
        s.store.update(cx, |_, cx| cx.notify());
        cx.simulate_visibility_change(gpui_kit::WindowVisibility::Visible);
        crate::shot::finish_frames(cx);
        assert!(s.shell.read_with(cx, |sh, _| sh.quit.is_some() && sh.sheet.is_none()));
        assert_eq!(builds.get(), 0);
        cx.update(|w, cx| w.click("dialog-cancel", cx));
        crate::shot::finish_frames(cx);
        assert!(s.shell.read_with(cx, |sh, _| sh.quit.is_none() && sh.sheet.is_some()));
        assert_eq!(builds.get(), 1);
        s.store.read_with(cx, |m, cx| {
            assert_eq!(ui::input_value(&m.cron.draft.as_ref().unwrap().command, cx), "echo local")
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn quit_still_closes_a_withdrawn_sheet(cx: &mut TestAppContext) {
        let (s, cx) = editor(cx);
        cx.update(crate::quit::request);
        crate::shot::finish_frames(cx);
        assert!(s.shell.read_with(cx, |sh, _| sh.quit.is_some() && sh.sheet.is_some()));
        s.store.update(cx, |m, cx| {
            m.cron.pane.editor = None;
            cx.notify()
        });
        crate::shot::finish_frames(cx);
        assert!(s.shell.read_with(cx, |sh, _| sh.quit.is_some() && sh.sheet.is_none()));
        shutdown(&s.root, cx)
    }
    #[test]
    fn last_change_uses_relative_day() {
        let now = 1_795_932_120;
        for last in [now - 60, now - 86400] {
            assert_eq!(
                last_change(last as u64, now),
                tf("ui-manage-last-change", &[("time", Arg::Str(revert_time(last as u64, now)))])
            );
        }
    }
    #[gpui_kit::test]
    fn cron_editor_selects_command_on_open(cx: &mut TestAppContext) {
        let (s, cx) = editor(cx);
        crate::shot::finish_frames(cx);
        cx.update(|w, cx| {
            let field = s.store.read(cx).cron.draft.as_ref().unwrap().command.read(cx);
            assert!(field.has_selection_focus(w, cx));
            assert_eq!(field.selected_range(), 0..field.text().len());
        });
        assert_eq!(
            cx.debug_bounds("form-dialog").unwrap().size.width,
            px(ui::FORM_MEDIUM * s.root.read_with(cx, |r, _| r.theme().metrics.scale))
        );
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn filtering_keeps_focus_on_the_same_job(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Cron);
        let (title, at) = s.store.read_with(cx, |m, _| {
            let view = m.cron.view.as_ref().unwrap();
            let (group, job) = view
                .groups
                .iter()
                .find_map(|g| {
                    g.jobs
                        .iter()
                        .position(|j| matches!(j, ScheduleJob::Cron(_, e) if e.state == ScheduleState::Paused))
                        .map(|i| (g, i))
                })
                .unwrap();
            (job_title(&group.jobs[job]), job)
        });
        assert!(at > 0, "the paused job must move when the filter hides the jobs before it");
        let row = cx.update(|w, _| w.find_by_label(&title).bounds());
        cx.simulate_click(row.center(), Default::default());
        draw(cx);
        assert_eq!(cx.update(|w, _| w.find_by_label(&title).focused()), Some(true));
        s.store.update(cx, |m, cx| {
            m.cron.paused = true;
            m.cron.rebuild();
            cx.notify()
        });
        draw(cx);
        assert_eq!(cx.update(|w, _| w.find_by_label(&title).focused()), Some(true), "focus moved to another job");
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn arrows_reach_the_list_after_the_selected_job_scrolls_away(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Cron);
        cx.simulate_resize(gpui_kit::size(px(1280.), px(480.)));
        draw(cx);
        let (jobs, rows) = s.store.read_with(cx, |m, _| {
            let view = m.cron.view.as_ref().unwrap();
            let rows = view.groups.iter().map(|g| 1 + g.jobs.len() + usize::from(g.error.is_some())).sum::<usize>();
            (view.visible.clone(), rows)
        });
        let first = job_title(&jobs[0]);
        let row = cx.update(|w, _| w.find_by_label(&first).bounds());
        cx.simulate_click(row.center(), Default::default());
        draw(cx);
        cx.update(|w, _| {
            let row = w.find_by_label(&first);
            assert_eq!((row.focused(), row.selected()), (Some(true), Some(true)))
        });
        s.store.update(cx, |m, _| ui::list_nav::Reveal::reveal(&m.cron.scroll, rows - 1));
        draw(cx);
        draw(cx);
        assert!(cx.update(|w, _| w.try_find_by_label(&first).is_none()), "the selected job is still mounted");
        cx.simulate_keystrokes("down");
        assert_eq!(s.store.read_with(cx, |m, _| m.cron.pane.job.clone()).as_ref(), Some(&jobs[1]));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn cron_view_and_inspector(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Cron);
        s.wait(cx, |m| m.cron.last.is_some());
        s.store.update(cx, |m, cx| {
            let state = &mut m.cron;
            let view = state.view.as_ref().unwrap();
            assert_eq!(state.total, 12);
            assert_eq!(view.visible.len(), 12);
            assert_eq!(view.paused, 1);
            let Some(ScheduleJob::Cron(_, entry)) = &state.pane.job else { panic!() };
            assert_eq!(entry.next_runs.len(), 3);
            let n = view.groups[0].jobs.len();
            state.collapsed.push(view.groups[0].title.clone());
            state.rebuild();
            assert_eq!(state.view.as_ref().unwrap().visible.len(), 12 - n);
            state.collapsed.clear();
            state.paused = true;
            state.rebuild();
            assert_eq!(state.view.as_ref().unwrap().visible.len(), 1);
            cx.notify()
        });
        draw(cx);
        assert!(cx.debug_bounds("value-ui-manage-expression").is_some());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn weekday_toggle_preserves_original_until_edited(cx: &mut TestAppContext) {
        let (s, cx) = editor(cx);
        for (raw, removed, added) in [("1-7", "1,2,3,4,5,6", "0,1,2,3,4,5,6"), ("4,0,2", "4,2", "0,2,4"), ("0,3,7", "3", "0,3,7")] {
            s.store.update(cx, |m, cx| {
                let d = m.cron.draft.as_mut().unwrap();
                d.schedule = parse_cron(format!("0 0 * * {raw}"));
                assert_eq!(d.expression(), format!("0 0 * * {raw}"));
                cx.notify();
            });
            for expected in [removed, added] {
                draw(cx);
                cx.update(|w, cx| w.click("manage-sun", cx));
                assert_eq!(
                    s.store.read_with(cx, |m, _| m.cron.draft.as_ref().unwrap().expression()),
                    format!("0 0 * * {expected}")
                );
            }
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn cron_editor_generates_the_expression_for_the_selected_frequency(cx: &mut TestAppContext) {
        let (s, cx) = editor(cx);
        s.store.update_in(cx, |m, w, cx| {
            assert_eq!(m.cron.draft.as_ref().unwrap().schedule.frequency, CronFrequency::Minutes);
            for f in [CronFrequency::Daily, CronFrequency::Custom] {
                cron_sheets::frequency(m, f, w, cx);
            }
            assert_eq!(m.cron.draft.as_ref().unwrap().expression(), "0 0 * * *");
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn cancelling_cron_editor_rejects_submit_during_exit(cx: &mut TestAppContext) {
        let (s, cx) = editor(cx);
        cx.update(|w, _| w.activate_window());
        crate::shot::finish_frames(cx);
        let before = s.core.mock_calls("manage".into());
        cx.update(|w, cx| w.click("cron-cancel", cx));
        draw(cx);
        assert!(s.store.read_with(cx, |m, _| m.cron.draft.is_some()));
        cx.update(|w, cx| w.click("cron-save", cx));
        crate::shot::finish_frames(cx);
        s.wait(cx, |m| m.cron.draft.is_none() && m.model.settled());
        assert_eq!(s.core.mock_calls("manage".into()), before);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn saving_cron_freezes_schedule_and_command(cx: &mut TestAppContext) {
        let (s, cx) = editor(cx);
        cx.executor().advance_clock(Duration::from_millis(300));
        s.wait(cx, |m| m.cron.draft.as_ref().unwrap().can_save());
        draw(cx);
        s.core.mock_hold("manage".into());
        cx.update(|w, cx| w.click("cron-save", cx));
        draw(cx);
        assert!(s.store.read_with(cx, |m, cx| !m.cron.draft.as_ref().unwrap().command.read(cx).is_editable()));
        cx.update(|w, _| assert_eq!(["cron-save", "cron-cancel"].map(|id| w.find(id).disabled()), [Some(true); 2]));
        s.core.mock_release("manage".into());
        s.wait(cx, |m| m.cron.draft.is_none() && m.model.settled());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn changing_only_the_schedule_keeps_a_tab_in_the_command(cx: &mut TestAppContext) {
        let (s, cx) = editor(cx);
        let command = |cx: &mut VisualTestContext| {
            s.store.read_with(cx, |m, _| match &m.cron.pane.job {
                Some(ScheduleJob::Cron(_, e)) => e.command.clone(),
                _ => panic!(),
            })
        };
        s.store.update(cx, |m, cx| {
            let editor = m.cron.pane.editor.as_ref().unwrap();
            let entry = editor.entry.clone().unwrap();
            let change = CronEdit::Upsert {
                line: Some(entry.line),
                expression: entry.schedule.original,
                command: "echo\tOK".into(),
                comment: entry.comment,
                user: entry.user,
            };
            m.started(m.model.save_cron(editor.ticket, change), cx)
        });
        s.wait(cx, |m| m.cron.draft.is_none() && m.model.settled());
        assert_eq!(command(cx), "echo\tOK");
        cx.update(|w, cx| w.click("manage-job-edit", cx));
        s.wait(cx, |m| m.cron.draft.is_some() && m.model.settled());
        draw(cx);
        s.store.update_in(cx, |m, w, cx| cron_sheets::frequency(m, CronFrequency::Daily, w, cx));
        cx.executor().advance_clock(Duration::from_millis(300));
        s.wait(cx, |m| m.cron.draft.as_ref().unwrap().valid);
        cx.update(|w, cx| w.click("cron-save", cx));
        s.wait(cx, |m| m.cron.draft.is_none() && m.model.settled());
        assert_eq!(command(cx), "echo\tOK");
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn cron_editor_debounces_preview(cx: &mut TestAppContext) {
        let (s, cx) = editor(cx);
        let calls = || s.core.mock_calls("manage".into());
        let before = calls();
        for f in [CronFrequency::Hours, CronFrequency::Monthly, CronFrequency::Daily] {
            s.store.update_in(cx, |m, w, cx| cron_sheets::frequency(m, f, w, cx));
            cx.run_until_parked();
        }
        cx.executor().advance_clock(Duration::from_millis(299));
        cx.run_until_parked();
        assert_eq!(calls(), before);
        cx.executor().advance_clock(Duration::from_millis(1));
        s.wait(cx, |m| m.cron.draft.as_ref().unwrap().valid);
        assert_eq!(calls(), before + 1);
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn history_sheet_menus_open_restore_confirmation(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Cron);
        s.store.update(cx, |m, cx| history(m, CronSource::User, cx));
        s.wait(cx, |m| m.cron.pane.history.is_some() && m.model.settled());
        draw(cx);
        crate::shot::finish_frames(cx);
        assert_eq!(
            cx.debug_bounds("form-dialog").unwrap().size.width,
            px(ui::FORM_LARGE * s.root.read_with(cx, |r, _| r.theme().metrics.scale))
        );
        cx.update(|w, cx| w.right_click(("cron-backup", 0usize), cx));
        draw(cx);
        cx.update(|w, cx| w.click("history-restore", cx));
        draw(cx);
        cx.update(|w, cx| w.click("dialog-cancel", cx));
        crate::shot::finish_frames(cx);
        s.wait(cx, |m| m.cron.question.is_none() && m.cron.pane.history.is_some());
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn cron_delete_and_rollback_confirm(cx: &mut TestAppContext) {
        let (s, cx) = Scene::ready(cx, 0, ManageSection::Cron);
        s.store.update(cx, |m, cx| {
            let Some(ScheduleJob::Cron(source, e)) = m.cron.pane.job.clone() else {
                panic!()
            };
            cron_sheets::ask(m, Question::Delete(source, e), cx);
        });
        draw(cx);
        cx.update(|w, cx| w.click("dialog-confirm", cx));
        crate::shot::finish_frames(cx);
        s.wait(cx, |m| m.count(ManageSection::Cron) == Some(11) && m.model.settled());
        s.store.update(cx, |m, cx| history(m, CronSource::User, cx));
        s.wait(cx, |m| m.cron.pane.history.is_some() && m.model.settled());
        draw(cx);
        cx.update(|w, cx| w.click(("restore", 0usize), cx));
        draw(cx);
        assert_eq!(s.store.read_with(cx, |m, _| m.count(ManageSection::Cron)), Some(11));
        cx.update(|w, cx| w.click("dialog-confirm", cx));
        crate::shot::finish_frames(cx);
        s.wait(cx, |m| m.count(ManageSection::Cron) == Some(12) && m.cron.pane.history.is_none());
        shutdown(&s.root, cx)
    }
}
