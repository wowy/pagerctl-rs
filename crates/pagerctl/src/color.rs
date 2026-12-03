//! RGB565 colors.

/// A 16-bit RGB565 color, as the panel stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Color(pub u16);

impl From<u16> for Color {
    fn from(v: u16) -> Self {
        Self(v)
    }
}
