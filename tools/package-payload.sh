#!/usr/bin/env bash
# Assemble the demo payload: payload.sh, the pagerctl-demo binary, and the fonts and test image
# from the pagerctl.py checkout (at the revision in tools/parity/UPSTREAM_REV), laid out as the
# demo expects them.
#
#     tools/package-payload.sh <pagerctl-demo binary> <output dir>
#
# The checkout is ../pagerctl.py next to this repo, or $PAGERCTL_PY_REPO. Only the prebuilt
# assets are copied (the .fatlas atlases, not the .ttf fonts); nothing from it is committed here.
set -euo pipefail

if [ $# -ne 2 ]; then
    echo "usage: $0 <pagerctl-demo binary> <output dir>" >&2
    exit 2
fi
bin=$1
out=$2
root="$(cd "$(dirname "$0")/.." && pwd)"
repo=${PAGERCTL_PY_REPO:-$root/../pagerctl.py}
module="$repo/payloads/user/utilities/pagerctl"

if [ ! -f "$module/pagerctl.py" ]; then
    echo "package-payload: no pagerctl.py checkout at $repo (set PAGERCTL_PY_REPO)" >&2
    exit 1
fi
pinned=$(cat "$root/tools/parity/UPSTREAM_REV")
head=$(git -C "$repo" rev-parse HEAD)
if [ "$head" != "$pinned" ]; then
    echo "package-payload: $repo is at $head, not the pinned $pinned" >&2
    exit 1
fi

# Replace an earlier payload, but never a directory that holds anything else.
if [ -d "$out" ] && [ -n "$(ls -A "$out")" ] && [ ! -f "$out/payload.sh" ]; then
    echo "package-payload: $out is not empty and holds no payload.sh; not replacing it" >&2
    exit 1
fi
rm -rf "$out"
mkdir -p "$out/fonts" "$out/images/prewarm"
install -m 755 "$root/payload/payload.sh" "$out/payload.sh"
install -m 755 "$bin" "$out/pagerctl-demo"
cp "$module"/fonts/*.fatlas "$out/fonts/"
cp "$module/images/test_image.jpg" "$module/images/test_image.jpg.r565" "$out/images/"
cp "$module"/images/prewarm/* "$out/images/prewarm/"
echo "package-payload: $out"
(cd "$out" && find . -type f | sort)
