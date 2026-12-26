//! Base colors that terminal content falls back to when the remote side has not overridden them.
//!
//! The defaults are Alacritty's (alacritty 0.17.0, upstream commit
//! `94e7c8874e526b1e67b349d9ba30ddf81669119e`; `alacritty-0.17.0/src/config/color.rs`,
//! `PrimaryColors`, `NormalColors`, `BrightColors`). Alacritty's cursor defaults to the cell's foreground rather
//! than a fixed color, so `cursor` defaults to the default foreground. Indices 16–255 follow the
//! xterm cube and gray ramp from `alacritty-0.17.0/src/display/color.rs` (`fill_cube`,
//! `fill_gray_ramp`). Dim colors are the normal colors (and the foreground) scaled by
//! `DIM_FACTOR`, and the bright foreground is the foreground, as in Alacritty's `List::fill_named`
//! when the config sets neither.

use crate::vte::ansi::{NamedColor, Rgb};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub ansi: [Rgb; 16],
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
}

pub(crate) const DIM_FACTOR: f32 = 0.66;

const fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb { r, g, b }
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            ansi: [
                rgb(0x18, 0x18, 0x18),
                rgb(0xac, 0x42, 0x42),
                rgb(0x90, 0xa9, 0x59),
                rgb(0xf4, 0xbf, 0x75),
                rgb(0x6a, 0x9f, 0xb5),
                rgb(0xaa, 0x75, 0x9f),
                rgb(0x75, 0xb5, 0xaa),
                rgb(0xd8, 0xd8, 0xd8),
                rgb(0x6b, 0x6b, 0x6b),
                rgb(0xc5, 0x55, 0x55),
                rgb(0xaa, 0xc4, 0x74),
                rgb(0xfe, 0xca, 0x88),
                rgb(0x82, 0xb8, 0xc8),
                rgb(0xc2, 0x8c, 0xb8),
                rgb(0x93, 0xd3, 0xc3),
                rgb(0xf8, 0xf8, 0xf8),
            ],
            foreground: rgb(0xd8, 0xd8, 0xd8),
            background: rgb(0x18, 0x18, 0x18),
            cursor: rgb(0xd8, 0xd8, 0xd8),
        }
    }
}

impl Palette {
    pub(crate) fn color(&self, index: usize) -> Rgb {
        const DIM_BLACK: usize = NamedColor::DimBlack as usize;
        const DIM_WHITE: usize = NamedColor::DimWhite as usize;
        let cube = |v: usize| if v == 0 { 0 } else { (v * 40 + 55) as u8 };
        match index {
            0..16 => self.ansi[index],
            16..232 => {
                let i = index - 16;
                rgb(cube(i / 36), cube(i / 6 % 6), cube(i % 6))
            }
            232..256 => {
                let value = ((index - 232) * 10 + 8) as u8;
                rgb(value, value, value)
            }
            DIM_BLACK..=DIM_WHITE => self.ansi[index - DIM_BLACK] * DIM_FACTOR,
            _ if index == NamedColor::Background as usize => self.background,
            _ if index == NamedColor::Cursor as usize => self.cursor,
            _ if index == NamedColor::DimForeground as usize => self.foreground * DIM_FACTOR,
            _ => self.foreground,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_indexed_colors_follow_xterm() {
        let palette = Palette::default();
        assert_eq!(palette.color(1), rgb(0xac, 0x42, 0x42));
        assert_eq!(palette.color(16), rgb(0, 0, 0));
        assert_eq!(palette.color(17), rgb(0, 0, 95));
        assert_eq!(palette.color(231), rgb(255, 255, 255));
        assert_eq!(palette.color(232), rgb(8, 8, 8));
        assert_eq!(palette.color(255), rgb(238, 238, 238));
        assert_eq!(palette.color(NamedColor::Foreground as usize), palette.foreground);
        assert_eq!(palette.color(NamedColor::Background as usize), palette.background);
        assert_eq!(palette.color(NamedColor::Cursor as usize), palette.cursor);
        assert_eq!(palette.color(NamedColor::DimRed as usize), rgb(0x71, 0x2b, 0x2b));
        assert_eq!(palette.color(NamedColor::BrightForeground as usize), palette.foreground);
        assert_eq!(palette.color(NamedColor::DimForeground as usize), rgb(0x8e, 0x8e, 0x8e));
    }
}
