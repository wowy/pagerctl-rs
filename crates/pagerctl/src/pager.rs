//! The [`Pager`] handle: back buffer, frame flip and the session lifecycle.

use std::io;
use std::time::{Duration, Instant};

use crate::backend::{Backend, DeviceBackend, FakeBackend};
use crate::color::Color;
use crate::geom::Rotation;
use crate::input::{ButtonState, Buttons, Event, Input, InputHandle};
use crate::rand::Rng;
use crate::text::DefaultFont;
use crate::{FRAME_SIZE, NATIVE_HEIGHT, NATIVE_WIDTH};

/// Options read from the environment by pagerctl.py.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Config {
    /// The launcher already holds `UI_TAKEOVER` for the whole session, so the `Pager` neither
    /// takes it nor releases it (`PAGERCTL_EXTERNAL_TAKEOVER`).
    pub external_takeover: bool,
    /// Run off-device: [`Pager::open`] uses a [`FakeBackend`] (`PAGERCTL_FAKE`).
    pub fake: bool,
}

impl Config {
    /// Reads `PAGERCTL_EXTERNAL_TAKEOVER` and `PAGERCTL_FAKE`: set and non-empty means true, as
    /// in pagerctl.py.
    pub fn from_env() -> Self {
        let flag = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
        Self {
            external_takeover: flag("PAGERCTL_EXTERNAL_TAKEOVER"),
            fake: flag("PAGERCTL_FAKE"),
        }
    }
}

/// The backend [`Pager::open`] picks: the device, or a fake one.
pub type AnyBackend = Box<dyn Backend + Send + Sync>;

impl Pager<AnyBackend> {
    /// Starts a session as pagerctl.py's `Pager().init()` does, configured from the environment
    /// ([`Config::from_env`]): on the device, or on a [`FakeBackend`] with `PAGERCTL_FAKE` set.
    ///
    /// Fails if the display cannot be opened, after giving back the UI takeover.
    pub fn open() -> io::Result<Self> {
        Self::open_with(Config::from_env())
    }

    /// [`open`](Self::open) with the given configuration.
    pub fn open_with(config: Config) -> io::Result<Self> {
        let backend: AnyBackend = if config.fake {
            Box::new(FakeBackend::new())
        } else {
            Box::new(DeviceBackend::new())
        };
        Self::with_backend(backend, config)
    }
}

/// A handle on the Pager's display.
///
/// Drawing goes to a native back buffer; [`flip`](Self::flip) shows it. Dropping the handle
/// releases the UI takeover, as pagerctl.py's `cleanup()` does.
pub struct Pager<B: Backend> {
    pub(crate) backend: B,
    /// Native 222×480 back buffer, row-major.
    pub(crate) back: Vec<u16>,
    /// Scratch space for the frame [`flip`](Self::flip) writes.
    flip_buf: Vec<u8>,
    rotation: Rotation,
    own_takeover: bool,
    pub(crate) default_font: DefaultFont,
    input: Input,
    pub(crate) rng: Rng,
}

impl<B: Backend> Pager<B> {
    /// Starts a session on `backend`: takes over the UI unless `config` says the launcher holds
    /// it, starts at 270° with a black back buffer, and starts reading buttons if the backend
    /// has input.
    ///
    /// Fails if the display cannot be opened, after giving back the takeover, as pagerctl.py's
    /// `init()` does. `config.fake` is not used: the backend is given.
    pub fn with_backend(mut backend: B, config: Config) -> io::Result<Self> {
        // Ticks count from here, before the takeover, as pagerctl.py's start in __init__.
        let start = Instant::now();
        let own_takeover = !config.external_takeover;
        if own_takeover {
            backend.run_cmd(&["UI_TAKEOVER"]);
        }
        if let Err(e) = backend.open_display() {
            if own_takeover {
                backend.run_cmd(&["UI_RELEASE"]);
            }
            return Err(e);
        }
        let input = Input::new(start, backend.open_input());
        Ok(Self {
            backend,
            back: vec![0; NATIVE_WIDTH * NATIVE_HEIGHT],
            flip_buf: Vec::with_capacity(FRAME_SIZE),
            rotation: Rotation::default(),
            own_takeover,
            default_font: DefaultFont::default(),
            input,
            rng: Rng::default(),
        })
    }

