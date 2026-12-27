//! Mirrors AppearanceSection.swift. Cache installed families for the lifetime of the view.
use super::*;
use rokan_app::{settings::ReduceMotion, theme::Density};
pub(super) const SECTION: Section = Section {
    id: "settings-appearance",
    title: "ui-settings-appearance",
    view: SettingsView::appearance,
};

impl SettingsView {
    pub(super) fn set_theme(&mut self, value: String, cx: &mut Context<Self>) {
        self.pick("ui-theme", value, cx, async |m, v| m.set_theme(v).await)
    }

    pub(super) fn font_picker(&mut self, terminal: bool, w: &Window, cx: &Context<Self>) -> AnyElement {
        if self.fonts.is_empty() {
            let mut names = w.text_system().all_font_names();
            names.retain(|name| !name.starts_with('.'));
            names.sort_unstable();
            names.dedup();
            names.insert(0, String::new());
            self.fonts = names.into();
        }
        if terminal && self.mono.is_empty() {
            let text = w.text_system();
            self.mono = self
                .fonts
                .iter()
                .skip(1)
                .filter(|name| {
                    let family = text.resolve_font(&gpui_kit::font((*name).clone()));
                    let width = |c| text.advance(family, px(12.), c).ok().map(|a| a.width);
                    width('i').is_some_and(|i| Some(i) == width('W') && Some(i) == width('0'))
                })
                .cloned()
                .collect::<Vec<_>>()
                .into();
        }
        let p = self.store.read(cx).settings();
        let (id, saved) = if terminal {
            ("ui-terminal-font", &p.terminal_font)
        } else {
            ("ui-ui-font", &p.ui_font)
        };
        let current = self.pending::<String>(id).unwrap_or(saved).clone();
        let names = if terminal { &mut self.mono } else { &mut self.fonts };
        let selected = names.binary_search(&current).unwrap_or_else(|i| {
            std::rc::Rc::make_mut(names).insert(i, current.clone());
            i
        });
        let names = names.clone();
        let name = |value: &String| if value.is_empty() { t("ui-ui-font-system") } else { value.clone() };
        let trigger = ui::dropdown_trigger(t(id).into(), Some(&ui::Choice::new(name(&current))), false, self.theme(cx));
        let change = std::rc::Rc::new(cx.listener(move |s, v: &String, _, cx| {
            s.pick(
                id,
                v.clone(),
                cx,
                async move |m, v| if terminal { m.set_terminal_font(v).await } else { m.set_ui_font(v).await },
            )
        }));
        ui::deferred_menu(id, trigger, selected, self.store.clone(), cx, move || {
            names
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    let change = change.clone();
                    let list = names.clone();
                    ui::MenuItem::choice(name(n), i == selected, move |w, cx| change(&list[i], w, cx))
                })
                .collect()
        })
        .into_any_element()
    }

    fn scale_slider(&self, scale: u32, w: &mut Window, cx: &mut Context<Self>) -> Div {
        use base::slider::{Slider, SliderEvent, SliderIndicator, SliderState, SliderThumb, SliderTrack};
        let view = cx.weak_entity();
        let range = rokan_app::settings::number_range(rokan_app::settings::NumberSetting::UiScale);
        let (min, max, step) = (range.min, range.max, range.step);
        let control = w.use_keyed_state("scale-slider", cx, move |_, cx| {
            let slider = cx.new(|_| SliderState::new().min(min as f32).max(max as f32).step(step as f32).default_value(scale as f32));
            cx.subscribe(&slider, move |_, _, event: &SliderEvent, cx| {
                let _ = view.update(cx, |s, cx| {
                    if let SliderEvent::Release(value) = event {
                        s.pick("ui-ui-scale", value.end() as u32, cx, async |m, v| m.set_ui_scale(v).await)
                    }
                    cx.notify();
                });
            })
            .detach();
            (slider, cx.focus_handle().tab_stop(true), scale)
        });
        if control.read(cx).2 != scale {
            control.update(cx, |(slider, _, previous), cx| {
                *previous = scale;
                if slider.read(cx).value().end() != scale as f32 {
                    slider.update(cx, |s, cx| s.set_value(scale as f32, w, cx));
                }
            });
        }
        let value = control.read(cx).0.read(cx).value().end();
        let position = ((value - min as f32) / (max - min) as f32).clamp(0., 1.);
        let (state, focus, _) = control.read(cx);
        let theme = self.theme(cx);
        let m = &theme.metrics;
        let width = m.scale_slider_width;
        let x = width * position;
        let thumb = m.spacing[3];
        let line = |width: f32, color| {
            div()
                .absolute()
                .top(px((thumb - m.accent_line) / 2.))
                .w(px(width))
                .h(px(m.accent_line))
                .rounded_full()
                .bg(theme.color(color))
        };
        let pointer_focus = focus.clone();
        let track = SliderTrack::new(state)
            .capture_any_mouse_down(move |event, w, cx| {
                if event.button == gpui_kit::MouseButton::Left {
                    pointer_focus.focus(w, cx);
                }
            })
            .relative()
            .size_full()
            .child(SliderIndicator::new(state).absolute().size_full())
            .child(line(width, Track))
            .child(line(x, ButtonPrimary))
            .children((min..=max).step_by(step as usize).map(|n| {
                div()
                    .absolute()
                    .left(px(width * (n - min) as f32 / (max - min) as f32 - thumb))
                    .w(px(thumb * 2.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(m.spacing[1]))
                    .child(
                        div()
                            .h(px(thumb))
                            .flex()
                            .items_center()
                            .child(div().h(px(m.spacing[2])).w(px(m.separator / w.scale_factor())).bg(theme.color(TextTertiary))),
                    )
                    .child(
                        div()
                            .text_size(px(m.caption))
                            .line_height(px(m.caption))
                            .font_family(theme.terminal_family.clone())
                            .text_color(theme.color(TextTertiary))
                            .when(n == value as u32, |d| d.font_weight(FontWeight::BOLD).text_color(theme.color(TextEmphasis)))
                            .child(n.to_string()),
                    )
            }))
            .child(
                SliderThumb::new(state)
                    .absolute()
                    .left(px(x - thumb / 2.))
                    .size(px(thumb))
                    .rounded_full()
                    .bg(theme.color(TextEmphasis))
                    .when(focus.is_focused(w) && ui::keyboard_focus(), |d| {
                        d.border(px(m.accent_line)).border_color(theme.color(StatusInfo))
                    }),
            );
        div().flex_none().child(
            Slider::new(state)
                .track_focus(focus)
                .accessibility_label(t("ui-ui-scale"))
                .w(px(width))
                .h(px(thumb + m.spacing[1] + m.caption + m.spacing[0]))
                .child(track),
        )
    }

    fn appearance(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.store.read(cx).settings();
        let scale = *self.pending("ui-ui-scale").unwrap_or(&p.ui_scale);
        let density = *self.pending("ui-density").unwrap_or(&p.density);
        let motion = *self.pending("ui-reduce-motion").unwrap_or(&p.reduce_motion);
        let scale = self.scale_slider(scale, w, cx);
        let density = self.segments(
            "ui-density",
            ["ui-density-compact", "ui-density-standard"].map(t).into(),
            density as usize,
            cx,
            |s, i, cx| s.pick("ui-density", [Density::Compact, Density::Standard][i], cx, async |m, v| m.set_density(v).await),
        );
        let motion = self.segments(
            "ui-reduce-motion",
            ["ui-reduce-motion-system", "ui-reduce-motion-on", "ui-reduce-motion-off"].map(t).into(),
            motion as usize,
            cx,
            |s, i, cx| {
                s.pick(
                    "ui-reduce-motion",
                    [ReduceMotion::System, ReduceMotion::On, ReduceMotion::Off][i],
                    cx,
                    async |m, v| m.set_reduce_motion(v).await,
                )
            },
        );
        let font = self.font_picker(false, w, cx);
        let store = self.store.read(cx);
        let theme = store.theme();
        let p = store.settings();
        let current = self.pending::<String>("ui-theme").unwrap_or(&p.theme);
        let choices = p
            .themes
            .iter()
            .map(|o| {
                ui::Choice::new(if o.valid {
                    o.title.clone()
                } else {
                    format!("{} · {}", o.title, t("ui-theme-invalid"))
                })
                .disabled(!o.valid)
                .group(o.group.clone())
            })
            .collect();
        let selected = p.themes.iter().position(|o| o.valid && o.name == *current).unwrap_or_default();
        let mut picker = ui::dropdown(
            t("ui-theme"),
            choices,
            selected,
            theme,
            cx.listener(|s, i: &usize, _, cx| s.set_theme(s.store.read(cx).settings().themes[*i].name.clone(), cx)),
        );
        picker.sample = self.theme_menu.clone();
        let mut hint = t("ui-ui-scale-hint");
        let keys = store
            .shortcuts()
            .iter()
            .filter(|s| matches!(s.action, ShortcutAction::ZoomIn | ShortcutAction::ZoomOut | ShortcutAction::ZoomReset) && !s.key.is_empty())
            .map(|s| crate::shortcuts::display(s, std::env::consts::OS))
            .collect::<Vec<_>>();
        if !keys.is_empty() {
            hint.push_str(" · ");
            hint.push_str(&keys.join(" / "))
        }
        let reset = ui::button(t("ui-settings-layout-reset"), ButtonKind::Secondary, ControlSize::Regular)
            .id("settings-layout-reset")
            .disabled(self.pending::<()>("ui-settings-layout-panels").is_some())
            .on_click(cx.listener(|s, _, _, cx| s.pick("ui-settings-layout-panels", (), cx, async |m, _| m.reset_layouts().wait().await)))
            .build(theme);
        let auto = self.toggle("ui-auto-collapse", p.auto_collapse, cx, |s, v, cx| {
            s.pick("ui-auto-collapse", v, cx, async |m, v| m.set_auto_collapse(v).await)
        });
        self.groups(cx)
            .when_some(p.themes_error.clone(), |e, msg| {
                e.child(div().text_color(theme.color(StatusWarn)).text_size(px(theme.metrics.caption)).child(msg))
            })
            .child(self.group(
                "ui-settings-interface",
                [
                    self.row("ui-theme", Some(t("ui-theme-hint")), picker, cx),
                    self.row("ui-ui-scale", Some(hint), scale, cx),
                    self.row("ui-density", None, density, cx),
                    self.row("ui-ui-font", None, font, cx),
                    self.row("ui-reduce-motion", Some(t("ui-reduce-motion-hint")), motion, cx),
                ],
                w,
                cx,
            ))
            .child(self.group(
                "ui-settings-layout",
                [
                    self.row("ui-settings-layout-panels", Some(t("ui-settings-layout-hint")), reset, cx),
                    self.row("ui-auto-collapse", Some(t("ui-auto-collapse-hint")), auto, cx),
                ],
                w,
                cx,
            ))
    }
}
