# pagerctl-rs

Rust port of [pagerctl.py](https://github.com/pineapple-pager-projects/pagerctl.py), the graphics,
input and hardware library for the WiFi Pineapple Pager. The Python library is the reference
implementation: this port aims for the same pixels and the same side effects, behind an idiomatic
Rust API.

**Status:** phase 8, the asset builder. The library draws rectangles, lines, circles, text from
`.fatlas` glyph atlases, and prewarmed `.nbg`/`.nspr` images at every rotation, matching
pagerctl.py pixel for pixel; reads the buttons on a background thread; and drives the LEDs,
buzzer, backlight, ringtones, vibration and status LED, with the same firmware commands and sysfs
writes. `pagerctl-demo` ports pagerctl.py's demo and ships as a payload. `pagerctl-assetgen` ports
upstream's `build_assets.py` and builds the same atlases and image blobs, byte for byte.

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

Fonts and images are the files pagerctl.py uses, built on a host by `pagerctl-assetgen` (see
[Building assets](#building-assets)): a `.fatlas` atlas per font, and an `.r565` plus prewarmed
`prewarm/<name>.<w>x<h>.r<rot>.nbg`/`.nspr` blobs per image. The library reads only those, never
the `.ttf` or source image. `crates/pagerctl-demo` uses every part of the API.

## Building assets

`pagerctl-assetgen` runs on the host and writes each asset next to its source, as upstream's
`tools/build_assets.py` does:

```sh
cargo run --release -p pagerctl-assetgen -- --root <dir> all            # build_assets.py with no flags
cargo run --release -p pagerctl-assetgen -- --root <dir> fonts --sizes 8-40 --rot 0,270
cargo run --release -p pagerctl-assetgen -- --root <dir> images
cargo run --release -p pagerctl-assetgen -- --root <dir> prewarm [--theme <name>]
```

- `fonts`: a `<font>.fatlas` for every `.ttf` and `.otf` under `--root`, at each pixel size
  (`8-40`, or a list such as `10,12,16`) and rotation.
- `images`: a `<file>.r565` for every `.png` and `.bmp` under `--root`. An image that won't
  decode is reported and skipped. As with Pillow, a file is read by its contents, so a `.png`
  that holds a JPEG, GIF, TIFF, WebP, ICO, PNM, TGA, DDS or QOI image works too. (AVIF is the
  one format Pillow reads that is left out: it has no pure-Rust decoder.)
- `prewarm`: for each theme in `<root>/themes` (or just `--theme`), native `.nbg` backgrounds
  and `.nspr` status sprites in `prewarm/` beside their sources, at the sizes the theme's
  `theme.json` gives.

`fonts` and `images` skip any directory whose path contains `prewarm`. A directory that can't be
read is skipped with a warning, as `os.walk` skips it; only an unreadable `--root` is an error.

The output is byte-identical to `build_assets.py`'s, which renders with Pillow. For fonts,
`pagerctl-assetgen` drives FreeType the way Pillow does. For images, it ports Pillow's conversions
and bilinear resize. The exceptions are JPEG and lossy WebP sources: their decoders round
differently from Pillow's libjpeg-turbo and libwebp, so a pixel can be a level off. Two details
govern the atlases:

- **FreeType 2.14 or newer.** `pagerctl-assetgen` links the system FreeType and refuses to build
  atlases with an older one. FreeType 2.13 hints some fonts' bytecode differently: in
  PressStart2P the strokes land on different pixels. Upstream's atlases were built with
  2.14.3, the version Pillow 13 bundles.
- **Pillow's basic layout.** Pillow takes glyph advances from HarfBuzz when it can load
  libfribidi, and from FreeType's hinted metrics when it can't. The two differ by a pixel for
  some glyphs. Upstream's atlases use the hinted ones, and so does `pagerctl-assetgen`.


## Layout

| Path | What |
|---|---|
| `crates/pagerctl` | the library |
| `crates/pagerctl-demo` | port of pagerctl.py's `demo.py` |
| `crates/pagerctl-assetgen` | host-side asset builder, port of pagerctl.py's `tools/build_assets.py` |
| `payload/` | the demo's Pager payload (`payload.sh`) and how to install it |
| `tools/package-payload.sh` | assembles the payload: binary, `payload.sh`, and upstream's fonts and test image |
| `crates/mips-smoke` | toolchain smoke test: run after any nightly, Zig or relocation-model change |
| `tools/toolchain.env` | pinned nightly, Zig version and target for the device build |
| `tools/mips-test.sh` | builds the device crates' tests for mipsel and runs them under qemu-mipsel (Linux) |
| `tools/parity/UPSTREAM_REV` | the pagerctl.py commit this port is checked against |
| `tools/parity/render_py.py` | replays scenes through pagerctl.py's fake framebuffer |
| `tools/parity/assets_parity.py` | compares `pagerctl-assetgen` with `build_assets.py` on synthetic images |
| `tests/scenes/` | parity scenes, shared by pagerctl.py and the port |

## Host development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`pagerctl-assetgen` links the system FreeType through pkg-config, and its tests need FreeType 2.14
or newer. Install it with `brew install freetype pkgconf` on macOS, or with
`apt install libfreetype-dev pkg-config` on Ubuntu 26.04 or later. Ubuntu 24.04 has FreeType
2.13, which builds but is refused at run time. The device build doesn't need FreeType.

### Parity tests

`crates/pagerctl/tests/parity.rs` checks the port against pagerctl.py. Each scene in
`tests/scenes/` is a list of `Pager` calls:

```json
{
  "description": "Clear at the default 270° rotation.",
  "ops": [["clear", [4660]], ["flip", []]]
}
```

`tools/parity/render_py.py` runs every scene through pagerctl.py with `PAGERCTL_FAKE=1`, and the
test runs the same calls through the Rust API on a `FakeBackend`. They must agree byte for byte on
the final framebuffer, on each call's return value, on the firmware commands run (including
`UI_TAKEOVER` and `UI_RELEASE`), and on the writes to `/sys/class` (LEDs, buzzer, backlight). On a
mismatch, expected, actual and diff images (PPM, native
orientation) go to `target/tmp/parity/`.

The test needs `python3` (standard library only) and the pagerctl.py checkout next to this one, at
`../pagerctl.py`, or wherever `PAGERCTL_PY_REPO` points. The checkout must be on the revision in
`tools/parity/UPSTREAM_REV`. Without a checkout, the test skips locally and fails in CI. To add an
op, map it in `Op` in `parity.rs`.

Text and image scenes use the fonts and the test image in the upstream checkout, `Arial`
included as the built-in font, and nothing from them is committed here. A font argument is
`{"font": "Roboto-Regular"}` and an image argument `{"image": "test_image.jpg"}`. Edge cases the
upstream assets don't cover use synthetic atlases and images, declared in the scene as JSON and
written by `render_py.py`; its docstring has the format.

Hardware scenes declare a `"sysfs"` tree of files below `/sys/class`. `render_py.py` points
pagerctl.py's `open()` and `os.listdir()` at a temporary copy of it, so upstream's code runs
unchanged and never touches the host's real sysfs, and lets through the LED and buzzer writes
that fake mode would skip. The Rust side loads the same tree into the `FakeBackend`.

### Asset parity

`crates/pagerctl-assetgen/tests/atlas.rs` builds atlases for the fonts in the upstream checkout,
with `build_assets.py`'s defaults, and requires them to equal the `.fatlas` files upstream
commits. It needs no Python.

`tools/parity/assets_parity.py` covers images. It generates:

- PNGs and BMPs in the modes Pillow reads: palette, gray, 16-bit, alpha and `tRNS`;
- other formats saved under a `.png` name;
- a directory that can't be read;
- three themes with backgrounds and sprites that are scaled up, down and not at all.

It runs `build_assets.py` and `pagerctl-assetgen` on copies of the tree, then requires every output
file to match. A JPEG source only has to decode to the same size. The script needs Pillow and
numpy:

```sh
python3 -m venv .venv && .venv/bin/pip install pillow==13.0.0 numpy==2.5.5
cargo build --release -p pagerctl-assetgen
.venv/bin/python tools/parity/assets_parity.py target/release/pagerctl-assetgen
```

CI runs it in the `assets-parity` job.

## Building for the Pager

The Pager is an MT7628 (MIPS 24KEc, 32-bit little-endian) running OpenWrt on musl. Rust's
`mipsel-unknown-linux-musl` is a tier-3 target, so the build needs:

- the nightly `tools/toolchain.env` pins (`NIGHTLY`), with `rust-src`, to build the standard
  library;
- the Zig version it pins (`ZIG_VERSION`) and `cargo-zigbuild`, as the C compiler and linker. Any
  install of that version works: a `zig` on `PATH`, or the Zig project's `ziglang` wheel from PyPI,
  which CI uses (hash-pinned as `ZIG_WHEEL_SHA256`). cargo-zigbuild tries `python3 -m ziglang`
  before `zig`, so a stray `ziglang` in your Python wins over the `zig` on `PATH`.

`tools/toolchain.env` is the one place the versions live, and CI reads it too. Source it, so a bump
there needs no change here:

```sh
. tools/toolchain.env
rustup toolchain install "$NIGHTLY" --profile minimal --component rust-src
cargo install cargo-zigbuild --locked
cargo "+$NIGHTLY" zigbuild --release -Z build-std=std,panic_abort \
  --target "$MIPS_TARGET" -p pagerctl-demo
tools/package-payload.sh "target/$MIPS_TARGET/release/pagerctl-demo" target/payload/pagerctl-rs
```

`payload/README.md` covers installing and running it. CI's `device` job builds the same payload,
runs it unattended in fake mode under qemu-mipsel, and uploads it as an artifact.

Always pass `-p` with device crates only, never `--workspace`: host-only crates are not meant to
build for MIPS.

What the workspace sets up for the target, and why (first worked out in wartui PR #402, on Zig 0.16):

| What | How | Why |
|---|---|---|
| A plain static executable | `.cargo/config.toml` sets `-C relocation-model=static` for MIPS | Zig 0.16's static-pie fails to link on MIPS when stripped, and unstripped dies with SIGILL at the first thread start |
| No 64-bit atomics | the library uses only `AtomicBool`/`AtomicU32` | 32-bit MIPS has no `AtomicU64` in std |
| Hand-decoded `input_event` | `pagerctl::input` reads the 16-byte layout itself | `libc::input_event`'s size on 32-bit musl depends on time64 settings |

A `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` in the environment replaces the config's flags rather
than adding to them, so don't set either for a MIPS build unless it includes
`-C relocation-model=static`. `tools/mips-test.sh` refuses to run with either set.

### Zig 0.17.1 and static-pie

Zig 0.17.1 is still affected, in both ways wartui found on 0.16. The stripped static-pie link fails
on undefined symbols in Zig's own libc (`heap.SmpAllocator.alloc`, `heap.PageAllocator.map`,
referenced by `zigc`). The unstripped one links, prints, then dies with SIGILL when it starts a
thread. So the `relocation-model=static` flag stays.

`mips-smoke` builds with nightly-2026-12-01 and cargo-zigbuild 0.24.1, linked on macOS and run on
the Pager (MIPS 24KEc V5.5):

| Relocation model | Strip | Links | Pager |
|---|---|---|---|
| `pic` (static-pie) | yes | **no**: undefined `heap.SmpAllocator.alloc` | — |
| `pic` (static-pie) | no | yes (static-pie, 2.0 MB) | **SIGILL** after the prints, at the thread start (exit 132) |
| `static` | yes | yes (static, 503 KB) | runs, thread ok, exit 0 |
| `static` | no | yes (static, 1.9 MB) | runs, thread ok, exit 0 |

All builds report a 16-byte `input_event` from the device's libc, matching `pagerctl::input`.

For the static-pie rows, build with `RUSTFLAGS="-C relocation-model=pic"`. For the unstripped
rows, add `--config profile.release.strip=false`.

## License

MIT. Includes the copyright of pagerctl.py's authors, whose work this ports.
