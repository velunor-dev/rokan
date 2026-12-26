//! Mirrors RokanViews/Containers/ContainerConsole.swift. Bind stream and Compose text to the mounted view.
//! The core publishes UTF-16 level offsets. Only visible rows convert them to byte offsets.
use super::*;
use ContainerConsole::*;
use gpui_kit::UniformListScrollHandle;
use rokan_app::text::TextQuery;
pub struct Console(pub Entity<Store>);
struct Session {
    search: Entity<InputState>,
    query: gpui_kit::SharedString,
    filter: std::cell::RefCell<Filter>,
    level: Option<LogLevel>,
    scroll: UniformListScrollHandle,
    last: Option<(u64, u64)>,
}
#[derive(Default)]
struct Filter {
    indices: std::collections::VecDeque<u64>,
    stream: u64,
    next: u64,
    level: Option<LogLevel>,
    query: gpui_kit::SharedString,
    #[cfg(test)]
    scanned: usize,
}
impl Filter {
    fn update(&mut self, logs: &LogsSnapshot, level: Option<LogLevel>, query: gpui_kit::SharedString) {
        if self.stream != logs.stream || self.next > logs.next || self.level != level || self.query != query {
            self.indices.clear();
            self.stream = logs.stream;
            self.next = logs.first;
            self.level = level;
            self.query = query;
        }
        while self.indices.front().is_some_and(|i| *i < logs.first) {
            self.indices.pop_front();
        }
        let first = self.next.max(logs.first);
        if first == logs.next {
            return;
        }
        let lines = &logs.lines[(first - logs.first) as usize..];
        #[cfg(test)]
        {
            self.scanned += lines.len();
        }
        self.indices.extend(matching(lines, level, &self.query).map(|(i, _)| first + i as u64));
        self.next = logs.next;
    }
}
#[test]
fn log_filter_scans_only_new_lines() {
    let line = |text: &str| LogLine {
        text: text.into(),
        level: LogLevel::Info,
        tone: LogTone::Normal,
        level_start: 0,
        level_length: 0,
    };
    let mut logs = LogsSnapshot {
        stream: 1,
        lines: vec![line("Hi"), line("hi"), line("bye")],
        next: 3,
        ..Default::default()
    };
    let mut f = Filter::default();
    for _ in 0..2 {
        f.update(&logs, None, "HI".into())
    }
    assert_eq!(f.indices, [0, 1]);
    assert_eq!(f.scanned, 3);
    logs.first = 1;
    logs.next = 4;
    logs.lines.remove(0);
    logs.lines.push(line("hi"));
    f.update(&logs, None, "HI".into());
    assert_eq!(f.indices, [1, 3]);
    assert_eq!(f.scanned, 4);
    f.update(&logs, Some(LogLevel::Info), "".into());
    assert_eq!(f.indices, [1, 2, 3]);
    assert_eq!(f.scanned, 7);
    logs.stream = 2;
    f.update(&logs, Some(LogLevel::Info), "".into());
    assert_eq!(f.scanned, 10);
    let lines = [line("Café"), line("cafe"), line("caffe")];
    assert_eq!(matching(&lines, None, "cafe").map(|(i, _)| i).collect::<Vec<_>>(), [0, 1]);
}
fn matching<'a>(lines: &'a [LogLine], level: Option<LogLevel>, query: &str) -> impl Iterator<Item = (usize, &'a LogLine)> {
    let query = TextQuery::new(query);
    lines
        .iter()
        .enumerate()
        .filter(move |(_, line)| level.is_none_or(|v| line.level == v) && query.matches(&line.text))
}
fn save(store: Entity<ContainersStore>, stream: u64, level: Option<LogLevel>, query: &str, cx: &mut App) {
    let c = store.read(cx);
    if c.logs.stream != stream || !c.polling() {
        return;
    }
    let version = c.snapshot.disclosure_version;
    let text = matching(&c.logs.lines, level, query)
        .map(|(_, line)| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let path = cx.prompt_for_new_path(std::path::Path::new(""), Some("docker.log"));
    cx.spawn(async move |cx| {
        let result = path.await;
        let Some(model) = store.read_with(cx, |c, _| {
            (c.snapshot.disclosure_version == version && c.logs.stream == stream && c.polling()).then(|| c.model.clone())
        }) else {
            return;
        };
        let failed = match result {
            Ok(Ok(Some(path))) => cx.background_executor().spawn(async move { std::fs::write(path, text).is_err() }).await,
            Ok(Ok(None)) => false,
            _ => true,
        };
        if failed {
            model.set_error(Some(t("ui-log-export-failed")), version)
        }
    })
    .detach()
}
fn log_line(line: &LogLine, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let ink = theme.color(match line.tone {
        LogTone::Alert => TextAlert,
        LogTone::Warning => StatusWarn,
        LogTone::Muted => TextTertiary,
        LogTone::Normal => Text,
    });
    let row = div().h(px(m.h20)).flex().items_center().truncate();
    let text = &line.text;
    if line.level_length > 0 {
        let offset = line.level_start as usize;
        let start = if text.get(..offset).is_some_and(str::is_ascii) {
            offset
        } else {
            let mut n = 0;
            text.chars()
                .take_while(|ch| {
                    n += ch.len_utf16();
                    n <= offset
                })
                .map(char::len_utf8)
                .sum()
        };
        if let Some(word) = text.get(start..start + line.level_length as usize) {
            let before = &text[..start];
            let rest = &text[start + word.len()..];
            if let Some(time) = display::log_time(before)
                && rest.starts_with(char::is_whitespace)
            {
                return row
                    .gap(px(m.spacing[2]))
                    .child(div().text_color(theme.color(TextSecondary)).child(time.to_owned()))
                    .child(div().w(px(m.h56)).text_color(ink).child(word.to_owned()))
                    .child(rest.trim_start().to_owned());
            }
            return row
                .child(before.to_owned())
                .child(div().text_color(ink).child(word.to_owned()))
                .child(rest.to_owned());
        }
    }
    row.text_color(ink).child(text.clone())
}
fn logs(heading: Div, store: Entity<ContainersStore>, session: Entity<Session>, fade: f32, root: &Entity<Store>, cx: &mut App) -> Div {
    let c = store.read(cx);
    let s = session.read(cx);
    let logs = &c.logs;
    let stream = logs.stream;
    let level = s.level;
    let filtered = level.is_some() || !s.query.is_empty();
    let count = if filtered {
        let mut filter = s.filter.borrow_mut();
        filter.update(logs, level, s.query.clone());
        filter.indices.len()
    } else {
        logs.lines.len()
    };
    let query = s.query.clone();
    let rows = session.clone();
    let levels = [
        None,
        Some(LogLevel::Info),
        Some(LogLevel::Warn),
        Some(LogLevel::Error),
        Some(LogLevel::Debug),
        Some(LogLevel::Other),
    ];
    let selected = levels.iter().position(|l| *l == s.level).unwrap_or_default();
    let labels = [
        t("ui-container-levels"),
        "INFO".into(),
        "WARN".into(),
        "ERROR".into(),
        "DEBUG".into(),
        "OTHER".into(),
    ];
    let menu = levels
        .into_iter()
        .enumerate()
        .map(|(i, value)| {
            let session = session.clone();
            ui::MenuItem::choice(labels[i].clone(), i == selected, move |_, cx| {
                session.update(cx, |s, cx| {
                    s.level = value;
                    cx.notify()
                })
            })
        })
        .collect();
    let theme = root.read(cx).theme();
    let m = &theme.metrics;
    let following = logs.following;
    let end = following.then_some((logs.stream, logs.next));
    let change = end != s.last;
    let scroll = s.scroll.clone();
    let follow = store.clone();
    let export = store.clone();
    let list = store.clone();
    let root = root.clone();
    let tools = div()
        .flex()
        .items_center()
        .min_w_0()
        .h(px(m.h40))
        .gap(px(m.spacing[2]))
        .child(
            div()
                .debug_selector(|| "container-log-search".into())
                .w(px(m.h40 * 4.))
                .child(ui::text_input(&s.search, theme).icon(Glyph::MagnifyingGlass).filled()),
        )
        .child(
            ui::menu(menu).selected(selected).build(
                "log-level",
                ui::control("levels", labels[selected].clone(), theme)
                    .gap(px(m.spacing[0]))
                    .child(labels[selected].clone())
                    .child(icon(Glyph::CaretDown, px(m.icon_small), theme.color(Icon))),
                theme,
            ),
        )
        .child(div().flex_1())
        .child(
            ui::button(t("ui-container-follow"), Secondary, Compact)
                .on(following)
                .on_click(move |_, _, cx| {
                    follow.update(cx, |s, cx| {
                        s.model.set_following(!following);
                        s.read_logs(cx)
                    })
                })
                .build(theme),
        )
        .child(
            ui::icon_button(t("ui-save"), Glyph::DownloadSimple, ui::IconButtonSize::Inline)
                .id("save-logs")
                .look(ui::IconLook::Bare)
                .disabled(count == 0)
                .on_click(move |_, _, cx| save(export.clone(), stream, level, &query, cx))
                .build(theme),
        );
    let n = count + usize::from(logs.ended.is_some());
    let lines = ui::output_view::rows("container-logs", n, &scroll, change && following, move |range, _, cx| {
        let theme = root.read(cx).theme();
        let logs = &list.read(cx).logs;
        let filter = rows.read(cx).filter.borrow();
        range
            .map(|i| {
                if i < count
                    && let Some(line) = logs.lines.get(if filtered { (filter.indices[i] - logs.first) as usize } else { i })
                {
                    log_line(line, theme)
                } else {
                    div().h(px(theme.metrics.h20)).child(logs.ended.clone().unwrap_or_default())
                }
            })
            .collect::<Vec<_>>()
    });
    let header = ui::panel_header(theme)
        .h_auto()
        .pr(px(m.h40 * 2.))
        .flex_wrap()
        .gap_0()
        .child(heading.flex_auto().min_w_0().pr(px(m.spacing[2])))
        .child(tools);
    let view = div().size_full().flex().flex_col().child(header).child(
        div()
            .flex_1()
            .min_h_0()
            .opacity(fade)
            .bg(theme.color(Terminal))
            .px(px(m.spacing[2]))
            .font_family(theme.terminal_family.clone())
            .text_size(px(m.caption))
            .child(lines),
    );
    if change {
        session.update(cx, |s, _| s.last = end);
    }
    view
}
impl Render for Console {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.0.read(cx).features.containers.clone();
        let session = w.use_keyed_state("container-console-mount", cx, |w, cx: &mut Context<Session>| {
            store.update(cx, |c, cx| {
                c.mounted = true;
                c.stream(cx)
            });
            let weak = store.downgrade();
            cx.on_release(move |_, cx| {
                let _ = weak.update(cx, |c, cx| {
                    c.mounted = false;
                    c.stream(cx)
                });
            })
            .detach();
            let key = t("ui-container-search-logs");
            let search = ui::input_state(key.clone(), key, false, w, cx);
            cx.subscribe(&search, |s, input, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    s.query = ui::input_value(&input, cx);
                    cx.notify()
                }
            })
            .detach();
            Session {
                search,
                query: Default::default(),
                filter: Default::default(),
                level: None,
                scroll: Default::default(),
                last: None,
            }
        });
        let (tab, motion) = (store.read(cx).snapshot.console, self.0.read(cx).theme().motion);
        let fade = ui::motion::swap("container-console", tab, motion, w, cx);
        let c = store.read(cx);
        let state = &c.snapshot;
        let theme = self.0.read(cx).theme();
        let m = &theme.metrics;
        let project = state
            .selected_row
            .as_ref()
            .and_then(|v| v.project.clone())
            .filter(|_| state.compose_issue.is_none());
        let details = state.details.as_ref();
        let model = c.model.clone();
        let choices = vec![
            ui::Choice::new(t("ui-container-logs")),
            ui::Choice::new(t("ui-container-env")).detail(details.map_or(0, |d| d.env_keys.len()).to_string()),
            ui::Choice::new(t("ui-container-mounts")).detail(details.map_or(0, |d| d.mounts.len()).to_string()),
            ui::Choice::new(t("ui-container-compose")).disabled(project.is_none()),
        ];
        let tabs = tabs("container-console-tabs", choices, tab as usize, theme, move |i| {
            model.set_console([Logs, Environment, Mounts, Compose][i])
        });
        let heading = div().flex().items_center().h(px(m.h40)).gap(px(m.spacing[1])).child(tabs).child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(theme.color(TextSecondary))
                .child(state.selected_row.as_ref().map(|v| v.name.clone()).unwrap_or_default()),
        );
        let header = ui::panel_header(theme).h(px(m.h40)).pr(px(m.h28 * 2.));
        let body = ui::scroll("console-output", div(), ui::ScrollAxis::Both)
            .flex_1()
            .min_h_0()
            .px(px(m.spacing[2]))
            .opacity(fade)
            .font_family(theme.terminal_family.clone());
        let body = match tab {
            Logs => return logs(heading, store, session, fade, &self.0, cx),
            Environment => body.children(details.into_iter().flat_map(|d| &d.env_keys).enumerate().map(|(i, key)| {
                let shown = c.revealed.get(key);
                let (label, icon_name) = if shown.is_some() {
                    ("ui-container-hide", Glyph::EyeSlash)
                } else {
                    ("ui-container-reveal", Glyph::Eye)
                };
                let store = store.clone();
                let k = key.clone();
                div()
                    .id(("env", i))
                    .flex()
                    .items_center()
                    .h(px(m.h28))
                    .child(div().flex_1().truncate().child(key.clone()))
                    .child(div().flex_1().truncate().child(shown.cloned().unwrap_or_else(|| "••••••••".into())))
                    .child(
                        ui::icon_button(format!("{} {key}", t(label)), icon_name, ui::IconButtonSize::Inline)
                            .id("env-toggle")
                            .look(ui::IconLook::Bare)
                            .on_click(move |_, _, cx| store.update(cx, |s, cx| s.toggle(&k, cx)))
                            .build(theme),
                    )
            })),
            Mounts => body.child(inspector::mounts(details.map_or(&[], |d| d.mounts.as_slice()), theme)),
            Compose => {
                let version = state.disclosure_version;
                let model = c.model.clone();
                let content = w.use_keyed_state(("compose", version as usize), cx, |_, cx: &mut Context<String>| {
                    if let Some(name) = project {
                        cx.spawn(async move |weak, cx| {
                            let text = model.compose_file(name).await.unwrap_or_else(|e| e.to_string());
                            let _ = weak.update(cx, |s, cx| {
                                *s = text;
                                cx.notify()
                            });
                        })
                        .detach()
                    }
                    String::new()
                });
                body.child(base::SelectableText::new("compose-text", content.read(cx).clone()))
            }
        };
        div().size_full().flex().flex_col().child(header.child(heading.w_full())).child(body)
    }
}
