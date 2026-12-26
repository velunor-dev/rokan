//! Work area edges and icon bounds are physical desktop coordinates. Layout sizes
//! use the taskbar monitor's scale even when the main window is on another display.
#[derive(Clone, Copy)]
pub(crate) struct Placement {
    pub work: [i32; 4],
    pub icon: [i32; 4],
    pub scale: f32,
}

impl Placement {
    pub fn limit(self, width: f32, height: f32) -> (f32, f32) {
        let [left, top, right, bottom] = self.work;
        (width.min((right - left) as f32 / self.scale), height.min((bottom - top) as f32 / self.scale))
    }

    pub fn bounds(self, width: f32, height: f32) -> [i32; 4] {
        let [left, top, right, bottom] = self.work;
        let [x, y, iw, ih] = self.icon;
        let width = ((width * self.scale).ceil() as i32).min(right - left);
        let height = ((height * self.scale).ceil() as i32).min(bottom - top);
        let (mut dx, mut dy) = (x + (iw - width) / 2, y + (ih - height) / 2);
        if y >= bottom {
            dy = y - height
        } else if y + ih <= top {
            dy = y + ih
        } else if x >= right {
            dx = x - width
        } else if x + iw <= left {
            dx = x + iw
        } else if y < (top + bottom) / 2 {
            dy = y + ih
        } else {
            dy = y - height
        }
        [dx.clamp(left, right - width), dy.clamp(top, bottom - height), width, height]
    }
}

#[test]
fn tray_placement_follows_each_taskbar_edge() {
    for (icon, expected) in [
        ([390, 600, 20, 20], [300, 500, 200, 100]),
        ([390, -20, 20, 20], [300, 0, 200, 100]),
        ([-20, 290, 20, 20], [0, 250, 200, 100]),
        ([800, 290, 20, 20], [600, 250, 200, 100]),
        ([790, 600, 20, 20], [600, 500, 200, 100]),
    ] {
        let placement = Placement {
            work: [0, 0, 800, 600],
            icon,
            scale: 1.,
        };
        assert_eq!(placement.bounds(200., 100.), expected);
    }
}

#[test]
fn tray_placement_limits_layout_on_scaled_secondary_monitor() {
    for (scale, width, available) in [(1.25, 350, 480.), (1.5, 420, 400.), (2., 560, 300.)] {
        let placement = Placement {
            work: [-1024, -800, 0, -200],
            icon: [-30, -200, 20, 20],
            scale,
        };
        assert_eq!(placement.limit(280., 800.), (280., available));
        assert_eq!(placement.bounds(280., 800.), [-width, -800, width, 600]);
        assert_eq!(placement.limit(1200., 100.), (1024. / scale, 100.));
        assert_eq!(
            placement.bounds(1200., 100.),
            [-1024, -200 - (100. * scale) as i32, 1024, (100. * scale) as i32]
        );
    }
}
