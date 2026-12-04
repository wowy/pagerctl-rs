# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

A Rust port of [pagerctl.py](https://github.com/pineapple-pager-projects/pagerctl.py), the graphics,
input and hardware library for the WiFi Pineapple Pager (MT7628, MIPS 24KEc, 32-bit little-endian,
OpenWrt/musl). **pagerctl.py is the reference implementation, and the rule is to aim for parity
with it**: by default the port produces the same framebuffer bytes, return values, firmware
commands and sysfs writes, and `pagerctl-assetgen` writes the same asset files as upstream's
`tools/build_assets.py`, byte for byte. Python quirks (no-clip `fill_rect` that drops whole rows,
round-half-to-even, nearest-font-size ties keeping the first in file order, and so on) are
preserved deliberately.

Diverging needs a good reason (a bug fix, not idiomatic Rust, a missing feature, a platform limit)
**and the user's agreement first**: propose it, don't just do it. An agreed divergence is
documented in the differing item's doc comment and the PR, and the parity tests stay honest (never
edit a scene to make it pass). `CONTRIBUTING.md` § "Parity with upstream" has the full rule.

The upstream checkout lives next to this repo at `../pagerctl.py` (or `$PAGERCTL_PY_REPO`) and
must be at the commit in `tools/parity/UPSTREAM_REV` with no local edits. Bumping upstream is a
one-line change to that file; parity failures then show what changed.

