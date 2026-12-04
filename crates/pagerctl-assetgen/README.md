# pagerctl-assetgen

Host-side asset builder for [`pagerctl`](https://crates.io/crates/pagerctl), the Rust graphics
library for the Hak5 WiFi Pineapple Pager. It is a port of
[pagerctl.py](https://github.com/pineapple-pager-projects/pagerctl.py)'s `tools/build_assets.py`
and writes the same files byte for byte: `.fatlas` glyph atlases for fonts, `.r565` files for
images, and prewarmed `.nbg`/`.nspr` blobs for theme backgrounds and sprites. The assets work with
both pagerctl and pagerctl.py.

**Stability:** pagerctl-rs is pre-1.0. Following Cargo's semver rules for 0.x versions, a minor
bump (0.1 → 0.2) may contain breaking changes; patch releases (0.1.0 → 0.1.1) won't. For
pagerctl-assetgen, that covers both the command line and the asset files it writes.

## Install

```sh
cargo install --locked pagerctl-assetgen
```

It links the system FreeType through pkg-config, and needs **FreeType 2.14 or newer**:

- macOS: `brew install freetype pkgconf`
- Ubuntu 26.04 or later: `apt install libfreetype-dev pkg-config`

Ubuntu 24.04's FreeType 2.13 builds, but `pagerctl-assetgen` refuses it at run time: 2.13 hints
some fonts' bytecode differently (PressStart2P's strokes land on different pixels), so its atlases
wouldn't match upstream's. Upstream's atlases were built with 2.14.3, the version Pillow 13
bundles.

## Usage

Each asset is written next to its source, as `build_assets.py` does:

```sh
pagerctl-assetgen --root <dir> all                                  # build_assets.py with no flags
pagerctl-assetgen --root <dir> fonts --sizes 8-40 --rot 0,270
pagerctl-assetgen --root <dir> images
pagerctl-assetgen --root <dir> prewarm [--theme <name>]
```

- `fonts`: a `<font>.fatlas` for every `.ttf` and `.otf` under `--root`, at each pixel size
  (`8-40`, or a list such as `10,12,16`) and rotation.
- `images`: a `<file>.r565` for every `.png` and `.bmp` under `--root`. An image that won't
  decode is reported and skipped. As with Pillow, a file is read by its contents, so a `.png`
  that holds a JPEG, GIF, TIFF, WebP, ICO, PNM, TGA, DDS or QOI image works too. (AVIF is the
  one format Pillow reads that is left out: it has no pure-Rust decoder.)
- `all`: `fonts` then `images`, with the defaults.
- `prewarm`: for each theme in `<root>/themes` (or just `--theme`), native `.nbg` backgrounds
  and `.nspr` status sprites in `prewarm/` beside their sources, at the sizes the theme's
  `theme.json` gives.

`fonts` and `images` skip any directory whose path contains `prewarm`. A directory that can't be
read is skipped with a warning, as `os.walk` skips it; only an unreadable `--root` is an error.

## Compatibility with build_assets.py

The output is byte-identical to `build_assets.py`'s, which renders with Pillow: fonts are
rendered through FreeType the way Pillow drives it, and images go through ports of Pillow's mode
conversions and bilinear resize. The exceptions are JPEG and lossy WebP sources: their decoders
round differently from Pillow's libjpeg-turbo and libwebp, so a pixel can be a level off.

## License

MIT, including the copyright notices of pagerctl.py's authors, whose work this ports.
