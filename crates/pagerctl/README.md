# pagerctl

Graphics, input and hardware library for the Hak5 WiFi Pineapple Pager, in Rust. It is a port of
[pagerctl.py](https://github.com/pineapple-pager-projects/pagerctl.py) that keeps its behavior:
the same pixels on the screen, the same firmware commands and sysfs writes, and the same asset
files. A Python payload and a Rust one can share fonts and images, and switching from one to the
other changes nothing on screen.

- Rectangles, lines and circles, at any of the four rotations
- Text from `.fatlas` glyph atlases built from TrueType fonts
- Images from prewarmed `.nbg`/`.nspr` blobs, at every rotation
- Buttons read on a background thread, with wait, poll and event-queue APIs
- LEDs, buzzer and RTTTL ringtones, vibration, backlight and the status LED

**Stability:** pagerctl-rs is pre-1.0. Following Cargo's semver rules for 0.x versions, a minor
bump (0.1 → 0.2) may contain breaking changes; patch releases (0.1.0 → 0.1.1) won't. Depend on
`pagerctl = "0.1"` to get fixes without breaking changes.

## Example

```rust,no_run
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

`Pager::open` reads two environment variables:

- `PAGERCTL_FAKE=1` draws into memory instead of `/dev/fb0` and skips the hardware, so the same
  program runs on a laptop or in CI.
- `PAGERCTL_EXTERNAL_TAKEOVER=1` leaves the UI takeover to the payload script (as pagerctl.py's
  `payload.sh` does), so the program neither takes it nor releases it.

For tests, `Pager::with_backend` takes a `FakeBackend`, which records every firmware command and
sysfs write.

## Assets

The library reads prebuilt assets, never `.ttf` files or source images: a `.fatlas` atlas per
font, and an `.r565` plus prewarmed `prewarm/<name>.<w>x<h>.r<rot>.nbg`/`.nspr` blobs per image.
They are the files pagerctl.py uses, so assets from a pagerctl.py payload work as they are. To
build them on a host, install
[`pagerctl-assetgen`](https://crates.io/crates/pagerctl-assetgen), a port of pagerctl.py's
`tools/build_assets.py` that writes the same files byte for byte:

```sh
cargo install --locked pagerctl-assetgen
pagerctl-assetgen --root my-payload all       # .fatlas for every font, .r565 for every image
pagerctl-assetgen --root my-payload prewarm   # .nbg/.nspr for the themes under my-payload/themes
```

## Building for the Pager

The Pager is an MT7628 (MIPS 24KEc, 32-bit little-endian) running OpenWrt on musl. Rust's
`mipsel-unknown-linux-musl` target is tier 3, so you need:

- a nightly toolchain with `rust-src`, to build the standard library
  (`-Z build-std=std,panic_abort`);
- [`cargo-zigbuild`](https://github.com/rust-cross/cargo-zigbuild) and Zig, as the C compiler and
  linker;
- `-C relocation-model=static` for the MIPS target in your project's `.cargo/config.toml`, because
  Zig's static-pie output dies with SIGILL when the first thread starts on the Pager, and
  pagerctl starts one to read input:

  ```toml
  [target.'cfg(target_arch = "mips")']
  rustflags = ["-C", "relocation-model=static"]
  ```

  A `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` in the environment replaces these flags, so don't set
  either for a MIPS build unless it carries the same flag.

```sh
cargo +nightly zigbuild --release -Z build-std=std,panic_abort --target mipsel-unknown-linux-musl
```

The [repository](https://github.com/wowy/pagerctl-rs) pins the nightly and Zig versions that CI
tests with, in `tools/toolchain.env`. Its demo payload is a complete example of a Pager payload
built this way.

## License

MIT, including the copyright notices of pagerctl.py's authors, whose work this ports.
