//! Play a single act per entry, ignoring repeat entries until it settles. GPUI transforms
//! around the centre, so compensate for the part's pivot before applying its translation.
use super::*;
use gpui_kit::{Hsla, Transformation, point, radians, size, svg};
use rokan_app::icon_motion::{IconFrame, IconPart};
use std::time::Instant;

fn sample(frames: &[IconFrame], time: f64) -> IconFrame {
    let i = frames.partition_point(|frame| frame.time <= time);
    if i == 0 {
        return frames[0];
    }
    let a = frames[i - 1];
    let Some(b) = frames.get(i) else { return a };
    let progress = motion::easing(b.curve).sample(((time - a.time) / (b.time - a.time)) as f32);
    let mix = |a: f64, b: f64| a + (b - a) * f64::from(progress);
    IconFrame {
        x: mix(a.x, b.x),
        y: mix(a.y, b.y),
        degrees: mix(a.degrees, b.degrees),
        scale_x: mix(a.scale_x, b.scale_x),
        scale_y: mix(a.scale_y, b.scale_y),
        opacity: mix(a.opacity, b.opacity),
        time,
        curve: b.curve,
    }
}

fn pose(part: &IconPart, time: f64, side: f32) -> Transformation {
    let f = sample(&part.frames, time);
    let angle = f.degrees.to_radians() as f32;
    let (sin, cos) = angle.sin_cos();
    let (x, y) = ((part.anchor_x as f32 - 0.5) * side, (part.anchor_y as f32 - 0.5) * side);
    let (sx, sy) = (f.scale_x as f32, f.scale_y as f32);
    Transformation::rotate(radians(angle))
        .with_scaling(size(sx, sy))
        .with_alpha(f.opacity as f32)
        .with_translation(point(
            px(f.x as f32 * side / 16. + x - cos * x * sx + sin * y * sy),
            px(f.y as f32 * side / 16. + y - sin * x * sx - cos * y * sy),
        ))
}

pub struct AnimatedIcon {
    pub glyph: Glyph,
    pub size: f32,
    pub ink: Hsla,
    pub lit: Option<Hsla>,
}

impl AnimatedIcon {
    pub(super) fn paint(self, over: bool, w: &mut Window, cx: &mut App) -> gpui_kit::AnyElement {
        let ink = self.lit.filter(|_| over).unwrap_or(self.ink);
        let layers = &crate::icons::ACTS[self.glyph as usize];
        let now = cx.background_executor().now();
        let allowed = motion::enabled(w, cx);
        let state = w.use_keyed_state("icon-act", cx, |_, _| (false, None::<Instant>));
        let time = state.update(cx, |(previous, start), _| {
            if over && !*previous && start.is_none() {
                *start = Some(now);
            }
            *previous = over;
            let elapsed = now.duration_since((*start)?).as_secs_f64();
            if allowed && layers.iter().any(|(_, p)| p.frames.last().unwrap().time > elapsed) {
                Some(elapsed)
            } else {
                *start = None;
                None
            }
        });
        let side = px(self.size);
        let Some(time) = time else {
            return icon(self.glyph, side, ink).into_any_element();
        };
        w.request_animation_frame();
        div()
            .debug_selector(|| "icon-layers".into())
            .relative()
            .size(side)
            .children(layers.iter().map(|(path, part)| {
                svg()
                    .path(path.clone())
                    .absolute()
                    .size(side)
                    .text_color(ink)
                    .with_transformation(pose(part, time, self.size))
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_act_holds_delayed_parts_and_uses_the_destination_curve() {
        let parts = rokan_app::icon_motion::icon_motion(Glyph::TextAlignLeft);
        let line = &parts[3];
        assert_eq!(sample(&line.frames, 0.1).scale_x, 0.);
        assert!(sample(&line.frames, 0.22).scale_x > 0.8);
        assert_eq!(sample(&line.frames, 0.4).scale_x, 1.);
        let bell = rokan_app::icon_motion::icon_motion(Glyph::Bell);
        assert_eq!(sample(&bell[0].frames, 0.08).degrees, 10.);
        assert_eq!(sample(&bell[1].frames, 0.04).degrees, 0.);
    }
}
