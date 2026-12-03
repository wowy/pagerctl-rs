#!/usr/bin/env python3
"""Replay parity scenes through upstream pagerctl.py's fake framebuffer.

    render_py.py --upstream <pagerctl.py checkout> --out <dir> <scene.json>...

A scene is a JSON object:

    {"description": "...", "ops": [["clear", [4660]], ["flip", []]]}

Each op is a public Pager method name and its positional arguments, or a property (such as
width) with no arguments, whose value is recorded. A font argument is {"font": "<name>"}: the
scene's own atlas of that name, or else <name>.ttf in upstream's fonts/ (only its .fatlas is
read). An image argument is {"image": "<name>"}: the scene's own image of that name, or else
<name> in upstream's images/. Optional keys:

    "atlases": {"<name>": [{"rot": 0, "sizes": [{"size": 10, "line_h": 12, "ascent": 0,
                 "glyphs": [[codepoint, advance, rows, [[row, col, len], ...]], ...]}]}]}
        synthetic .fatlas files, written to <out>/atlases/<scene>/<name>.fatlas
    "builtin_font": false
        no built-in font: draw_text and friends fall back as if no Arial.fatlas were found
    "images": {"<name>": {"r565": [w, h], "r565_magic": "R565", "blobs": [
                 {"kind": "nbg" | "nspr", "w": 40, "h": 30, "rot": 270, "rows": .., "cols": ..,
                  "seed": 0, "mask": "disc" | "stripes" | "full" | "none",
                  "runs": [[row, col, len], ...], "magic": "NBG1", "empty": false}]}}
        synthetic image files under <out>/images/<scene>/: <name>.r565 if "r565" is given, and
        prewarm/<name>.<w>x<h>.r<rot>.<kind> per blob. rows and cols default to the native shape
        of a w x h image at rot. Pixels are a gradient of row, column and seed. An .nspr's runs
        are the mask's opaque spans per row, then any extra "runs" (which may leave the sprite).
        "magic" overrides the file's magic and "empty" writes an empty file, for fallback cases.
    "sysfs": {"leds/a-button-led/brightness": "0", "backlight/panel/max_brightness": "255\n"}
        files under /sys/class, written to <out>/sysfs/<scene>/. pagerctl.py's open() and
        os.listdir() see that directory in place of /sys/class (a listing comes back sorted), so
        no scene touches the host's real sysfs. Only files that exist can be written, as in
        sysfs. pagerctl.py skips LED and buzzer writes in fake mode; the harness lets those
        through to the redirected tree.

Every scene runs on a fresh Pager in PAGERCTL_FAKE mode, between init() and cleanup(). For a
scene named <name> this writes:

    <out>/<name>.fb    the fake surface after the last op: native 222x480 RGB565, little-endian
    <out>/<name>.json  {"returns": [one value per op], "commands": [[argv...], ...],
                        "sys_writes": [[path, value], ...]}

"commands" records every firmware command pagerctl.py ran, including UI_TAKEOVER and UI_RELEASE.
"sys_writes" records every write to a /sys/class file, by its path below /sys/class.
The Rust parity test (crates/pagerctl/tests/parity.rs) replays the same scenes and compares.
"""
import argparse
import builtins
import json
import os
import struct
import sys
from pathlib import Path

MODULE_DIR = Path("payloads/user/utilities/pagerctl")
SCENE_KEYS = {"description", "ops", "atlases", "builtin_font", "images", "sysfs"}
SYS_CLASS = "/sys/class"
# Methods that pagerctl.py turns into no-ops in fake mode, though they only write sysfs.
SYSFS_OPS = {"led_set", "led_rgb", "led_dpad", "led_all_off", "beep"}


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
    check_images(path, scene.get("images", {}))
    for rel, contents in scene.get("sysfs", {}).items():
        parts = rel.split("/")
        if len(parts) < 2 or "" in parts or "." in parts or ".." in parts:
            raise SystemExit(f"{path}: sysfs path {rel!r} must be <dir>/.../<file>")
        if not isinstance(contents, str):
            raise SystemExit(f"{path}: sysfs file {rel} must hold a string")
    return scene