## Commands

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo test -p pagerctl --lib font::            # one module's unit tests
cargo test -p pagerctl --test parity           # all parity scenes (one test, needs python3 + upstream)
cargo test -p pagerctl-assetgen --test atlas   # atlases vs upstream's committed .fatlas files
```

- Without the upstream checkout, the parity and atlas tests skip locally and **fail when `CI` is
  set**.
- `pagerctl-assetgen` links the system FreeType via pkg-config and needs **FreeType ≥ 2.14** at
  run time (2.13 hints PressStart2P differently). macOS: `brew install freetype pkgconf`.
- Image/prewarm parity against Pillow (needs Pillow 13.0.0 + numpy in a venv; `.venv/` is
  gitignored):
  `cargo build --release -p pagerctl-assetgen && .venv/bin/python tools/parity/assets_parity.py target/release/pagerctl-assetgen`

### Device (mipsel) build

```sh
. tools/toolchain.env   # NIGHTLY, ZIG_VERSION, MIPS_TARGET: the single source of toolchain pins
cargo "+$NIGHTLY" zigbuild --release -Z build-std=std,panic_abort --target "$MIPS_TARGET" -p pagerctl-demo
tools/package-payload.sh "target/$MIPS_TARGET/release/pagerctl-demo" target/payload/pagerctl-rs
tools/mips-test.sh      # Linux only (qemu-user); on macOS rely on CI's device job
```

- **Never set `RUSTFLAGS`/`CARGO_ENCODED_RUSTFLAGS`**: they replace `.cargo/config.toml`'s
  `-C relocation-model=static`, and static-pie from Zig 0.17.1 dies with SIGILL at the first
  thread start on MIPS. CI uses `clippy -- -D warnings` instead.
- **Always `-p` with device crates only** (`pagerctl`, `pagerctl-demo`, `mips-smoke`), never
  `--workspace`: `pagerctl-assetgen` is host-only (FreeType, image) and must not be added to
  `mips-test.sh`'s `PACKAGES`.
- No `AtomicU64` on 32-bit MIPS: use `AtomicBool`/`AtomicU32`, or put 64-bit state behind a mutex.

## Architecture

Workspace crates:

- `crates/pagerctl`: the library. `Pager<B: Backend>` owns a native 222×480 RGB565 back buffer;
  all drawing maps logical coordinates through the current `Rotation` to native ones (default
  270°, so `flip` reverses the buffer for 90/270). Everything that touches the OS goes through the
  `Backend` trait (`backend.rs`): framebuffer, firmware commands, evdev input, sysfs.
  `DeviceBackend` is the real device; `FakeBackend` keeps it all in memory and records commands
  and sysfs writes, which is what tests and parity use. `Pager::open()` picks one from
  `PAGERCTL_FAKE` / `PAGERCTL_EXTERNAL_TAKEOVER` and returns `Pager<AnyBackend>`; dropping the
  `Pager` stops input and releases the UI takeover.
  - `font.rs`/`text.rs`: `.fatlas` atlases (glyph spans per rotation and size), parsed with bounds
    checks into errors, never panics.
  - `image.rs`: `.r565` gives an image's size; drawing uses prewarmed native `.nbg`/`.nspr`
    blobs at `prewarm/<name>.<w>x<h>.r<rot>.<ext>`.
  - `input.rs`: a poll-based reader thread decoding the 16-byte `input_event` by hand (not
    `libc::input_event`, whose 32-bit musl layout varies).
  - `hw.rs`: LEDs, buzzer/RTTTL, vibrate, backlight via sysfs and firmware commands.
  - `formats.rs`: writers for all four asset formats, behind the `encode` feature so the device
    binary leaves them out.
- `crates/pagerctl-assetgen`: host CLI (`fonts`, `images`, `all`, `prewarm [--theme]`) porting
  `build_assets.py`. `atlas.rs` drives FreeType exactly as Pillow does (hinted render; advances
  from Pillow's *basic* layout, i.e. hinted, which is how upstream's committed atlases were made).
  `resample.rs` is an exact port of Pillow's bilinear resize (fixed-point taps, pass order,
  premultiplied alpha). `images.rs` reproduces Pillow's mode conversions (16-bit gray clipped,
  16-bit `tRNS` compared by low byte).
- `crates/pagerctl-demo`: port of upstream `demo.py`; packaged with `payload/payload.sh`.
- `crates/mips-smoke`: toolchain smoke test; run it after any nightly, Zig or relocation-model change.

### Parity harness

`tests/scenes/*.json` are lists of `Pager` calls. `tools/parity/render_py.py` replays each through
upstream pagerctl.py in fake mode (redirecting its `/sys/class` reads and writes to a temp tree);
`crates/pagerctl/tests/parity.rs` replays the same calls on a `FakeBackend` and compares surface,
returns, commands and sysfs writes. Mismatches write expected/actual/diff PPMs to
`target/tmp/parity/`. To support a new op, map it in `Op` in `parity.rs` (and in `render_py.py`).
Edge cases use synthetic atlases/images declared in the scene JSON; see `render_py.py`'s
docstring for the format.

## Repo rules

- Fonts and images for tests come from the upstream checkout. **Never commit Arial** (proprietary);
  it may ship only in the packaged demo payload (the CI artifact and the GitHub release assets).
- CI is Ubuntu only (`ubuntu-latest`, i.e. 26.04, for FreeType 2.14.2). The `device` job packages
  the payload under `$RUNNER_TEMP`, not `target/`, because rust-cache saves a pruned `target/`.
- Nightly and Zig versions are pinned in `tools/toolchain.env`; bump them deliberately in a PR.
- Every action is pinned to a full commit SHA with a version comment (the repo requires it). The
  device build steps live in the composite action `.github/actions/device-build`, shared by
  `ci.yml`'s `device` job (a required check by that name) and `release.yml`.
- Releases come only from `release.yml` on a pushed `vX.Y.Z` tag (crates.io trusted publishing,
  approval in the `release` environment). `tools/release-check.sh` and `tools/release-notes.sh`
  are its checks and its notes. Record changes in `CHANGELOG.md` under `[Unreleased]`.
- Use American spelling everywhere in the repo: code, identifiers, comments, docs and test data
  names (color, gray, optimize, behavior, signaled, center, license). Names that come from
  outside (upstream pagerctl.py, Pillow, crate APIs) keep their own spelling.
