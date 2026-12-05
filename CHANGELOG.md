# Changelog

All notable changes to the published crates (`pagerctl`, `pagerctl-assetgen`) and the demo
payload are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the crates follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html) as Cargo applies
it to 0.x versions: a minor bump (0.1 → 0.2) may break the API, a patch release won't.

From 0.1.1 on, each GitHub release's notes are its section here, followed by links to the crates
and the demo payload's details (`tools/release-notes.sh`). The 0.1.0 release notes were written
by hand.

## [Unreleased]

## [0.1.3] - 2026-12-05

A fix to `pagerctl`'s input; the API doesn't change. `pagerctl-assetgen` changes only its
version.

### Fixed

- A button no longer stays held when the kernel drops its release. When the input buffer
  overflows (`SYN_DROPPED`), the reader reads the buttons' real state with `EVIOCGKEY` once the
  broken packet ends, and queues the presses and releases that were lost, as libevdev does. If
  the state can't be read, input carries on as before. This differs from pagerctl.py, which
  never recovers ([#6](https://github.com/wowy/pagerctl-rs/issues/6)).

## [0.1.2] - 2026-12-04

Three additions to `pagerctl`'s API; nothing existing changes. `pagerctl-assetgen` changes only
its version.

### Added

- `Font::text_width` and `Font::line_height` measure text with a `Font` alone, at a given
  rotation, so layout code can fit strings without a `Pager`. `Pager::ttf_width` and
  `Pager::ttf_height` now call them, so the two always agree
  ([#20](https://github.com/wowy/pagerctl-rs/issues/20)).
- `Pager::input` returns an `InputHandle` onto the input queue, which another thread can block
  on with `InputHandle::wait_event` (with an optional timeout), so an app that draws on one
  thread can get button presses on another the moment they come. It reads the same queue as
  `get_input_event`, and dropping the `Pager` releases its waiters
  ([#21](https://github.com/wowy/pagerctl-rs/issues/21)).
- `Pager::frame` returns the back buffer as the screen shows it at the current rotation
  (480×222 at 270°), so a screenshot tool need not undo the native mapping and `flip`'s
  reversal itself. It works on any backend and writes nothing
  ([#22](https://github.com/wowy/pagerctl-rs/issues/22)).

## [0.1.1] - 2026-12-04

The first release published by CI, from a tag, with crates.io trusted publishing. Nothing in the
crates' code or API has changed since 0.1.0.

### Changed

- The demo payload is built, tested under qemu-mipsel and attached to the release by the release
  workflow, with the same toolchain as before (`nightly-2026-12-01`, Zig 0.17.1). Zig now comes
  from the Zig project's recommended installer, which checks its signature.

## [0.1.0] - 2026-12-04

First release of pagerctl-rs: a Rust port of [pagerctl.py](https://github.com/pineapple-pager-projects/pagerctl.py),
the graphics, input and hardware library for the Hak5 WiFi Pineapple Pager. Thanks to
pagerctl.py's authors, whose work this ports. It is checked against upstream at
[`af96bd4`](https://github.com/pineapple-pager-projects/pagerctl.py/commit/af96bd4cf1aafe59ecfc948b4ecb2bd200535903)
and produces the same framebuffer bytes, return values, firmware commands and sysfs writes.

### Added

- `pagerctl`, the library: rectangles, lines and circles at any rotation, text from `.fatlas`
  atlases, prewarmed images, buttons on a background thread, LEDs, buzzer and RTTTL, vibration,
  backlight and the status LED.
- `pagerctl-assetgen`, the host-side asset builder, a port of upstream's `tools/build_assets.py`
  that writes the same files byte for byte. It needs FreeType 2.14 or newer.
- The demo payload, which walks through every feature in eight sections.

[Unreleased]: https://github.com/wowy/pagerctl-rs/compare/v0.1.3...HEAD
[0.1.3]: https://github.com/wowy/pagerctl-rs/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/wowy/pagerctl-rs/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/wowy/pagerctl-rs/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/wowy/pagerctl-rs/releases/tag/v0.1.0