class Sysfs:
    """Stands in for /sys/class inside pagerctl.py: its open() and its os module."""

    def __init__(self):
        self.root = None
        self.writes = []

    def redirect(self, path):
        """The temp path for a path under /sys/class and its part below it, or None."""
        path = os.fspath(path)
        if path == SYS_CLASS:
            return self.root, ""
        if path.startswith(SYS_CLASS + "/"):
            rel = path[len(SYS_CLASS) + 1:]
            return self.root / rel, rel
        return None

    def open(self, path, mode="r", *args, **kwargs):
        hit = self.redirect(path)
        if hit is None:
            return builtins.open(path, mode, *args, **kwargs)
        real, rel = hit
        if "w" in mode or "a" in mode:
            if not real.is_file():
                raise FileNotFoundError(f"no sysfs file {rel}")
            return SysWriter(builtins.open(real, mode, *args, **kwargs), rel, self.writes)
        return builtins.open(real, mode, *args, **kwargs)

    def os(self):
        sysfs = self

        class Os:
            def __getattr__(self, name):
                return getattr(os, name)

            @staticmethod
            def listdir(path="."):
                hit = sysfs.redirect(path)
                return sorted(os.listdir(hit[0] if hit else path))

        return Os()


class SysWriter:
    def __init__(self, f, rel, log):
        self.f, self.rel, self.log = f, rel, log

    def write(self, s):
        self.log.append([self.rel, s])
        return self.f.write(s)

    def __getattr__(self, name):
        return getattr(self.f, name)


IMAGE_KEYS = {"r565", "r565_magic", "blobs"}
BLOB_KEYS = {"kind", "w", "h", "rot", "rows", "cols", "seed", "mask", "runs", "magic", "empty"}
MASKS = {"disc", "stripes", "full", "none"}


def check_images(path, images):
    """Rejects image specs that would quietly test less than they say."""
    def fail(msg):
        raise SystemExit(f"{path}: {msg}")
    for name, spec in images.items():
        if "/" in name or name in ("", ".", ".."):
            fail(f"image {name!r}: a file name, no directories")
        if set(spec) - IMAGE_KEYS:
            fail(f"image {name}: unknown keys {sorted(set(spec) - IMAGE_KEYS)}")
        if "r565_magic" in spec and "r565" not in spec:
            fail(f"image {name}: r565_magic without r565")
        for blob in spec.get("blobs", []):
            if set(blob) - BLOB_KEYS:
                fail(f"image {name}: unknown blob keys {sorted(set(blob) - BLOB_KEYS)}")
            if blob.get("kind") not in ("nbg", "nspr") or not {"w", "h", "rot"} <= set(blob):
                fail(f"image {name}: a blob needs kind nbg or nspr, w, h and rot")
            if blob["kind"] == "nbg" and ("mask" in blob or "runs" in blob):
                fail(f"image {name}: mask and runs are for nspr blobs")
            if "mask" in blob and blob["mask"] not in MASKS:
                fail(f"image {name}: unknown mask {blob['mask']!r}")
            rows = blob.get("rows", blob["w"] if blob["rot"] in (90, 270) else blob["h"])
            for run in blob.get("runs", []):
                if len(run) != 3 or not 0 <= run[0] < rows:
                    fail(f"image {name}: run {run} is not [row, col, len] with row in 0..{rows}")


def write_atlas(path, rotations):
    """Writes a .fatlas in build_assets.py's format (see crates/pagerctl/src/font.rs)."""
    out = [b"FATL", struct.pack("<BB", 2, len(rotations))]
    for rot in rotations:
        out.append(struct.pack("<HB", rot["rot"], len(rot["sizes"])))
        for size in rot["sizes"]:
            glyphs = size["glyphs"]
            out.append(struct.pack("<BHHB", size["size"], size.get("ascent", 0), size["line_h"],
                                   len(glyphs)))
            for cp, adv, rows, spans in glyphs:
                out.append(struct.pack("<BBBH", cp, adv, rows, len(spans)))
                out.extend(struct.pack("<BBB", *span) for span in spans)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"".join(out))


def gradient(r, c, seed):
    """The test pattern's RGB565 pixel at native (r, c)."""
    red, green, blue = (r * 4) & 0xFF, (c * 4) & 0xFF, (seed * 64 + 32) & 0xFF
    return ((red >> 3) << 11) | ((green >> 2) << 5) | (blue >> 3)


