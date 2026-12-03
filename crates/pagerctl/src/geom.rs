//! Screen rotation.

/// How logical coordinates map onto the panel.
///
/// The panel is natively 222×480 portrait. pagerctl.py starts at 270°, landscape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Rotation {
    R0,
    R90,
    R180,
    #[default]
    R270,
}

impl Rotation {
    /// The rotation in degrees, as pagerctl.py names it.
    pub fn degrees(self) -> u16 {
        match self {
            Self::R0 => 0,
            Self::R90 => 90,
            Self::R180 => 180,
            Self::R270 => 270,
        }
    }

    /// Whether the logical screen is 480 wide by 222 high.
    pub fn is_landscape(self) -> bool {
        matches!(self, Self::R90 | Self::R270)
    }

    /// Logical screen width in pixels.
    pub fn width(self) -> i32 {
        if self.is_landscape() { 480 } else { 222 }
    }

    /// Logical screen height in pixels.
    pub fn height(self) -> i32 {
        if self.is_landscape() { 222 } else { 480 }
    }

    /// Maps a logical box onto the native buffer (pagerctl.py's `_box_native`).
    ///
    /// The result can lie partly or wholly outside the buffer; callers decide what to drop.
    pub(crate) fn box_native(self, x: i64, y: i64, w: i64, h: i64) -> NativeBox {
        let (row, col, rows, cols) = match self {
            Self::R270 => (480 - x - w, y, w, h),
            Self::R90 => (x, 222 - y - h, w, h),
            Self::R180 => (480 - y - h, 222 - x - w, h, w),
            Self::R0 => (y, x, h, w),
        };
        NativeBox {
            row,
            col,
            rows,
            cols,
        }
    }
}

/// A box in native buffer coordinates: `rows` rows from `row`, `cols` columns from `col`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NativeBox {
    pub row: i64,
    pub col: i64,
    pub rows: i64,
    pub cols: i64,
}

/// The error for a rotation other than 0, 90, 180 or 270 degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidRotation(pub i64);

impl std::fmt::Display for InvalidRotation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid rotation {}: expected 0, 90, 180 or 270", self.0)
    }
}

impl std::error::Error for InvalidRotation {}

impl TryFrom<i64> for Rotation {
    type Error = InvalidRotation;

    fn try_from(degrees: i64) -> Result<Self, Self::Error> {
        match degrees {
            0 => Ok(Self::R0),
            90 => Ok(Self::R90),
            180 => Ok(Self::R180),
            270 => Ok(Self::R270),
            other => Err(InvalidRotation(other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degrees_round_trip() {
        for r in [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270] {
            assert_eq!(Rotation::try_from(i64::from(r.degrees())), Ok(r));
        }
        assert_eq!(Rotation::try_from(45), Err(InvalidRotation(45)));
    }

    #[test]
    fn logical_origin_lands_in_the_right_native_corner() {
        // Where logical (0, 0) goes, and the native span of a 3 wide, 2 high box there.
        let cases = [
            (Rotation::R0, (0, 0, 2, 3)),
            (Rotation::R90, (0, 220, 3, 2)),
            (Rotation::R180, (478, 219, 2, 3)),
            (Rotation::R270, (477, 0, 3, 2)),
        ];
        for (rot, (row, col, rows, cols)) in cases {
            let want = NativeBox {
                row,
                col,
                rows,
                cols,
            };
            assert_eq!(rot.box_native(0, 0, 3, 2), want, "{rot:?}");
        }
    }

    #[test]
    fn logical_size_follows_orientation() {
        assert_eq!(
            (Rotation::R270.width(), Rotation::R270.height()),
            (480, 222)
        );
        assert_eq!((Rotation::R0.width(), Rotation::R0.height()), (222, 480));
    }

    #[test]
    fn default_is_landscape_270() {
        assert_eq!(Rotation::default(), Rotation::R270);
        assert!(Rotation::R270.is_landscape() && Rotation::R90.is_landscape());
        assert!(!Rotation::R0.is_landscape() && !Rotation::R180.is_landscape());
    }
}
