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
# This follows cargo-zigbuild's own lookup (src/zig/locate.rs, 0.24): CARGO_ZIGBUILD_ZIG_COMMAND
# (plus _ARGS) if it names a file that exists; otherwise `python -m ziglang`, with python from
# CARGO_ZIGBUILD_PYTHON_PATH (default python3), if its `version` prints a version of at least
# 0.9; otherwise `zig`, from CARGO_ZIGBUILD_ZIG_PATH (default zig), on the same terms.

# Prints the version `<command> version` reports, if it is one cargo-zigbuild would accept.
# Like cargo-zigbuild, this reads only stdout and ignores the exit status.
zig_candidate_version() {
    local out
    out=$("$@" version 2>/dev/null) || true
    out=${out//[[:space:]]/}
    if [[ $out =~ ^([0-9]+)\.([0-9]+)\.[0-9]+([-+].*)?$ ]] &&
        { [ "${BASH_REMATCH[1]}" -gt 0 ] || [ "${BASH_REMATCH[2]}" -ge 9 ]; }; then
        echo "$out"
    fi
}

zig=()
zig_version=
if [ -n "${CARGO_ZIGBUILD_ZIG_COMMAND:-}" ] && [ -e "$CARGO_ZIGBUILD_ZIG_COMMAND" ]; then
    # Split on whitespace, as cargo-zigbuild does.
    read -ra zig_args <<<"${CARGO_ZIGBUILD_ZIG_COMMAND_ARGS:-}"
    zig=("$CARGO_ZIGBUILD_ZIG_COMMAND" "${zig_args[@]}")
    zig_version=$(zig_candidate_version "${zig[@]}")
else
    for candidate in "${CARGO_ZIGBUILD_PYTHON_PATH:-python3} -m ziglang" "${CARGO_ZIGBUILD_ZIG_PATH:-zig}"; do
        read -ra zig <<<"$candidate"
        zig_version=$(zig_candidate_version "${zig[@]}")
        [ -n "$zig_version" ] && break
    done
fi
if [ -z "$zig_version" ]; then
    echo "mips-test: found no working Zig the way cargo-zigbuild looks (python3 -m ziglang, then zig on PATH)" >&2
    exit 2
fi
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
