//! Mirrors RokanViews/Ai/AiCalls.swift. The filtered index and the underlying
//! records have independent versions. Only mounted rows own argument previews.
use super::*;
use std::cell::RefCell;

#[derive(Default)]
pub(super) struct History {
    records: Vec<CallRow>,
    indices: RefCell<ui::paged::PagedRows<u32>>,
    denied: Vec<usize>,
    counts: HashMap<String, usize>,
    hosts: HashSet<String>,
}
impl History {
    pub fn count(&self, id: &str) -> usize {
        self.counts.get(id).copied().unwrap_or_default()
    }
    pub fn update(&mut self, model: &AiModel, old: &AiSnapshot, next: &AiSnapshot) -> bool {
        self.indices.get_mut().update(next.history_version, next.count, vec![]);
        if old.records_version == next.records_version {
            return true;
        }
        let table = &next.record_table;
        let mut changed = Vec::new();
        for (n, stamp) in table.blocks.iter().enumerate() {
            if old.record_table.blocks.get(n) == Some(stamp) {
                continue;
            }
            let offset = n as u32 * table.block_size;
            let page = model.call_rows(offset, table.block_size, 0);
            if page.records_version != next.records_version {
                return false;
            }
            changed.push((offset, page.records.unwrap_or_default()));
        }
        self.records.truncate(table.count as usize);
        for (offset, records) in changed {
            let end = self.records.len().min((offset + table.block_size) as usize);
            self.records.splice(offset as usize..end, records);
        }
        self.denied.clear();
        self.counts.clear();
        self.hosts.clear();
        for (i, r) in self.records.iter().enumerate() {
            if r.result == CallResult::Denied {
                self.denied.push(i)
            }
            if let Some(id) = &r.key_id {
                *self.counts.entry(id.clone()).or_default() += 1
            }
            if let Some(id) = &r.connection_id {
                self.hosts.insert(id.clone());
            }
        }
        true
    }
}
struct Calls {
    store: Entity<Store>,
    compact: bool,
    denied: bool,
}
pub(super) fn view(store: Entity<Store>, compact: bool, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        observe(&store, cx);
        Calls { store, compact, denied: false }
    })
    .into()
}
const RESULTS: [(CallResult, &str); 6] = [
    (CallResult::Completed, "ui-ai-completed"),
    (CallResult::Denied, "ui-ai-denied"),
    (CallResult::TimedOut, "ui-ai-timeout"),
    (CallResult::Cancelled, "ui-ai-cancelled"),
    (CallResult::RemoteStateUnknown, "ui-ai-unknown"),
    (CallResult::Failed, "ui-ai-failed"),
];
fn filters(ai: &AiStore, names: &keys::Names, theme: &Theme) -> Div {
    let all = |key| ui::Choice::new(format!("{} · {}", t(key), t("ui-ai-all")));
    let filter = |key, parties: Vec<CallParty>, selection: &Option<String>, host| {
        let selected = parties.iter().position(|party| Some(&party.id) == selection.as_ref()).map_or(0, |i| i + 1);
        let choices = std::iter::once(all(key))
            .chain(parties.iter().map(|party| ui::Choice::new(party.name.clone())))
            .collect();
        let model = ai.model.clone();
        div().flex_1().min_w_0().child(ui::dropdown(t(key), choices, selected, theme, move |i, _, _| {
            let value = i.checked_sub(1).map(|n| parties[n].id.clone());
            let mut f = model.state().filter;
            if host {
                f.connection_id = value
            } else {
                f.key_id = value
            }
            model.set_filter(f)
        }))
    };
    let f = &ai.state.filter;
    let model = ai.model.clone();
    line(theme)
        .h(px(theme.metrics.h44))
        .gap(px(theme.metrics.spacing[1]))
        .child(filter("ui-ai-key", parties(ai.history.counts.keys(), |id| key_name(ai, id)), &f.key_id, false))
        .child(filter(
            "ui-ai-host",
            parties(ai.history.hosts.iter(), |id| names.host(id)),
            &f.connection_id,
            true,
        ))
        .child(
            div().flex_1().min_w_0().child(ui::dropdown(
                t("ui-ai-result"),
                std::iter::once(all("ui-ai-result"))
                    .chain(RESULTS.iter().map(|(_, key)| ui::Choice::new(t(key))))
                    .collect(),
                RESULTS.iter().position(|(r, _)| Some(*r) == f.result).map_or(0, |i| i + 1),
                theme,
                move |i, _, _| {
                    model.set_filter(CallFilter {
                        result: i.checked_sub(1).map(|n| RESULTS[n].0),
                        ..model.state().filter
                    })
                },
            )),
        )
}
fn key_name(ai: &AiStore, id: &str) -> String {
    ai.catalog.keys.iter().find(|k| k.id == id).map_or_else(|| id.to_owned(), |k| k.name.clone())
}
fn columns(values: [String; 7], alert: bool, help: Option<&str>, header: bool, theme: &Theme) -> Div {
    let m = &theme.metrics;
    ui::panel_table_row(header, false, theme)
        .when(header, |e| e.border_t(px(m.separator)))
        .h(px(if header { m.h28 } else { m.h32 }))
        .children(values.into_iter().enumerate().map(|(i, v)| {
            let width = [5., 4., 4., 3., 0., 5., 2.][i] * m.spacing[6];
            div()
                .truncate()
                .when(i == 4, |e| e.flex_1().min_w_0().when(!header, |e| e.font_family(theme.terminal_family.clone())))
                .when(i != 4, |e| e.w(px(width)))
                .when(i == 6, |e| e.text_right())
                .when(i == 5 && !header, |e| e.text_color(theme.color(if alert { TextAlert } else { TextSecondary })))
                .map(|e| match help.filter(|_| i == 5) {
                    Some(help) => e.child(ui::tooltip("result-tip", t(help), v, theme)),
                    None => e.child(v),
                })
        }))
}
struct Row {
    store: Entity<Store>,
    index: usize,
    host: String,
    display: Option<CallDisplay>,
}
impl Render for Row {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let ai = s.features.ai.read(cx);
        let Some(r) = ai.history.records.get(self.index) else {
            return div().into_any_element();
        };
        let d = self.display.as_ref();
        let values = [
            time(r.at, true),
            r.key_id.as_deref().map_or_else(|| "—".into(), |id| key_name(ai, id)),
            self.host.clone(),
            d.map(|d| d.tool.clone()).unwrap_or_default(),
            d.map(|d| d.arguments.clone()).unwrap_or_default(),
            d.map(|d| d.summary.clone()).unwrap_or_default(),
            d.map(|d| d.duration.clone()).unwrap_or_default(),
        ];
        let help = match r.result {
            CallResult::Denied => Some("ui-tip-call-denied"),
            CallResult::RemoteStateUnknown => Some("ui-tip-call-unknown"),
            _ => None,
        };
        let id = r.id.clone();
        let store = self.store.clone();
        let theme = s.theme();
        ui::control(("ai-call", self.index), values.join(" "), theme)
            .w_full()
            .h(px(theme.metrics.h32))
            .child(columns(values, d.is_some_and(|d| d.alert), help, false, theme))
            .on_click(move |_, w, cx| {
                let request = store.read(cx).core().ai().show_arguments(id.clone());
                sheets::open(store.clone(), request, w, cx)
            })
            .into_any_element()
    }
}
impl Render for Calls {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let theme = s.theme();
        let ai = s.features.ai.read(cx);
        let m = &theme.metrics;
        let model = ai.model.clone();
        let names = keys::Names::new(s);
        let compact = self.compact;
        let denied = self.denied;
        let mut top = ui::panel_header(theme)
            .h(px(if compact { m.h32 } else { m.h44 }))
            .child(
                div()
                    .text_size(px(if compact { m.body } else { m.title }))
                    .font_weight(ui::SEMIBOLD)
                    .child(t("ui-ai-calls")),
            )
            .child(cell(t("ui-ai-note")).text_size(px(m.caption)).text_color(theme.color(TextTertiary)));
        let count = if compact {
            top = top.pr(px(m.spacing[0] + 2. * (m.h24 + m.spacing[1]))).child(ui::seg_control(
                "ai-recent",
                vec![
                    ui::Choice::new(t("ui-ai-all")),
                    ui::Choice::new(t("ui-ai-denied")).detail(ai.history.denied.len().to_string()),
                ],
                denied as usize,
                Compact,
                theme,
                cx.listener(|s, v, _, cx| {
                    s.denied = *v == 1;
                    cx.notify()
                }),
            ));
            if denied { ai.history.denied.len() } else { ai.history.records.len() }
        } else {
            top = top.child(
                button("ai-clear", "ui-ai-clear")
                    .disabled(ai.history.records.is_empty())
                    .on_click(|_, w, cx| prompt::ask(AiQuestion::Clear, w, cx).detach())
                    .build(theme),
            );
            ai.state.count as usize
        };
        let store = self.store.clone();
        let filter_bar = (!compact).then(|| filters(ai, &names, theme));
        let lang = rokan_app::i18n::current();
        let version = gpui_kit::SharedString::from(format!(
            "ai-{}-{lang}-{}",
            ai.model.display_epoch().unwrap_or_default(),
            ai.state.records_version
        ));
        let list = ui::uniform_list("ai-calls-list", count, move |range, w, cx| {
            range
                .filter_map(|i| {
                    let ai = store.read(cx).features.ai.read(cx);
                    let history = &ai.history;
                    let index = if compact {
                        if denied { *history.denied.get(i)? } else { i }
                    } else {
                        *history.indices.borrow_mut().row(i as u32, |start, n| {
                            let page = ai.model.call_rows(start, n, ai.state.records_version);
                            (page.version, page.indices)
                        })? as usize
                    };
                    let feature = store.read(cx).features.ai.clone();
                    history.records.get(index)?;
                    let model = ai.model.clone();
                    let epoch = model.display_epoch()?;
                    let key = gpui_kit::ElementId::NamedInteger(version.clone(), index as u64);

                    Some(w.use_keyed_state(key, cx, |_, cx: &mut Context<Row>| {
                        let lang = lang.clone();
                        let row = feature.read(cx).history.records[index].clone();
                        let host = row.connection_id.as_deref().map_or_else(|| "—".into(), |id| names.host(id));
                        cx.spawn(async move |weak, cx| {
                            if let Ok(d) = model.call_display(row).await
                                && model.display_epoch() == Some(epoch)
                                && lang == rokan_app::i18n::current()
                            {
                                let _ = weak.update(cx, |s, cx| {
                                    s.display = Some(d);
                                    cx.notify()
                                });
                            }
                        })
                        .detach();
                        Row {
                            store: store.clone(),
                            index,
                            host,
                            display: None,
                        }
                    }))
                })
                .collect()
        })
        .min_h_0()
        .flex_1()
        .w_full();
        column(theme)
            .debug_selector(move || if compact { "ai-history".into() } else { "ai-calls".into() })
            .child(
                top.child(
                    ui::icon_button(t("ui-files-refresh"), Glyph::ArrowClockwise, ui::IconButtonSize::Inline)
                        .animate_icon()
                        .on_click(move |_, _, cx| run(Some(model.reload(false)), cx))
                        .build(theme),
                ),
            )
            .children(filter_bar)
            .child(columns(
                [
                    "ui-ai-time",
                    "ui-ai-key",
                    "ui-ai-host",
                    "ui-ai-tool",
                    "ui-ai-args",
                    "ui-ai-result",
                    "ui-ai-duration",
                ]
                .map(t),
                false,
                None,
                true,
                theme,
            ))
            .when(count == 0, |e| e.child(line(theme).child(t("ui-ai-empty"))))
            .child(list)
    }
}