    /// Milliseconds since the `Pager` started (pagerctl.py's `get_ticks`).
    pub fn get_ticks(&self) -> u64 {
        self.input.ms()
    }

    pub fn delay(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    /// Sleeps 16 ms, about one 60 Hz frame, and returns [`get_ticks`](Self::get_ticks).
    pub fn frame_sync(&self) -> u64 {
        self.delay(16);
        self.get_ticks()
    }

    /// Blocks until a button is pressed and returns it, discarding releases on the way.
    ///
    /// Returns no buttons once input has ended with nothing queued: when the backend has no
    /// input, or the device stopped delivering. pagerctl.py would wait forever there instead.
    ///
    /// To wait for buttons on a thread other than the one drawing, use [`input`](Self::input),
    /// and not this as well: the releases this discards never reach the other thread.
    pub fn wait_button(&self) -> Buttons {
        self.input.wait_button()
    }

    /// A handle onto this Pager's input, for another thread to wait on. It reads the same queue
    /// as [`get_input_event`](Self::get_input_event), so an event goes to whichever reader takes
    /// it first; [`wait_button`](Self::wait_button) and
    /// [`clear_input_events`](Self::clear_input_events) discard events it would have read.
    ///
    /// pagerctl.py has no counterpart: it has no threads to hand its queue to.
    pub fn input(&self) -> InputHandle {
        self.input.handle()
    }

    /// The buttons held now, and those pressed and released since the last call.
    ///
    /// If the kernel drops input events, the held buttons are read back from the device, and any
    /// press or release that was lost shows up here and in the queue. pagerctl.py doesn't
    /// recover: see [Dropped events](crate::input#dropped-events).
    pub fn poll_input(&self) -> ButtonState {
        self.input.poll()
    }

    /// The oldest queued press or release, if any. The queue keeps the last 128.
    pub fn get_input_event(&self) -> Option<Event> {
        self.input.next_event()
    }

    pub fn has_input_events(&self) -> bool {
        self.input.has_events()
    }

    /// The buttons held now, leaving [`poll_input`](Self::poll_input)'s state alone. Read back
    /// from the device if the kernel drops input events (see
    /// [Dropped events](crate::input#dropped-events)).
    pub fn peek_buttons(&self) -> Buttons {
        self.input.held()
    }

    /// Drops queued events and the pressed and released sets; held buttons stay held.
    pub fn clear_input_events(&self) {
        self.input.clear();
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

    /// The back buffer as the screen shows it at the current rotation: `width() * height()`
    /// RGB565 pixels, row-major, 480×222 at `R270`. What the next [`flip`](Self::flip) will
    /// show, read without writing a frame.
    ///
    /// pagerctl.py's nearest counterpart, `screenshot`, is a stub that returns -1; its README
    /// says to read `/dev/fb0` instead. This reads the back buffer, so it works on any backend.
    pub fn frame(&self) -> Vec<u16> {
        let (w, h) = (i64::from(self.width()), i64::from(self.height()));
        let mut frame = Vec::with_capacity(NATIVE_WIDTH * NATIVE_HEIGHT);
        for y in 0..h {
            for x in 0..w {
                // Every logical pixel lands inside the native buffer.
                let b = self.rotation.box_native(x, y, 1, 1);
                frame.push(self.back[b.row as usize * NATIVE_WIDTH + b.col as usize]);
            }
        }
        frame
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
        self.flip_buf.clear();
        if self.rotation.is_landscape() {
            self.flip_buf
                .extend(self.back.iter().rev().flat_map(|px| px.to_le_bytes()));
        } else {
            self.flip_buf
                .extend(self.back.iter().flat_map(|px| px.to_le_bytes()));
        }
        self.backend.write_frame(&self.flip_buf)
    }
}

impl<B: Backend> Drop for Pager<B> {
    fn drop(&mut self) {
        // As pagerctl.py's cleanup(): stop input, close the display, then release the UI.
        self.input.stop();
        self.backend.close_display();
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
    fn buttons_reach_the_pager_and_drop_stops_the_reader() {
        use std::io::Write;
        let fake = FakeBackend::new();
        let (rx, mut tx) = std::io::pipe().unwrap();
        fake.set_input(rx);
        let p = Pager::with_backend(fake.clone(), Config::default()).unwrap();
        let mut press = [0u8; 16];
        press[8] = 1; // EV_KEY
        press[10..12].copy_from_slice(&305u16.to_le_bytes()); // BTN_A
        press[12] = 1;
        tx.write_all(&press).unwrap();
        assert_eq!(p.wait_button(), Buttons::A);
        assert_eq!(p.peek_buttons(), Buttons::A);
        // The pipe is still open, so dropping must wake the reader to join it.
        drop(p);
        assert_eq!(fake.commands(), [["UI_TAKEOVER"], ["UI_RELEASE"]]);
        drop(tx);
    }

    #[test]
    fn without_input_wait_button_returns_at_once() {
        let p = Pager::with_backend(FakeBackend::new(), Config::default()).unwrap();
        assert_eq!(p.wait_button(), Buttons::empty());
        assert_eq!(p.poll_input(), ButtonState::default());
    }

    #[test]
    fn takeover_and_release() {
        let fake = FakeBackend::new();
        drop(Pager::with_backend(fake.clone(), Config::default()).unwrap());
        assert_eq!(fake.commands(), [["UI_TAKEOVER"], ["UI_RELEASE"]]);
    }

    #[test]
    fn external_takeover_runs_nothing() {
        let fake = FakeBackend::new();
        let config = Config {
            external_takeover: true,
            ..Config::default()
        };
        drop(Pager::with_backend(fake.clone(), config).unwrap());
        assert!(fake.commands().is_empty());
    }

    /// A backend whose display will not open.
    struct NoDisplay(FakeBackend);

    impl Backend for NoDisplay {
        fn open_display(&mut self) -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::NotFound, "no fb0"))
        }
        fn write_frame(&mut self, frame: &[u8]) -> io::Result<()> {
            self.0.write_frame(frame)
        }
        fn run_cmd(&mut self, argv: &[&str]) -> i32 {
            self.0.run_cmd(argv)
        }
        fn write_sys(&mut self, path: &str, value: &str) -> io::Result<()> {
            self.0.write_sys(path, value)
        }
        fn read_sys(&mut self, path: &str) -> io::Result<String> {
            self.0.read_sys(path)
        }
        fn list_sys(&mut self, dir: &str) -> io::Result<Vec<String>> {
            self.0.list_sys(dir)
        }
    }

    #[test]
    fn a_display_that_will_not_open_gives_back_the_takeover() {
        let fake = FakeBackend::new();
        let err = Pager::with_backend(NoDisplay(fake.clone()), Config::default())
            .err()
            .unwrap();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert_eq!(fake.commands(), [["UI_TAKEOVER"], ["UI_RELEASE"]]);

        let fake = FakeBackend::new();
        let config = Config {
            external_takeover: true,
            ..Config::default()
        };
        assert!(Pager::with_backend(NoDisplay(fake.clone()), config).is_err());
        assert!(fake.commands().is_empty());
    }

    #[test]
    fn open_with_fake_config() {
        let config = Config {
            fake: true,
            ..Config::default()
        };
        let mut p = Pager::open_with(config).unwrap();
        p.clear(Color(0xFFFF));
        p.flip().unwrap();
        assert_eq!(p.wait_button(), Buttons::empty());
        fn assert_sync<T: Sync + Send>() {}
        assert_sync::<Pager<AnyBackend>>();
    }

    #[test]
    fn flip_reverses_only_in_landscape() {
        let fake = FakeBackend::new();
        let mut p = Pager::with_backend(fake.clone(), Config::default()).unwrap();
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
