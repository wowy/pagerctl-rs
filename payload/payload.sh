#!/bin/sh
# Title:       PagerCtl Demo (Rust)
# Description: Feature demo for pagerctl-rs, the Rust port of the pagerctl.py library.
# Author:      wowy (port of brAinphreAk's pagerctl.py demo)
# Version:     0.1
# Category:    Utilities
#
# Runs the pagerctl-demo binary: display, text, images, LEDs, sound, vibration, brightness and
# button input. A static binary, so nothing to install on first run.

# The Pager runs payloads from /tmp, so $0 is NOT the install dir: hardcode the standard install
# path (fall back to $0's dir when run directly for testing).
PAYLOAD_DIR="/root/payloads/user/utilities/pagerctl-rs"
[ -x "$PAYLOAD_DIR/pagerctl-demo" ] || PAYLOAD_DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$PAYLOAD_DIR" || exit 1

if [ ! -x ./pagerctl-demo ]; then
    LOG "red" "pagerctl-demo is missing from $PAYLOAD_DIR"
    LOG "Press any button to exit..."
    WAIT_FOR_INPUT >/dev/null 2>&1
    exit 1
fi

# Pre-launch screen (plain-text pager console, shown before we take the display).
LOG ""
LOG "green" "PagerCtl Demo (Rust)"
LOG "cyan" "Rust port of the pagerctl.py graphics library"
LOG ""
LOG "green" "GREEN = Start"
LOG "red" "RED = Exit"
LOG ""
while true; do
    B=$(WAIT_FOR_INPUT 2>/dev/null)
    case "$B" in
        GREEN|A) break ;;
        RED|B) exit 0 ;;
    esac
done

# Hold UI_TAKEOVER for the whole session; the demo then skips its own takeover and release
# (PAGERCTL_EXTERNAL_TAKEOVER), so there's no screen flicker.
export PAGERCTL_EXTERNAL_TAKEOVER=1
UI_TAKEOVER
# Release once, on the way out; an interrupt just exits, which runs the EXIT trap.
trap 'UI_RELEASE 2>/dev/null' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

./pagerctl-demo
status=$?
if [ "$status" -ne 0 ]; then
    LOG "red" "pagerctl-demo failed (exit $status)"
fi
exit "$status"
