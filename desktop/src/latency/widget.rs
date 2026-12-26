//! What the latency widget of the monitor shows: the delay from this computer, which stays the present widget, or one
//! target of the host with the chart of its last hour.
use super::{chart::*, *};
use rokan_app::monitor::widget_title;

pub(crate) struct Source {
    latency: Arc<Latency>,
    connection: String,
    shown: LatencySource,
    chart: Entity<Chart>,
    pub(super) menu_sample: Option<Rc<ui::MenuSample>>,
}

impl Source {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let latency = store.read(cx).core().latency();
        let pulse = store.read(cx).pulse(ModelId::Latency).clone();
        cx.observe(&pulse, |s, _, cx| s.refresh(cx)).detach();
        let read: Read = |latency, spot, point| latency.hover_source(spot.from.clone(), point);
        Self {
            chart: cx.new(|cx| Chart::new(store, Panel, read, cx)),
            latency,
            connection: String::new(),
            shown: LatencySource::default(),
            menu_sample: None,
        }
    }

    pub fn follow(&mut self, connection: &str, cx: &mut Context<Self>) {
        if self.connection != connection {
            self.connection = connection.into();
            self.refresh(cx)
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let shown = self.latency.source(self.connection.clone());
        if self.shown == shown {
            return;
        }
        if let Some(data) = &shown.chart {
            let spot = Spot {
                from: self.connection.clone(),
                name: shown.name.clone(),
            };
            self.chart.update(cx, |chart, cx| chart.show(spot, data, cx))
        }
        self.shown = shown;
        cx.notify()
    }

    pub fn chart(&self) -> Option<Entity<Chart>> {
        self.shown.id.map(|_| self.chart.clone())
    }

    pub fn values(&self, theme: &Theme) -> impl Iterator<Item = Div> + use<> {
        let value = |value: &LatencyValue, plain| {
            div()
                .flex_none()
                .font_features(ui::numeric())
                .text_color(theme.color(ui::chart::tone(value.tone, plain)))
                .child(value.text.clone())
        };
        let shown = &self.shown;
        let delay = shown.delay.as_ref().map(|delay| value(delay, TextSecondary));
        delay.into_iter().chain(shown.loss.as_ref().map(|loss| value(loss, TextSecondary)))
    }

    pub fn menu(&self, theme: &Theme) -> Option<ui::ActionMenu> {
        let m = &theme.metrics;
        let shown = &self.shown;
        if shown.targets.is_empty() {
            return None;
        }
        let pick = |name: &str, id: Option<u32>| {
            let (latency, connection) = (self.latency.clone(), self.connection.clone());
            ui::MenuItem::choice(name.to_owned(), shown.id == id, move |_, _| latency.set_source(connection.clone(), id))
        };
        let mut items = vec![pick(&shown.local, None), ui::MenuItem::header(shown.heading.clone())];
        items.extend(shown.targets.iter().map(|target| pick(&target.name, Some(target.id))));
        let selected = shown.targets.iter().position(|target| shown.id == Some(target.id)).map_or(0, |i| i + 2);
        let trigger = ui::control("latency-source", spoken([widget_title("latency").as_str(), &shown.name]), theme)
            .h(px(m.h24))
            .max_w(px(m.sidebar_width / 2.))
            .gap(px(m.spacing[1]))
            .text_size(px(m.caption))
            .child(div().min_w_0().truncate().child(shown.name.clone()))
            .child(icon(Glyph::CaretDown, px(m.icon_small), theme.color(Icon)).flex_none());
        let mut menu = ui::menu(items).selected(selected).action("latency-source-menu", trigger, theme);
        menu.sample = self.menu_sample.clone();
        Some(menu)
    }
}
