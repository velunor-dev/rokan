//! Mirrors RokanViews/Bench/BenchCompare.swift. Ineligible records stay visible and never enter reports.
use super::*;
pub struct Candidates {
    shown: BenchComparison,
    table: Vec<BenchRow>,
}
impl Candidates {
    pub fn new(model: &Bench, id: &str) -> Self {
        let mut candidates = Self {
            shown: model.compare(id.into()),
            table: vec![],
        };
        candidates.table = model.table(candidates.ids());
        candidates
    }
    pub fn ids(&self) -> Vec<i64> {
        self.shown.hosts.iter().filter(|h| h.chosen).filter_map(|h| h.record).collect()
    }
    pub fn body(&self, theme: &Theme, cx: &Context<flow::Flow>) -> Div {
        let m = &theme.metrics;
        let chosen: Vec<_> = self.shown.hosts.iter().filter(|h| h.chosen).map(|h| h.name.clone()).collect();
        let table = div()
            .w(px(m.spacing[4] * (8. + 7. * chosen.len() as f32).max(30.)))
            .child(result::row(t("ui-bench-item"), chosen, true, false, theme))
            .children(self.table.iter().map(|r| result::row(r.label.clone(), r.values.clone(), false, false, theme)));
        let n = self.table.len() + 1;
        let owner = cx.entity();
        let stride = m.h44 + m.spacing[0];
        let choices = ui::uniform_list("bench-candidates", self.shown.hosts.len(), move |range, _, cx| {
            let flow = owner.read(cx);
            let theme = flow.root.read(cx).theme();
            range
                .map(|i| {
                    let host = &flow.candidates.as_ref().unwrap().shown.hosts[i];
                    let owner = owner.clone();
                    let state = if host.record.is_some() {
                        ui::ButtonState::Normal
                    } else {
                        ui::ButtonState::Disabled
                    };
                    div()
                        .id(("candidate", i))
                        .debug_selector(move || format!("bench-candidate-{i}"))
                        .h(px(stride))
                        .overflow_hidden()
                        .child(
                            ui::detail_checkbox(host.name.clone(), host.detail.clone(), host.chosen, state, theme).on_change(move |_, _, _, cx| {
                                owner.update(cx, |s, cx| {
                                    let model = s.root.read(cx).core().bench();
                                    let candidates = s.candidates.as_mut().unwrap();
                                    let host = &mut candidates.shown.hosts[i];
                                    host.chosen = !host.chosen;
                                    candidates.table = model.table(candidates.ids());
                                    cx.notify()
                                })
                            }),
                        )
                })
                .collect()
        })
        .w(px(10. * m.spacing[4]))
        .h(px(6. * stride))
        .flex_none();
        let right = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[2]))
            .min_w_0()
            .flex_1()
            .text_size(px(m.caption))
            .text_color(theme.color(TextSecondary))
            .child(ui::scroll("bench-comparison", div().h(px(m.h32 * n.min(13) as f32)), ui::ScrollAxis::Both).child(table))
            .children(self.shown.notes.iter().map(|note| div().child(note.clone())));
        div().flex().items_start().gap(px(m.spacing[5])).child(choices).child(right)
    }
}
