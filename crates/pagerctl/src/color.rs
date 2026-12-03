//! RGB565 colors.

/// A 16-bit RGB565 color, as the panel stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Color(pub u16);

impl Color {
    pub const BLACK: Self = Self(0x0000);
    pub const WHITE: Self = Self(0xFFFF);
    pub const RED: Self = Self(0xF800);
    pub const GREEN: Self = Self(0x07E0);
    pub const BLUE: Self = Self(0x001F);
    pub const YELLOW: Self = Self(0xFFE0);
    pub const CYAN: Self = Self(0x07FF);
    pub const MAGENTA: Self = Self(0xF81F);
    pub const ORANGE: Self = Self(0xFD20);
    pub const PURPLE: Self = Self(0x8010);
    pub const GRAY: Self = Self(0x8410);

    /// Packs 8-bit channels into RGB565 by dropping the low bits (pagerctl.py's `rgb`).
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self(((r as u16 >> 3) << 11) | ((g as u16 >> 2) << 5) | (b as u16 >> 3))
    }

    /// Converts `0xRRGGBB` to RGB565; bits above the low 24 are ignored (pagerctl.py's
    /// `hex_color`).
    pub const fn hex(rgb: u32) -> Self {
        Self::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }
}

impl From<u16> for Color {
    fn from(v: u16) -> Self {
        Self(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_drops_low_bits() {
        assert_eq!(Color::rgb(255, 255, 255), Color::WHITE);
        assert_eq!(Color::rgb(255, 0, 0), Color::RED);
        assert_eq!(Color::rgb(7, 3, 7), Color::BLACK);
        assert_eq!(Color::rgb(8, 4, 8), Color(0x0821));
    }

    #[test]
    fn hex_matches_rgb() {
        assert_eq!(Color::hex(0xFFA500), Color::rgb(0xFF, 0xA5, 0x00));
        assert_eq!(Color::hex(0xFF_00FF00), Color::GREEN);
    }
}
