//! One-shot Phosphor acts. Times are seconds from pointer entry. Hold the first pose until
//! its time and use each destination's curve. Anchors are fractions of the image, translation
//! is in points at 16 pt (positive down), and positive degrees rotate clockwise.
//! Start symmetric turns one period behind so the final pose is exactly the original.
//! Split long turns with de Casteljau at t = 0.8 to keep the main stroke below 300 ms
//! without a stop or change in velocity before the settling stroke.

use crate::icons::Icon;
use crate::theme::{MOTION, MotionCurve};

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct IconFrame {
    pub time: f64,
    pub x: f64,
    pub y: f64,
    pub degrees: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub opacity: f64,
    pub curve: MotionCurve,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct IconPart {
    pub svg: Vec<u8>,
    pub anchor_x: f64,
    pub anchor_y: f64,
    pub frames: Vec<IconFrame>,
}

fn rest(time: f64) -> IconFrame {
    IconFrame {
        time,
        x: 0.,
        y: 0.,
        degrees: 0.,
        scale_x: 1.,
        scale_y: 1.,
        opacity: 1.,
        curve: MOTION.enter,
    }
}

fn rotate(time: f64, degrees: f64) -> IconFrame {
    IconFrame {
        degrees,
        curve: MOTION.move_curve,
        ..rest(time)
    }
}

fn scale(time: f64, factor: f64) -> IconFrame {
    IconFrame {
        scale_x: factor,
        scale_y: factor,
        ..rest(time)
    }
}

fn turn(degrees: f64, duration: f64) -> Vec<IconFrame> {
    let split = |a: f64, b: f64| {
        let mix = |a: f64, b: f64| a + (b - a) * 0.8;
        let (p, q, r) = (mix(0., a), mix(a, b), mix(b, 1.));
        let (s, t) = (mix(p, q), mix(q, r));
        let u = mix(s, t);
        (u, p / u, s / u, (t - u) / (1. - u), (r - u) / (1. - u))
    };
    let curve = MOTION.move_curve;
    let (time, x1, x2, x3, x4) = split(curve.x1, curve.x2);
    let (progress, y1, y2, y3, y4) = split(curve.y1, curve.y2);
    vec![
        rotate(0., -degrees),
        IconFrame {
            curve: MotionCurve { x1, y1, x2, y2 },
            ..rotate(time * duration, (progress - 1.) * degrees)
        },
        IconFrame {
            curve: MotionCurve {
                x1: x3,
                y1: y3,
                x2: x4,
                y2: y4,
            },
            ..rest(duration)
        },
    ]
}

fn write_line(svg: &[u8], delay: f64) -> IconPart {
    IconPart {
        svg: svg.to_vec(),
        anchor_x: (28. - 16.) / 224.,
        anchor_y: 0.5,
        frames: vec![IconFrame { scale_x: 0., ..rest(delay) }, rest(delay + 0.200)],
    }
}

macro_rules! part {
    ($file:literal, $frames:expr) => {
        IconPart {
            svg: include_bytes!(concat!("../icons/parts/", $file, ".svg")).to_vec(),
            anchor_x: 0.5,
            anchor_y: 0.5,
            frames: $frames,
        }
    };
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn icon_motion(icon: Icon) -> Vec<IconPart> {
    match icon {
        Icon::Power => vec![
            part!("power/stem", vec![rest(0.), IconFrame { y: 2., ..rest(0.098) }, rest(0.280)]),
            part!("power/arc", vec![rest(0.)]),
        ],
        Icon::Clock => vec![part!("clock/ring", vec![rest(0.)]), part!("clock/hands", turn(360., 0.400))],
        Icon::TextAlignLeft => vec![
            write_line(include_bytes!("../icons/parts/text-align-left/first.svg"), 0.),
            write_line(include_bytes!("../icons/parts/text-align-left/second.svg"), 0.040),
            write_line(include_bytes!("../icons/parts/text-align-left/third.svg"), 0.080),
            write_line(include_bytes!("../icons/parts/text-align-left/fourth.svg"), 0.120),
        ],
        Icon::Shield => vec![part!("shield/body", vec![rest(0.), scale(0.091, 0.9), rest(0.260)])],
        Icon::ShieldCheck => vec![
            part!("shield-check/shield", vec![rest(0.), scale(0.091, 0.92), rest(0.260)]),
            part!("shield-check/check", vec![scale(0.080, 0.7), rest(0.280)]),
        ],
        Icon::Globe => vec![part!(
            "globe/body",
            vec![
                rest(0.),
                IconFrame {
                    scale_x: 0.,
                    curve: MOTION.move_curve,
                    ..rest(0.190)
                },
                IconFrame {
                    curve: MOTION.move_curve,
                    ..rest(0.380)
                },
            ]
        )],
        Icon::SealCheck => vec![
            part!("seal-check/ring", turn(45., 0.360)),
            part!("seal-check/check", vec![scale(0.120, 0.7), rest(0.360)]),
        ],
        Icon::Gear => vec![part!("gear/body", vec![rotate(0., -45.), rotate(0.300, 0.)])],
        Icon::Bell => vec![
            IconPart {
                anchor_y: 16. / 224.,
                ..part!(
                    "bell/body",
                    vec![rest(0.), rotate(0.080, 10.), rotate(0.180, -8.), rotate(0.280, 4.), rest(0.400)]
                )
            },
            IconPart {
                anchor_y: 16. / 224.,
                ..part!(
                    "bell/clapper",
                    vec![rest(0.040), rotate(0.130, 14.), rotate(0.220, -11.), rotate(0.310, 5.), rest(0.400)]
                )
            },
        ],
        Icon::ArrowClockwise => vec![part!("arrow-clockwise/body", turn(360., 0.400))],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACTS: [(Icon, f64); 10] = [
        (Icon::Power, 0.280),
        (Icon::Clock, 0.400),
        (Icon::TextAlignLeft, 0.320),
        (Icon::Shield, 0.260),
        (Icon::ShieldCheck, 0.280),
        (Icon::Globe, 0.380),
        (Icon::SealCheck, 0.360),
        (Icon::Gear, 0.300),
        (Icon::Bell, 0.400),
        (Icon::ArrowClockwise, 0.400),
    ];

    #[test]
    fn acts_finish_on_time_at_rest() {
        for (icon, duration) in ACTS {
            let mut end = 0_f64;
            for part in icon_motion(icon) {
                for pair in part.frames.windows(2) {
                    let step = pair[1].time - pair[0].time;
                    assert!(step > 0. && step <= MOTION.icon_action_limit, "{icon:?}");
                }
                let last = *part.frames.last().unwrap();
                assert_eq!(IconFrame { curve: MOTION.enter, ..last }, rest(last.time), "{icon:?}");
                end = end.max(last.time);
            }
            assert_eq!(end, duration, "{icon:?}");
            assert!(end <= MOTION.icon_duration_limit, "{icon:?}");
        }
    }

    #[test]
    fn log_lines_grow_from_the_left_in_order() {
        let lines = icon_motion(Icon::TextAlignLeft);
        assert_eq!(lines.len(), 4);
        for (line, start) in lines.iter().zip([0., 0.040, 0.080, 0.120]) {
            assert_eq!(16. + line.anchor_x * 224., 28.);
            assert_eq!(line.frames, [IconFrame { scale_x: 0., ..rest(start) }, rest(start + 0.200)]);
        }
    }

    #[test]
    fn security_shield_and_check_move_independently() {
        let parts = icon_motion(Icon::ShieldCheck);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].frames, [rest(0.), scale(0.091, 0.92), rest(0.260)]);
        assert_eq!(parts[1].frames, [scale(0.080, 0.7), rest(0.280)]);
    }

    #[test]
    fn parts_cover_the_original_path_once() {
        for (icon, _) in ACTS {
            let original = str::from_utf8(icon.svg()).unwrap().trim();
            let parts = icon_motion(icon);
            if icon == Icon::Bell {
                assert_eq!(parts.len(), 2);
                for (part, (y, height)) in parts.iter().zip([(0, 196), (196, 60)]) {
                    let clipped = format!(
                        r#"<defs><clipPath id="part" clipPathUnits="userSpaceOnUse"><rect x="0" y="{y}" width="256" height="{height}"/></clipPath></defs><path clip-path="url(#part)" "#,
                    );
                    assert_eq!(str::from_utf8(&part.svg).unwrap().trim(), original.replace("<path ", &clipped), "{icon:?}");
                }
                continue;
            }

            let (prefix, path) = original.split_once(r#"<path d=""#).unwrap();
            let (path, suffix) = path.split_once(r#""/>"#).unwrap();
            let mut joined = String::new();
            for part in parts {
                let svg = str::from_utf8(&part.svg).unwrap().trim();
                let data = svg
                    .strip_prefix(prefix)
                    .unwrap()
                    .strip_suffix(suffix)
                    .unwrap()
                    .strip_prefix(r#"<path d=""#)
                    .unwrap()
                    .strip_suffix(r#""/>"#)
                    .unwrap();
                assert!(data.starts_with('M') && data.ends_with('Z'));
                joined.push_str(data);
            }
            let absolute = path
                .replace("Zm66.55-82", "ZM182.55,46")
                .replace("Zm68-84", "ZM196,128")
                .replace("Zm12,52", "ZM40,116")
                .replace("Zm176,16", "ZM216,132")
                .replace("Zm-48,40", "ZM168,172");
            assert_eq!(joined, absolute, "{icon:?}");
        }
    }
}
