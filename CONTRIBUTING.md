# Contributing

pagerctl-rs ports [pagerctl.py](https://github.com/pineapple-pager-projects/pagerctl.py), and
pagerctl.py is the reference implementation.

## Parity with upstream

The rule is to aim for parity with pagerctl.py. By default, a change keeps the port producing the
same framebuffer bytes, return values, firmware commands and sysfs writes, and keeps
`pagerctl-assetgen` writing the same asset files as upstream's `tools/build_assets.py`, byte for
byte. That includes Python quirks: a no-clip `fill_rect` that drops whole rows,
round-half-to-even, nearest-font-size ties keeping the first in file order, and so on.

Diverging is fine when there's a good reason and it's agreed on first, in an issue or in the PR's
review. Good reasons include:

- **A bug fix.** Upstream does something plainly wrong, such as a crash or corrupted output.
  Consider reporting it upstream too.
- **Not idiomatic Rust.** Ownership, error types, `Drop` in place of `cleanup()`, typed enums in
  place of magic numbers. The API can be Rust-shaped as long as what reaches the screen and the
  hardware stays the same.
- **A missing feature** that upstream doesn't have.
- **A platform limit**, such as a decoder with no pure-Rust equivalent.

A divergence is documented: in the doc comment of the item that differs (and the README if users
will notice it), and in the PR description. Keep the parity tests honest: don't change a scene so
it passes. Leave the divergent case out of the shared scene, or cover the Rust behavior with its
own test, and say why next to it. A quirk that only *looks* wrong isn't a reason to diverge.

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

## Device tests

`tools/mips-test.sh` (Linux; needs qemu-user, jq, Zig, cargo-zigbuild and the pinned nightly)
builds the device crates for mipsel and runs their tests and the smoke binary under qemu-mipsel as
a MIPS 24KEc. It refuses to run with `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` set, since
either would replace the `relocation-model=static` flag, or when the Zig cargo-zigbuild would use
isn't `ZIG_VERSION`. It finds that Zig the way cargo-zigbuild does: its `CARGO_ZIGBUILD_*`
overrides, then a working `python3 -m ziglang`, then `zig` on `PATH`. On macOS, rely on CI's `device` job. The README's
[Building for the Pager](README.md#building-for-the-pager) covers the toolchain. Always pass `-p` with device crates only (`pagerctl`, `pagerctl-demo`, `mips-smoke`), never
`--workspace`: `pagerctl-assetgen` is host-only.

## Toolchain and upstream bumps

- The nightly and Zig versions live only in `tools/toolchain.env`, which CI reads too. Bump them
  deliberately in their own PR, and rerun [`mips-smoke`](crates/mips-smoke/README.md) on a Pager
  afterwards.
- The pagerctl.py revision the port is checked against lives in `tools/parity/UPSTREAM_REV`.
  Bumping it is a one-line change; the parity and atlas tests then show what changed upstream.

## CI workflows

- Every action in `.github/` is pinned to a full commit SHA with its version in a comment, and the
  repository requires this. To bump an action, take the SHA from
  `gh api repos/<owner>/<action>/commits/<tag> --jq .sha`. `dtolnay/rust-toolchain` has no tags:
  pin a `master` commit and always pass `toolchain:`.
- The device build (toolchain, qemu tests, packaging and the fake-mode demo run) lives in the
  composite action `.github/actions/device-build`, shared by `ci.yml`'s `device` job and
  `release.yml`. Change it there, so the two can't drift. It stays a composite action, not a
  reusable workflow, because branch protection requires the check by the name `device`.
- Dependabot (`.github/dependabot.yml`) opens weekly PRs for the cargo dependencies and for the
  actions in both `.github/workflows` and `.github/actions/device-build`, keeping the SHA pins
  and their version comments. It moves `dtolnay/rust-toolchain`'s untagged pin to the latest
  `master` commit but leaves the comment alone, so update the date in `master (date)` by hand
  in its PR. The nightly and Zig pins in `tools/toolchain.env` stay manual.

## Releasing

Releases come from CI. A `vX.Y.Z` tag runs `.github/workflows/release.yml`, which checks the
release, builds and tests the demo payload, then, once approved in the `release` environment,
publishes `pagerctl` and `pagerctl-assetgen` to crates.io (trusted publishing, no stored token)
and creates the GitHub release with the payload.

1. In a PR, bump `version` in `crates/pagerctl/Cargo.toml` and `crates/pagerctl-assetgen/Cargo.toml`
   and the `pagerctl` entry in the root `Cargo.toml`'s `workspace.dependencies`. In
   `CHANGELOG.md`, turn `[Unreleased]` into `## [X.Y.Z] - YYYY-MM-DD`, add an empty
   `[Unreleased]` above it, and update the link references at the bottom. Commit the updated
   `Cargo.lock` too (`cargo update --workspace`): the release publishes with `--locked`.
   `tools/release-check.sh vX.Y.Z` checks all of this locally, and
   `tools/release-notes.sh X.Y.Z` prints the release notes it will produce.
2. Merge the PR, then tag its merge commit, not whatever is at the tip of main by then, and push
   the tag (only admins can push `v*` tags):
   ```sh
   git fetch origin
   sha=$(gh pr view <release PR> --json mergeCommit --jq .mergeCommit.oid)
   git tag -a vX.Y.Z -m vX.Y.Z "$sha" && git push origin vX.Y.Z
   ```
3. Approve the `release` deployment when the build has passed.

If a run fails part way, fix the cause and rerun the failed jobs. Publishing skips a crate whose
version is already on crates.io, and the release step uploads the assets again if the release
already exists, so a rerun picks up where the last one stopped. Never move or reuse a tag (crates.io versions are permanent): if the tagged commit
itself is wrong, release the next patch version instead.
