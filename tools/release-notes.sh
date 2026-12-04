#!/usr/bin/env bash
# Print the GitHub release notes for a version: its CHANGELOG.md section, then links to the crates
# and a section on the demo payload, filled in from the repo's pins. release.yml uses this as the
# release body.
#
#     tools/release-notes.sh X.Y.Z
set -euo pipefail

if [ $# -ne 1 ]; then
    echo "usage: $0 X.Y.Z" >&2
    exit 2
fi
version=$1
root="$(cd "$(dirname "$0")/.." && pwd)"
tag="v$version"

# shellcheck source=tools/toolchain.env
. "$root/tools/toolchain.env"
upstream_rev=$(tr -d '[:space:]' <"$root/tools/parity/UPSTREAM_REV")
repo_url=$(sed -nE 's/^repository = "(.*)"$/\1/p' "$root/Cargo.toml")
if [ -z "$repo_url" ]; then
    echo "release-notes: no repository in Cargo.toml" >&2
    exit 1
fi
upstream_url=https://github.com/pineapple-pager-projects/pagerctl.py
asset="pagerctl-rs-payload-$MIPS_TARGET-$tag.tar.gz"

# The section's body: from its heading to the next "## [" heading or the link references, with
# the blank lines at either end dropped. GitHub renders each newline in a release body as a line
# break, so the CHANGELOG's hard-wrapped lines are joined back: a line continues the one before it
# unless either is blank, it starts a list item, heading, quote, table row or code fence, or it is
# inside a code block.
changes=$(awk -v heading="## [$version]" '
    function flush() { if (have) print buf; have = 0 }
    index($0, heading) == 1 && (length($0) == length(heading) || substr($0, length(heading) + 1, 1) == " ") { inside = 1; next }
    !inside { next }
    /^## \[/ || /^\[[^]]+\]: / { exit }
    /^ *```/ { flush(); print; fence = !fence; next }
    fence { print; next }
    /^ *$/ { flush(); print ""; next }
    /^ *([-*+] |[0-9]+\. |#+( |$)|>|\|)/ || !have || !joinable {
        flush(); buf = $0; have = 1; joinable = $0 !~ /^ *(#+( |$)|>|\|)/; next
    }
    { sub(/^ +/, ""); buf = buf " " $0 }
    END { flush() }
' "$root/CHANGELOG.md" | sed -e '/./,$!d' | sed -e :a -e '/^\n*$/{$d;N;ba' -e '}')
if [ -z "$changes" ]; then
    echo "release-notes: CHANGELOG.md has no section for $version, or it is empty" >&2
    exit 1
fi

cat <<NOTES
$changes

## Crates

- **[pagerctl $version](https://crates.io/crates/pagerctl/$version)**: the library ([docs](https://docs.rs/pagerctl/$version)).
  \`\`\`sh
  cargo add pagerctl@$version
  \`\`\`
- **[pagerctl-assetgen $version](https://crates.io/crates/pagerctl-assetgen/$version)**: the host-side asset builder. It needs FreeType 2.14 or newer.
  \`\`\`sh
  cargo install --locked pagerctl-assetgen@$version
  \`\`\`

## Demo payload

\`$asset\` holds the demo payload, ready to copy onto a Pager. The demo walks through every feature in eight sections. Check the download and unpack it:

\`\`\`sh
shasum -a 256 -c $asset.sha256
tar -xzf $asset
\`\`\`

Then install it as [\`payload/README.md\`]($repo_url/blob/$tag/payload/README.md) describes. The archive contains:

- \`pagerctl-demo\`, a static \`$MIPS_TARGET\` binary built by CI from this tag's commit with \`$NIGHTLY\` and Zig $ZIG_VERSION, and run unattended under qemu-mipsel before upload;
- \`payload.sh\`;
- the fonts (\`.fatlas\`, Arial included) and the test image, taken from pagerctl.py at [\`${upstream_rev:0:7}\`]($upstream_url/commit/$upstream_rev) under upstream's terms.

To build your own Pager binaries, see [Building for the Pager]($repo_url/blob/$tag/README.md#building-for-the-pager). Your project needs \`-C relocation-model=static\` for the MIPS target.
NOTES
