# mips-smoke

Toolchain smoke test for the Pager (not published). It prints the architecture, pointer width,
CPU model and `input_event` size, checks that libc's `input_event` matches the 16-byte layout
`pagerctl::input` decodes, and starts a thread. A clean exit is the check that matters: a broken
static-pie build prints its first lines and then dies with SIGILL when the thread starts.

Run it under qemu-mipsel (`tools/mips-test.sh`, Linux; CI's `device` job does this and uploads
the binary) and on a Pager after any change to the pinned nightly, the Zig version, or the
relocation model in `.cargo/config.toml`.

```sh
. tools/toolchain.env
cargo "+$NIGHTLY" zigbuild --release -Z build-std=std,panic_abort --target "$MIPS_TARGET" -p mips-smoke
scp "target/$MIPS_TARGET/release/mips-smoke" root@<pager>:/tmp/ && ssh root@<pager> /tmp/mips-smoke
```

## Why `relocation-model=static`

The workspace links MIPS binaries as plain static executables (`-C relocation-model=static` in
`.cargo/config.toml`), not Rust's default static-pie. This was first worked out in wartui PR #402
on Zig 0.16: there, a stripped static-pie build fails to link on MIPS, and an unstripped one links
but leaves a function pointer the startup code should relocate pointing at the image base, so the
first thread start dies with SIGILL.

### Zig 0.17.1

Zig 0.17.1 is still affected, in both ways wartui found on 0.16. The stripped static-pie link
fails on undefined symbols in Zig's own libc (`heap.SmpAllocator.alloc`,
`heap.PageAllocator.map`, referenced by `zigc`). The unstripped one links, prints, then dies with
SIGILL when it starts a thread. So the `relocation-model=static` flag stays.

`mips-smoke` built with nightly-2026-12-01 and cargo-zigbuild 0.24.1, linked on macOS and run on
the Pager (MIPS 24KEc V5.5):

| Relocation model | Strip | Links | Pager |
|---|---|---|---|
| `pic` (static-pie) | yes | **no**: undefined `heap.SmpAllocator.alloc` | — |
| `pic` (static-pie) | no | yes (static-pie, 2.0 MB) | **SIGILL** after the prints, at the thread start (exit 132) |
| `static` | yes | yes (static, 503 KB) | runs, thread ok, exit 0 |
| `static` | no | yes (static, 1.9 MB) | runs, thread ok, exit 0 |

All builds report a 16-byte `input_event` from the device's libc, matching `pagerctl::input`.

To reproduce the static-pie rows, build with `RUSTFLAGS="-C relocation-model=pic"` (this is the
one time to set `RUSTFLAGS` for a MIPS build). For the unstripped rows, add
`--config profile.release.strip=false`. Rerun the table on a Pager before dropping the flag after
a Zig bump.
