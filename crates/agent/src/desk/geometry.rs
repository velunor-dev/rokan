//! Places on the desktop, in physical pixels across all monitors, and in the pictures of it. A picture is told with the
//! place it shows and its own size, so its reader gets back to the desktop with place + position / scale. A reply has
//! room for the picture, the JSON of its rows and AROUND for everything else.

use rokan_collect::REPLY_LIMIT;
use rokan_collect::desktop::Rect;

const AROUND: usize = 4096;

pub(crate) fn fit((width, height): (u32, u32), side: u32) -> (u32, u32) {
    let long = width.max(height).max(1);
    if long <= side {
        return (width, height);
    }
    let scaled = |length: u32| ((u64::from(length) * u64::from(side) + u64::from(long) / 2) / u64::from(long)).max(1) as u32;
    (scaled(width), scaled(height))
}

pub(crate) fn in_picture(place: Rect, (width, height): (u32, u32), spot: Rect) -> Rect {
    let along = |at: i32, start: i32, picture: u32, whole: u32| {
        let scaled = (i64::from(at) - i64::from(start)) * i64::from(picture);
        scaled.div_euclid(i64::from(whole.max(1))) as i32
    };
    let left = along(spot.x, place.x, width, place.width);
    let top = along(spot.y, place.y, height, place.height);
    let right = along(spot.x + spot.width as i32, place.x, width, place.width);
    let bottom = along(spot.y + spot.height as i32, place.y, height, place.height);
    Rect {
        x: left,
        y: top,
        width: (right - left).max(1) as u32,
        height: (bottom - top).max(1) as u32,
    }
}

pub(crate) fn overlap(place: Rect, bounds: Rect) -> Option<Rect> {
    let end = |start: i32, length: u32| i64::from(start) + i64::from(length);
    let (x, y) = (place.x.max(bounds.x), place.y.max(bounds.y));
    let right = end(place.x, place.width).min(end(bounds.x, bounds.width));
    let bottom = end(place.y, place.height).min(end(bounds.y, bounds.height));
    let (width, height) = (right - i64::from(x), bottom - i64::from(y));
    (width > 0 && height > 0).then_some(Rect {
        x,
        y,
        width: width as u32,
        height: height as u32,
    })
}

pub(crate) fn center(place: Rect) -> (i32, i32) {
    (place.x + (place.width / 2) as i32, place.y + (place.height / 2) as i32)
}

pub(crate) fn spot(place: Rect, screen: Rect) -> Option<(i32, i32)> {
    overlap(place, screen).map(center)
}

pub(crate) fn crosses(place: Rect, from: (i32, i32), to: (i32, i32)) -> bool {
    let (mut first, mut last) = (0.0f64, 1.0f64);
    for (start, end, low, length) in [(from.0, to.0, place.x, place.width), (from.1, to.1, place.y, place.height)] {
        let (start, way) = (f64::from(start), f64::from(end) - f64::from(start));
        let (low, high) = (f64::from(low), f64::from(low) + f64::from(length));
        if way == 0.0 {
            if start < low || start >= high {
                return false;
            }
            continue;
        }
        let (a, b) = ((low - start) / way, (high - start) / way);
        (first, last) = (first.max(a.min(b)), last.min(a.max(b)));
    }
    first <= last
}

pub(crate) fn picture_room(rows: usize) -> usize {
    REPLY_LIMIT.saturating_sub(AROUND + rows) / 4 * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect { x, y, width, height }
    }

    #[test]
    fn pictures_map_back_to_the_desktop() {
        for (place, side) in [
            (rect(-2560, -200, 2560, 1440), 1101),
            (rect(1920, 40, 1080, 1920), 1920),
            (rect(-7, 0, 3, 5000), 320),
        ] {
            let picture = fit((place.width, place.height), side);
            assert!(picture.0.max(picture.1) <= side);
            let scale = f64::from(picture.0.max(picture.1)) / f64::from(place.width.max(place.height));
            let last = (place.x + place.width as i32 - 1, place.y + place.height as i32 - 1);
            for (x, y) in [(place.x, place.y), center(place), last] {
                let spot = in_picture(place, picture, rect(x, y, 1, 1));
                assert!(spot.x >= 0 && spot.y >= 0 && spot.x < picture.0 as i32 && spot.y < picture.1 as i32);
                let back = (f64::from(place.x) + f64::from(spot.x) / scale, f64::from(place.y) + f64::from(spot.y) / scale);
                let off = (back.0 - f64::from(x)).abs().max((back.1 - f64::from(y)).abs());
                assert!(off <= 1.0 / scale + 1.0, "{x},{y} came back {off} away");
            }
        }
        assert_eq!(fit((800, 600), 1920), (800, 600));
        assert_eq!(fit((2560, 1440), 1101), (1101, 619));
    }

    #[test]
    fn places_are_cut_to_the_desktop() {
        let desktop = rect(-1920, 0, 4480, 1440);
        assert_eq!(overlap(rect(-2000, -10, 100, 20), desktop), Some(rect(-1920, 0, 20, 10)));
        assert_eq!(overlap(rect(2560, 0, 10, 10), desktop), None);
        assert_eq!(overlap(rect(0, 0, u32::MAX, u32::MAX), desktop), Some(rect(0, 0, 2560, 1440)));
    }

    #[test]
    fn only_what_is_on_the_screen_has_a_spot() {
        let screen = rect(-1920, 0, 3840, 1080);
        for (place, expected) in [
            (rect(10, 10, 20, 20), Some((20, 20))),
            (rect(-1930, 0, 20, 10), Some((-1915, 5))),
            (rect(10, 1080, 20, 20), None),
            (rect(-2000, 10, 80, 20), None),
            (rect(10, 10, 0, 20), None),
            (rect(0, 0, 0, 0), None),
        ] {
            assert_eq!(spot(place, screen), expected, "{place:?}");
        }
    }

    #[test]
    fn a_way_through_a_place_is_noticed() {
        let strip = rect(-100, 12, 200, 40);
        for (from, to, expected) in [
            ((0, 30), (0, 30), true),
            ((-100, 12), (-100, 12), true),
            ((100, 30), (100, 30), false),
            ((0, 52), (0, 52), false),
            ((0, 0), (0, 200), true),
            ((-300, 30), (300, 30), true),
            ((-300, 60), (300, 60), false),
            ((-300, 0), (300, 100), true),
            ((-300, 0), (-120, 400), false),
            ((0, 100), (0, 60), false),
            ((0, 30), (900, 900), true),
        ] {
            assert_eq!(crosses(strip, from, to), expected, "{from:?} {to:?}");
            assert_eq!(crosses(strip, to, from), expected, "{to:?} {from:?}");
        }
    }

    #[test]
    fn the_picture_limit_leaves_room_for_the_rows() {
        for rows in [0, 200 << 10] {
            let room = picture_room(rows);
            assert!(room > 900 << 10);
            assert!(room.div_ceil(3) * 4 + rows + AROUND <= REPLY_LIMIT);
        }
        assert_eq!(picture_room(REPLY_LIMIT), 0);
    }
}
