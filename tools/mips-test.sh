#!/usr/bin/env bash
# Build the device crates' tests (and the smoke binary) for mipsel the same way as a release
# build, then run each under qemu-mipsel as a MIPS 24KEc. Linux only: needs qemu-user, jq, Zig,
# cargo-zigbuild and the nightly named in tools/toolchain.env with rust-src.
#
# Never export RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS around this script: either replaces the MIPS
# relocation-model=static in .cargo/config.toml (see the comment there).
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=tools/toolchain.env
. tools/toolchain.env

for var in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS; do
    if [ -n "${!var:-}" ]; then
        echo "mips-test: $var is set; it would drop the MIPS relocation model" >&2
        exit 2
    fi
done

# Crates built for the device. Never --workspace: host-only crates do not build for MIPS.
PACKAGES=(-p pagerctl -p mips-smoke)

export QEMU_CPU=24KEc

build() {
    cargo "+$NIGHTLY" zigbuild -Z build-std=std,panic_abort --target "$MIPS_TARGET" \
        "${PACKAGES[@]}" --message-format=json-render-diagnostics "$@"
}

# Build output goes to a file first: a failed build inside `mapfile < <(...)` would not stop the
# script, since pipefail does not cover process substitution.
json=$(mktemp)
trap 'rm -f "$json"' EXIT

status=0

echo "== tests =="
build --tests >"$json"
mapfile -t tests < <(jq -r 'select(.reason == "compiler-artifact" and .profile.test and .executable != null) | .executable' "$json")
if [ "${#tests[@]}" -eq 0 ]; then
    echo "mips-test: no test executables were built" >&2
    exit 1
fi
for t in "${tests[@]}"; do
    echo "-- $t"
    qemu-mipsel "$t" || status=1
done

echo "== smoke =="
build --release --bin mips-smoke >"$json"
mapfile -t smoke < <(jq -r 'select(.reason == "compiler-artifact" and .target.name == "mips-smoke" and .executable != null) | .executable' "$json")
if [ "${#smoke[@]}" -eq 0 ]; then
    echo "mips-test: no smoke executable was built" >&2
    exit 1
fi
file "${smoke[0]}"
if file "${smoke[0]}" | grep -q 'pie executable'; then
    echo "mips-test: smoke binary is PIE; expected a plain static executable" >&2
    status=1
fi
qemu-mipsel "${smoke[0]}" || status=1

exit "$status"
