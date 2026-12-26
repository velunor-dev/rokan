//! What a CF_DIB says about itself: a BITMAPINFOHEADER or a longer header that starts like one, then its masks or
//! colors, then the rows, each filled up to 4 bytes. Another program wrote it and Windows believes what it says, so
//! only what is known here to fit into its memory goes on.

const HEADER: u32 = 40;
const RGB: u32 = 0;
const BIT_FIELDS: u32 = 3;
const MASKS: u64 = 12;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub width: u32,
    pub height: u32,
    pub rows: usize,
}

pub(crate) fn layout(bitmap: &[u8]) -> Option<Layout> {
    let long = |at: usize| Some(u32::from_le_bytes(*bitmap.get(at..)?.first_chunk()?));
    let short = |at: usize| Some(u16::from_le_bytes(*bitmap.get(at..)?.first_chunk()?));
    let (size, planes, bits, compression, used) = (long(0)?, short(12)?, short(14)?, long(16)?, long(32)?);
    let (width, height) = (long(4)? as i32, (long(8)? as i32).unsigned_abs());
    let most = match (compression, bits) {
        (RGB, 1 | 4 | 8) => 1 << bits,
        (RGB, 16 | 24 | 32) | (BIT_FIELDS, 16 | 32) => 256,
        _ => return None,
    };
    if size < HEADER || planes != 1 || width <= 0 || height == 0 || used > most {
        return None;
    }
    let colors = if used == 0 && bits <= 8 { most } else { used };
    let masks = if compression == BIT_FIELDS && size == HEADER { MASKS } else { 0 };
    let rows = u64::from(size) + masks + u64::from(colors) * 4;
    let row = (u64::from(width as u32) * u64::from(bits)).div_ceil(32) * 4;
    let end = row.checked_mul(u64::from(height))?.checked_add(rows)?;
    (end <= bitmap.len() as u64).then_some(Layout {
        width: width as u32,
        height,
        rows: rows as usize,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitmap(size: u32, planes: u16, bits: u16, compression: u32, used: u32, room: usize) -> Vec<u8> {
        let mut bitmap = Vec::new();
        bitmap.extend(size.to_le_bytes());
        bitmap.extend(3i32.to_le_bytes());
        bitmap.extend((-2i32).to_le_bytes());
        bitmap.extend(planes.to_le_bytes());
        bitmap.extend(bits.to_le_bytes());
        bitmap.extend(compression.to_le_bytes());
        bitmap.extend([0; 12]);
        bitmap.extend(used.to_le_bytes());
        bitmap.resize(size.max(HEADER) as usize + room, 0);
        bitmap
    }

    #[test]
    fn rows_come_after_masks_and_colors() {
        for (size, bits, compression, used, room, rows) in [
            (40, 32, RGB, 0, 24, 40),
            (40, 24, RGB, 0, 24, 40),
            (40, 16, RGB, 0, 16, 40),
            (40, 32, BIT_FIELDS, 0, 12 + 24, 52),
            (124, 32, BIT_FIELDS, 0, 24, 124),
            (40, 1, RGB, 0, 8 + 8, 48),
            (40, 8, RGB, 0, 1024 + 8, 1064),
            (40, 8, RGB, 5, 20 + 8, 60),
            (40, 32, RGB, 2, 8 + 24, 48),
        ] {
            let whole = bitmap(size, 1, bits, compression, used, room);
            let expected = Layout { width: 3, height: 2, rows };
            assert_eq!(layout(&whole), Some(expected), "{bits} {compression} {used}");
            assert_eq!(layout(&whole[..whole.len() - 1]), None, "{bits} {compression} {used}");
        }
    }

    #[test]
    fn what_contradicts_itself_is_refused() {
        for (size, planes, bits, compression, used) in [
            (39, 1, 32, RGB, 0),
            (40, 0, 32, RGB, 0),
            (40, 2, 32, RGB, 0),
            (40, 1, 2, RGB, 0),
            (40, 1, 24, BIT_FIELDS, 0),
            (40, 1, 8, BIT_FIELDS, 0),
            (40, 1, 8, 1, 0),
            (40, 1, 32, 5, 0),
            (40, 1, 1, RGB, 3),
            (40, 1, 4, RGB, 17),
            (40, 1, 8, RGB, 257),
            (40, 1, 32, RGB, 257),
            (u32::MAX, 1, 32, RGB, 0),
        ] {
            let mut bitmap = bitmap(size.min(40), planes, bits, compression, used, 4096);
            bitmap[..4].copy_from_slice(&size.to_le_bytes());
            assert_eq!(layout(&bitmap), None, "{size} {planes} {bits} {compression} {used}");
        }
        let mut huge = bitmap(40, 1, 32, RGB, 0, 4096);
        huge[4..12].copy_from_slice(&[0xff, 0xff, 0xff, 0x7f, 0, 0, 0, 0x80]);
        assert_eq!(layout(&huge), None);
        assert_eq!(layout(&huge[..39]), None);
        assert_eq!(layout(&[]), None);
    }
}