def opaque(mask, r, c, nr, nc):
    if mask == "full":
        return True
    if mask == "none":
        return False
    if mask == "disc":
        return (2 * r + 1 - nr) ** 2 + (2 * c + 1 - nc) ** 2 <= min(nr, nc) ** 2
    if mask == "stripes":
        return (c // 3 + r // 5) % 2 == 0
    raise SystemExit(f"unknown mask {mask!r}")


def write_images(image_dir, images):
    """Writes the scene's synthetic .r565 files and prewarm blobs (see the module docstring)."""
    (image_dir / "prewarm").mkdir(parents=True, exist_ok=True)
    for name, spec in images.items():
        if "r565" in spec:
            w, h = spec["r565"]
            magic = spec.get("r565_magic", "R565").encode()
            (image_dir / f"{name}.r565").write_bytes(
                magic + struct.pack("<BHH", 1, w, h) + bytes(w * h * 2))
        for blob in spec.get("blobs", []):
            kind, w, h, rot = blob["kind"], blob["w"], blob["h"], blob["rot"]
            path = image_dir / "prewarm" / f"{name}.{w}x{h}.r{rot}.{kind}"
            if blob.get("empty"):
                path.write_bytes(b"")
                continue
            landscape = rot in (90, 270)
            nr = blob.get("rows", w if landscape else h)
            nc = blob.get("cols", h if landscape else w)
            seed = blob.get("seed", 0)
            magic = blob.get("magic", "NBG1" if kind == "nbg" else "NSPR").encode()
            out = [magic, struct.pack("<HHH", rot, nr, nc)]
            if kind == "nbg":
                out.extend(struct.pack("<H", gradient(r, c, seed))
                           for r in range(nr) for c in range(nc))
            else:
                extra = blob.get("runs", [])
                for r in range(nr):
                    runs, c = [], 0
                    while c < nc:
                        if opaque(blob.get("mask", "full"), r, c, nr, nc):
                            s = c
                            while c < nc and opaque(blob.get("mask", "full"), r, c, nr, nc):
                                c += 1
                            runs.append((s, c - s))
                        else:
                            c += 1
                    runs += [(col, ln) for row, col, ln in extra if row == r]
                    out.append(struct.pack("<H", len(runs)))
                    for col, ln in runs:
                        out.append(struct.pack("<HH", col, ln))
                        out.extend(struct.pack("<H", gradient(r, col + i, seed)) for i in range(ln))
            path.write_bytes(b"".join(out))


def resolve_args(args, fonts, images):
    """Replaces each {"font": name} or {"image": name} argument with a path."""
    def resolve(a):
        if isinstance(a, dict) and set(a) == {"font"}:
            return fonts(a["font"])
        if isinstance(a, dict) and set(a) == {"image"}:
            return images(a["image"])
        return a
    return [resolve(a) for a in args]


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
    sysfs = Sysfs()
    pagerctl.open = sysfs.open
    pagerctl.os = sysfs.os()

    upstream_fonts = args.upstream / MODULE_DIR / "fonts"
    upstream_images = args.upstream / MODULE_DIR / "images"
    args.out.mkdir(parents=True, exist_ok=True)
    for path in args.scenes:
        scene = load_scene(path)
        atlas_dir = args.out / "atlases" / path.stem
        atlases = scene.get("atlases", {})
        for name, rotations in atlases.items():
            write_atlas(atlas_dir / f"{name}.fatlas", rotations)

        def fonts(name):
            return str((atlas_dir if name in atlases else upstream_fonts) / f"{name}.ttf")

        image_dir = args.out / "images" / path.stem
        scene_images = scene.get("images", {})
        write_images(image_dir, scene_images)

        def images(name):
            return str((image_dir if name in scene_images else upstream_images) / name)

        sysfs.root = args.out / "sysfs" / path.stem
        sysfs.root.mkdir(parents=True, exist_ok=True)
        for rel, contents in scene.get("sysfs", {}).items():
            (sysfs.root / rel).parent.mkdir(parents=True, exist_ok=True)
            (sysfs.root / rel).write_text(contents)
        sysfs.writes.clear()

        commands.clear()
        p = pagerctl.Pager()
        if not scene.get("builtin_font", True):
            p._builtin_font = lambda: None
        if p.init() != 0:
            raise SystemExit(f"{path}: init() failed")
        returns = []
        for name, op_args in scene["ops"]:
            pagerctl._FAKE = name not in SYSFS_OPS
            try:
                returns.append(call(p, path, name, resolve_args(op_args, fonts, images)))
            finally:
                pagerctl._FAKE = True
        surface = bytes(p._surface)
        p.cleanup()
        (args.out / f"{path.stem}.fb").write_bytes(surface)
        result = {"returns": returns, "commands": commands, "sys_writes": sysfs.writes}
        (args.out / f"{path.stem}.json").write_text(json.dumps(result) + "\n")


if __name__ == "__main__":
    main()
