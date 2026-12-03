//! Graphics, input and hardware library for the WiFi Pineapple Pager.
//!
//! A Rust port of [pagerctl.py](https://github.com/pineapple-pager-projects/pagerctl.py). The
//! Python library is the reference implementation: this crate aims for the same pixels and the
//! same side effects, behind an idiomatic Rust API.

pub mod backend;
pub mod color;
mod draw;
pub mod font;
#[cfg(feature = "encode")]
pub mod formats;
pub mod geom;
mod hw;
pub mod image;
pub mod input;
mod pager;
mod rand;
mod text;

pub use backend::{Backend, DeviceBackend, FakeBackend};
pub use color::Color;
pub use font::Font;
pub use geom::Rotation;
pub use hw::{RtttlMode, rtttl};
pub use image::Image;
pub use input::{ButtonState, Buttons, Event, EventKind};
pub use pager::{AnyBackend, Config, Pager};

/// Width of the panel in native pixels (the framebuffer's row length).
pub const NATIVE_WIDTH: usize = 222;
/// Height of the panel in native pixels (the framebuffer's row count).
pub const NATIVE_HEIGHT: usize = 480;
/// Size in bytes of one native RGB565 frame, as written to `/dev/fb0`.
pub const FRAME_SIZE: usize = NATIVE_WIDTH * NATIVE_HEIGHT * 2;
