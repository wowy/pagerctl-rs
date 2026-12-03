#!/usr/bin/env python3
"""Replay parity scenes through upstream pagerctl.py's fake framebuffer.

    render_py.py --upstream <pagerctl.py checkout> --out <dir> <scene.json>...

A scene is a JSON object:

    {"description": "...", "ops": [["clear", [4660]], ["flip", []]]}

Each op is a public Pager method name and its positional arguments, or a property (such as
width) with no arguments, whose value is recorded. Every scene runs on a fresh
Pager in PAGERCTL_FAKE mode, between init() and cleanup(). For a scene named <name> this writes:

    <out>/<name>.fb    the fake surface after the last op: native 222x480 RGB565, little-endian
    <out>/<name>.json  {"returns": [one value per op], "commands": [[argv...], ...]}

"commands" records every firmware command pagerctl.py ran, including UI_TAKEOVER and UI_RELEASE.
The Rust parity test (crates/pagerctl/tests/parity.rs) replays the same scenes and compares.
"""
import argparse
import json
import os
import sys
from pathlib import Path

MODULE_DIR = Path("payloads/user/utilities/pagerctl")
SCENE_KEYS = {"description", "ops"}


def load_scene(path):
    try:
        scene = json.loads(path.read_text())
    except json.JSONDecodeError as e:
        raise SystemExit(f"{path}: not valid JSON: {e}")
    if not isinstance(scene, dict):
        raise SystemExit(f"{path}: a scene is a JSON object")
    unknown = set(scene) - SCENE_KEYS
    if unknown:
        raise SystemExit(f"{path}: unknown keys {sorted(unknown)}")
    if not isinstance(scene.get("ops"), list):
        raise SystemExit(f"{path}: \"ops\" must be a list of ops")
    for op in scene["ops"]:
        if not (isinstance(op, list) and len(op) == 2
                and isinstance(op[0], str) and isinstance(op[1], list)):
            raise SystemExit(f"{path}: op must be [name, [args...]], got {op!r}")
        if op[0].startswith("_"):
            raise SystemExit(f"{path}: {op[0]} is not a public method")
    return scene


def call(p, path, name, args):
    attr = getattr(p, name)
    if callable(attr):
        return attr(*args)
    if args:
        raise SystemExit(f"{path}: {name} is a property and takes no arguments")
    return attr


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--upstream", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("scenes", type=Path, nargs="+")
    args = ap.parse_args()

    # pagerctl.py reads both at import time or in init(); pin them before either.
    os.environ["PAGERCTL_FAKE"] = "1"
    os.environ.pop("PAGERCTL_EXTERNAL_TAKEOVER", None)
    sys.path.insert(0, str(args.upstream / MODULE_DIR))
    import pagerctl

    commands = []

    def record(argv):
        commands.append([str(a) for a in argv])
        return 0  # what the fake _run returns

    pagerctl._run = record

    args.out.mkdir(parents=True, exist_ok=True)
    for path in args.scenes:
        scene = load_scene(path)
        commands.clear()
        p = pagerctl.Pager()
        if p.init() != 0:
            raise SystemExit(f"{path}: init() failed")
        returns = [call(p, path, name, op_args) for name, op_args in scene["ops"]]
        surface = bytes(p._surface)
        p.cleanup()
        (args.out / f"{path.stem}.fb").write_bytes(surface)
        result = {"returns": returns, "commands": commands}
        (args.out / f"{path.stem}.json").write_text(json.dumps(result) + "\n")


if __name__ == "__main__":
    main()
