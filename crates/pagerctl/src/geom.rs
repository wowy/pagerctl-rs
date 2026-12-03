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
    fn default_is_landscape_270() {
        assert_eq!(Rotation::default(), Rotation::R270);
        assert!(Rotation::R270.is_landscape() && Rotation::R90.is_landscape());
        assert!(!Rotation::R0.is_landscape() && !Rotation::R180.is_landscape());
    }
}
