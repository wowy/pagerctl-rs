//! Where frames, firmware commands and (later) sysfs writes go.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::FRAME_SIZE;

/// The device side of a [`Pager`](crate::Pager): the display and the firmware commands.
pub trait Backend {
    /// Shows one native frame: [`FRAME_SIZE`] bytes of RGB565, little-endian.
    fn write_frame(&mut self, frame: &[u8]) -> io::Result<()>;

    /// Runs a firmware command such as `UI_TAKEOVER`, returning its exit status, or -1 when it
    /// could not run (pagerctl.py's `_run`).
    fn run_cmd(&mut self, argv: &[&str]) -> i32;
}

/// An in-memory backend for host tests, like pagerctl.py's `PAGERCTL_FAKE=1`.
///
/// Clones share state, so a test can keep one clone and inspect what the `Pager` did with the
/// other. Commands are recorded and report success, as pagerctl.py's fake `_run` returns 0.
#[derive(Debug, Clone, Default)]
pub struct FakeBackend {
    state: Arc<Mutex<FakeState>>,
}

#[derive(Debug)]
struct FakeState {
    surface: Vec<u8>,
    commands: Vec<Vec<String>>,
}

impl Default for FakeState {
    fn default() -> Self {
        Self {
            surface: vec![0; FRAME_SIZE],
            commands: Vec::new(),
        }
    }
}

impl FakeBackend {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, FakeState> {
        // A panic while holding the lock leaves the state usable; keep going.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The last frame written, native RGB565 little-endian; all zeros before the first.
    pub fn surface(&self) -> Vec<u8> {
        self.state().surface.clone()
    }

    /// Every command run so far, in order.
    pub fn commands(&self) -> Vec<Vec<String>> {
        self.state().commands.clone()
    }
}

impl Backend for FakeBackend {
    fn write_frame(&mut self, frame: &[u8]) -> io::Result<()> {
        if frame.len() != FRAME_SIZE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("frame is {} bytes, expected {FRAME_SIZE}", frame.len()),
            ));
        }
        self.state().surface.copy_from_slice(frame);
        Ok(())
    }

    fn run_cmd(&mut self, argv: &[&str]) -> i32 {
        let argv = argv.iter().map(|a| a.to_string()).collect();
        self.state().commands.push(argv);
        0
    }
}
