# pagerctl-rs

[![pagerctl on crates.io](https://img.shields.io/crates/v/pagerctl.svg?label=pagerctl)](https://crates.io/crates/pagerctl)
[![pagerctl-assetgen on crates.io](https://img.shields.io/crates/v/pagerctl-assetgen.svg?label=pagerctl-assetgen)](https://crates.io/crates/pagerctl-assetgen)
[![docs.rs](https://img.shields.io/docsrs/pagerctl)](https://docs.rs/pagerctl)

Graphics, input and hardware library for the Hak5 WiFi Pineapple Pager, in Rust. It is a port of
[pagerctl.py](https://github.com/pineapple-pager-projects/pagerctl.py) that keeps its behavior:
the same pixels on the screen, the same firmware commands and sysfs writes, and the same asset
files, behind an idiomatic Rust API.

## Features

- Rectangles, lines and circles, at any of the four rotations
- Text from `.fatlas` glyph atlases built from TrueType fonts
- Images from prewarmed `.nbg`/`.nspr` blobs, at every rotation
- Buttons read on a background thread, with wait, poll and event-queue APIs
- LEDs, buzzer and RTTTL ringtones, vibration, backlight and the status LED
- `pagerctl-assetgen`, a host tool that builds the fonts and images, byte for byte as pagerctl.py's
  `build_assets.py` does
- A demo payload, ready to copy onto a Pager

## Install

```sh
cargo add pagerctl                         # the library
cargo install --locked pagerctl-assetgen   # the asset builder, on your host
```

**Stability:** pagerctl-rs is pre-1.0. Following Cargo's semver rules for 0.x versions, a minor
bump (0.1 → 0.2) may contain breaking changes; patch releases (0.1.0 → 0.1.1) won't. Depend on
`pagerctl = "0.1"` to get fixes without breaking changes.

## Using the library

```rust
use pagerctl::{Color, Font, Pager};

fn main() -> std::io::Result<()> {
    // On the device; or off it, in memory, with PAGERCTL_FAKE=1.
    let mut p = Pager::open()?;
    let roboto = Font::load("fonts/Roboto-Regular.ttf")?; // reads fonts/Roboto-Regular.fatlas
    p.clear(Color::rgb(0, 0, 51));
    p.draw_ttf_centered(90, "Hello, Pager", Color::YELLOW, &roboto, 24.0);
    p.flip()?;
    p.wait_button(); // any button; returns at once if there is no input
    Ok(())
} // dropping the Pager stops input and releases the UI
```

Fonts and images are the files pagerctl.py uses: a `.fatlas` atlas per font, and an `.r565` plus
prewarmed `prewarm/<name>.<w>x<h>.r<rot>.nbg`/`.nspr` blobs per image. The library reads only
those, never the `.ttf` or source image. The full API is on [docs.rs](https://docs.rs/pagerctl),
and [`crates/pagerctl-demo`](crates/pagerctl-demo/src/main.rs) uses every part of it.

## Building assets

`pagerctl-assetgen` runs on the host and writes each asset next to its source, as upstream's
`tools/build_assets.py` does:

```sh
pagerctl-assetgen --root <dir> all            # build_assets.py with no flags: fonts and images
pagerctl-assetgen --root <dir> fonts --sizes 8-40 --rot 0,270
pagerctl-assetgen --root <dir> images
pagerctl-assetgen --root <dir> prewarm [--theme <name>]
```

It needs FreeType 2.14 or newer: `brew install freetype pkgconf` on macOS, or
`apt install libfreetype-dev pkg-config` on Ubuntu 26.04 or later. Its
[README](crates/pagerctl-assetgen/README.md) covers each command and the details of matching
`build_assets.py`.

## Building for the Pager

The Pager is an MT7628 (MIPS 24KEc, 32-bit little-endian) running OpenWrt on musl. Rust's
`mipsel-unknown-linux-musl` is a tier-3 target, so the build needs:

- a nightly toolchain, with `rust-src`, to build the standard library;
- Zig and `cargo-zigbuild`, as the C compiler and linker. Any install of Zig works: a `zig` on
  `PATH`, or the Zig project's `ziglang` wheel from PyPI. cargo-zigbuild tries
  `python3 -m ziglang` before `zig`, so a stray `ziglang` in your Python wins over the `zig` on
  `PATH`.

This repository pins the versions CI tests with in `tools/toolchain.env` (`NIGHTLY`,
`ZIG_VERSION`, and the wheel's `ZIG_WHEEL_SHA256`). To build the demo payload with them:

```sh
. tools/toolchain.env
rustup toolchain install "$NIGHTLY" --profile minimal --component rust-src
cargo install cargo-zigbuild --locked
cargo "+$NIGHTLY" zigbuild --release -Z build-std=std,panic_abort \
  --target "$MIPS_TARGET" -p pagerctl-demo
tools/package-payload.sh "target/$MIPS_TARGET/release/pagerctl-demo" target/payload/pagerctl-rs
```

In this workspace, always pass `-p` with device crates only, never `--workspace`:
`pagerctl-assetgen` is host-only and doesn't build for MIPS.

Your own project needs the same setup for the target:

| What | How | Why |
|---|---|---|
| A plain static executable | `-C relocation-model=static` for MIPS in your `.cargo/config.toml` (below) | Zig's static-pie output fails to link on MIPS when stripped, and unstripped dies with SIGILL at the first thread start |
| No 64-bit atomics | use `AtomicBool`/`AtomicU32`, or a mutex | 32-bit MIPS has no `AtomicU64` in std |
| Hand-decoded `input_event` | already done by `pagerctl::input`, which reads the 16-byte layout itself | `libc::input_event`'s size on 32-bit musl depends on time64 settings |

```toml
# .cargo/config.toml
[target.'cfg(target_arch = "mips")']
rustflags = ["-C", "relocation-model=static"]
```

A `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` in the environment replaces the config's flags rather
than adding to them, so don't set either for a MIPS build unless it includes
`-C relocation-model=static`. [`crates/mips-smoke`](crates/mips-smoke/README.md) has the test
results behind this, and the smoke test to rerun after a toolchain change.

## Demo payload

`pagerctl-demo` ports pagerctl.py's demo and walks through every feature on the Pager. Download
the payload from the [latest release](https://github.com/wowy/pagerctl-rs/releases/latest), or
build it as above; [`payload/README.md`](payload/README.md) covers installing and running it.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) covers the repository layout, the parity tests against
pagerctl.py, and the device tests.

## License

MIT. Includes the copyright of pagerctl.py's authors, whose work this ports.
