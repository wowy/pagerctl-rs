#!/usr/bin/env bash
# Build the device crates' tests, and the smoke and demo binaries, for mipsel the same way as a
# release build, then run the tests and the smoke binary under qemu-mipsel as a MIPS 24KEc.
# Linux only: needs qemu-user, jq, cargo-zigbuild, and the Zig and nightly (with rust-src)
# named in tools/toolchain.env. It checks the Zig version before building.
#
# Never export RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS around this script: either replaces the MIPS
# relocation-model=static in .cargo/config.toml (see the comment there).
set -euo pipefail
# Keep set -e inside $(...) too: release_bin runs there.
shopt -s inherit_errexit

cd "$(dirname "$0")/.."
# shellcheck source=tools/toolchain.env
. tools/toolchain.env

for var in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS; do
    if [ -n "${!var:-}" ]; then
        echo "mips-test: $var is set; it would drop the MIPS relocation model" >&2
        exit 2
    fi
done

# Check the Zig that cargo-zigbuild will use is the one CI pins, as CI's "Check Zig" step does.
# cargo-zigbuild runs `python3 -m ziglang` when python3 has that module, and only otherwise the
# `zig` on PATH, so check whichever of the two it will pick.
if python3 -c 'import ziglang' 2>/dev/null; then
    zig=(python3 -m ziglang)
elif command -v zig >/dev/null; then
    zig=(zig)
else
    echo "mips-test: no Zig found (neither python3's ziglang nor zig on PATH)" >&2
    exit 2
fi
zig_version=$("${zig[@]}" version)
if [ "$zig_version" != "$ZIG_VERSION" ]; then
    echo "mips-test: cargo-zigbuild would use Zig $zig_version (${zig[*]}); tools/toolchain.env pins $ZIG_VERSION" >&2
    exit 2
fi

# Crates built for the device. Never --workspace: host-only crates do not build for MIPS.
PACKAGES=(-p pagerctl -p pagerctl-demo -p mips-smoke)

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

# Builds a release binary, checks it is a plain static executable (not static-pie: see
# .cargo/config.toml), and prints its path. Runs in $(...), so failures exit, which set -e
# carries out of the assignment.
release_bin() {
    local name=$1 bin
    build --release --bin "$name" >"$json"
    bin=$(jq -r --arg n "$name" 'select(.reason == "compiler-artifact" and .target.name == $n and .executable != null) | .executable' "$json")
    if [ -z "$bin" ]; then
        echo "mips-test: no $name executable was built" >&2
        exit 1
    fi
    file "$bin" >&2
    # Not `file | grep -q`: under pipefail, grep exiting early can fail the pipeline.
    if grep -q 'pie executable' <<<"$(file "$bin")"; then
        echo "mips-test: $name is PIE; expected a plain static executable" >&2
        exit 1
    fi
    echo "$bin"
}

echo "== smoke =="
smoke=$(release_bin mips-smoke)
qemu-mipsel "$smoke" || status=1

# The demo itself runs in CI from the packaged payload (tools/package-payload.sh), with assets.
echo "== demo =="
demo=$(release_bin pagerctl-demo)
ls -l "$demo"

exit "$status"
