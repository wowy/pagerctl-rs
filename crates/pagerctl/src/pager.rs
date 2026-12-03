//! The [`Pager`] handle: back buffer, frame flip and the UI takeover lifecycle.

use std::io;

use crate::backend::Backend;
use crate::color::Color;
use crate::geom::Rotation;
use crate::text::DefaultFont;
use crate::{FRAME_SIZE, NATIVE_HEIGHT, NATIVE_WIDTH};

/// Options read from the environment by pagerctl.py.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Config {
    /// The launcher already holds `UI_TAKEOVER` for the whole session, so the `Pager` neither
    /// takes it nor releases it (`PAGERCTL_EXTERNAL_TAKEOVER`).
    pub external_takeover: bool,
}

impl Config {
    /// Reads `PAGERCTL_EXTERNAL_TAKEOVER`: set and non-empty means true, as in pagerctl.py.
    pub fn from_env() -> Self {
        Self {
            external_takeover: std::env::var_os("PAGERCTL_EXTERNAL_TAKEOVER")
                .is_some_and(|v| !v.is_empty()),
        }
    }
}

/// A handle on the Pager's display.
///
/// Drawing goes to a native back buffer; [`flip`](Self::flip) shows it. Dropping the handle
/// releases the UI takeover, as pagerctl.py's `cleanup()` does.
pub struct Pager<B: Backend> {
    backend: B,
    /// Native 222×480 back buffer, row-major.
    pub(crate) back: Vec<u16>,
    /// Scratch space for the frame [`flip`](Self::flip) writes.
    frame: Vec<u8>,
    rotation: Rotation,
    own_takeover: bool,
    pub(crate) default_font: DefaultFont,
}

impl<B: Backend> Pager<B> {
    /// Starts a session on `backend`: takes over the UI unless `config` says the launcher holds
    /// it, then starts at 270° with a black back buffer.
    pub fn with_backend(mut backend: B, config: Config) -> Self {
        let own_takeover = !config.external_takeover;
        if own_takeover {
            backend.run_cmd(&["UI_TAKEOVER"]);
        }
        Self {
            backend,
            back: vec![0; NATIVE_WIDTH * NATIVE_HEIGHT],
            frame: Vec::with_capacity(FRAME_SIZE),
            rotation: Rotation::default(),
            own_takeover,
            default_font: DefaultFont::default(),
        }
    }

    pub fn rotation(&self) -> Rotation {
        self.rotation
    }

    pub fn set_rotation(&mut self, rotation: Rotation) {
        self.rotation = rotation;
    }

    /// Logical screen width: 480 in landscape, 222 in portrait.
    pub fn width(&self) -> i32 {
        self.rotation.width()
    }

    /// Logical screen height: 222 in landscape, 480 in portrait.
    pub fn height(&self) -> i32 {
        self.rotation.height()
    }

    /// Fills the whole back buffer with `color`.
    pub fn clear(&mut self, color: Color) {
        self.back.fill(color.0);
    }

    /// Shows the back buffer.
    ///
    /// In landscape the frame is written reversed (a 180° turn) to correct for how the panel is
    /// mounted; portrait is written as is.
    pub fn flip(&mut self) -> io::Result<()> {
        self.frame.clear();
        if self.rotation.is_landscape() {
            self.frame
                .extend(self.back.iter().rev().flat_map(|px| px.to_le_bytes()));
        } else {
            self.frame
                .extend(self.back.iter().flat_map(|px| px.to_le_bytes()));
        }
        self.backend.write_frame(&self.frame)
    }
}

impl<B: Backend> Drop for Pager<B> {
    fn drop(&mut self) {
        if self.own_takeover {
            self.backend.run_cmd(&["UI_RELEASE"]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FakeBackend;

    #[test]
    fn pager_can_be_shared_between_threads() {
        fn assert_sync<T: Sync + Send>() {}
        assert_sync::<Pager<FakeBackend>>();
    }

    #[test]
    fn takeover_and_release() {
        let fake = FakeBackend::new();
        drop(Pager::with_backend(fake.clone(), Config::default()));
        assert_eq!(fake.commands(), [["UI_TAKEOVER"], ["UI_RELEASE"]]);
    }

    #[test]
    fn external_takeover_runs_nothing() {
        let fake = FakeBackend::new();
        let config = Config {
            external_takeover: true,
        };
        drop(Pager::with_backend(fake.clone(), config));
        assert!(fake.commands().is_empty());
    }

    #[test]
    fn flip_reverses_only_in_landscape() {
        let fake = FakeBackend::new();
        let mut p = Pager::with_backend(fake.clone(), Config::default());
        p.back[0] = 0x1234;

        p.flip().unwrap();
        let s = fake.surface();
        assert_eq!(&s[FRAME_SIZE - 2..], [0x34, 0x12]);
        assert_eq!(&s[..2], [0, 0]);

        p.set_rotation(Rotation::R0);
        p.flip().unwrap();
        let s = fake.surface();
        assert_eq!(&s[..2], [0x34, 0x12]);
        assert_eq!(&s[FRAME_SIZE - 2..], [0, 0]);
    }
}
