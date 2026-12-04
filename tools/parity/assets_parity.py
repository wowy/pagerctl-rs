#!/usr/bin/env python3
"""Compare pagerctl-assetgen with upstream's tools/build_assets.py on synthetic images.

Generates a tree of PNG and BMP images in the modes Pillow reads (palette, grey, 16-bit,
with and without alpha or tRNS) and two themes, copies it twice, runs build_assets.py on one
copy (images, then prewarm) and pagerctl-assetgen on the other, then requires every file in the
two trees to be byte-identical.

Font atlases are not built here: crates/pagerctl-assetgen/tests/atlas.rs compares them with the
atlases upstream commits, which needs no Pillow.

Needs Pillow and numpy. Usage:
    assets_parity.py <path to pagerctl-assetgen> [<pagerctl.py payload dir>]
The payload dir defaults to $PAGERCTL_PY_DIR, then ../pagerctl.py/payloads/user/utilities/pagerctl.
"""

import filecmp
import json
import os
import struct
import shutil
import subprocess
import sys
import tempfile
import zlib

import numpy as np
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
DEFAULT_PY_DIR = os.path.join(
    os.path.dirname(REPO), "pagerctl.py", "payloads", "user", "utilities", "pagerctl"
)

rng = np.random.RandomState(8)


def noise(h, w, c, dtype=np.uint8, hi=256):
    return rng.randint(0, hi, size=(h, w, c) if c else (h, w)).astype(dtype)


def sprite(h, w):
    """RGBA noise under a soft disc of alpha, so the edges cross the 127 threshold."""
    a = noise(h, w, 4)
    yy, xx = np.mgrid[0:h, 0:w]
    d = np.hypot((yy - h / 2) / (h / 2), (xx - w / 2) / (w / 2))
    a[:, :, 3] = np.clip((1.2 - d) * 255, 0, 255).astype(np.uint8)
    return Image.fromarray(a, "RGBA")


def save_png16(path, arr, trns=None):
    """A 16-bit PNG, written by hand: Pillow can't write 16-bit colour, or a tRNS for it."""
    if arr.ndim == 2:
        arr = arr[:, :, None]
    h, w, c = arr.shape
    colour = {1: 0, 2: 4, 3: 2, 4: 6}[c]
    raw = b"".join(b"\x00" + arr[r].astype(">u2").tobytes() for r in range(h))
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n")
        f.write(chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 16, colour, 0, 0, 0)))
        if trns is not None:
            f.write(chunk(b"tRNS", struct.pack(f">{len(trns)}H", *trns)))
        f.write(chunk(b"IDAT", zlib.compress(raw)))
        f.write(chunk(b"IEND", b""))


def grey16_trns():
    """16-bit grey whose tRNS (456) Pillow compares, as 200, with samples clipped to 255."""
    a = noise(6, 7, 0, np.uint16, 65536)
    a[0, :3] = 200   # Pillow: transparent; a 16-bit comparison: opaque
    a[1, :3] = 456   # Pillow: 255, opaque; a 16-bit comparison: transparent
    a[2, :3] = 100
    return a, (456,)


def rgb16_trns():
    """16-bit RGB whose tRNS Pillow compares by its low bytes with the samples' high bytes."""
    a = noise(5, 6, 3, np.uint16, 65536)
    a[0, :2] = (0x3400, 0x5600, 0x7800)  # Pillow: transparent
    a[1, :2] = (0x1234, 0x0056, 0x0078)  # the tRNS exactly: Pillow: opaque
    return a, (0x1234, 0x0056, 0x0078)


def gif(path, transparency=None):
    p = Image.fromarray(noise(12, 10, 0, hi=8), "P")
    p.putpalette(list(noise(1, 8, 3).flatten()))
    p.save(path, format="GIF", **({} if transparency is None else {"transparency": transparency}))


def make_tree(root):
    img = os.path.join(root, "images")
    os.makedirs(os.path.join(img, "sub"))
    os.makedirs(os.path.join(img, "prewarm"))
    Image.fromarray(noise(17, 23, 3), "RGB").save(os.path.join(img, "rgb.png"))
    Image.fromarray(noise(9, 31, 4), "RGBA").save(os.path.join(img, "rgba.png"))
    Image.fromarray(noise(12, 7, 0), "L").save(os.path.join(img, "grey.png"))
    Image.fromarray(noise(5, 6, 2), "LA").save(os.path.join(img, "sub", "grey_alpha.png"))
    p = Image.fromarray(noise(11, 13, 0, hi=16), "P")
    p.putpalette(list(noise(1, 16, 3).flatten()))
    p.save(os.path.join(img, "palette.png"))
    p.save(os.path.join(img, "palette_trns.png"), transparency=3)
    Image.fromarray(noise(8, 8, 3), "RGB").save(os.path.join(img, "rgb_trns.png"), transparency=(1, 2, 3))
    Image.fromarray(noise(10, 9, 0) > 127).save(os.path.join(img, "bilevel.png"))
    save_png16(os.path.join(img, "grey16.png"), noise(6, 5, 0, np.uint16, 65536))
    save_png16(os.path.join(img, "rgb16.png"), noise(4, 7, 3, np.uint16, 65536))
    save_png16(os.path.join(img, "rgba16.png"), noise(5, 3, 4, np.uint16, 65536))
    save_png16(os.path.join(img, "sub", "la16.png"), noise(3, 4, 2, np.uint16, 65536))
    Image.fromarray(noise(14, 15, 3), "RGB").save(os.path.join(img, "rgb.bmp"))
    Image.fromarray(noise(6, 9, 0), "L").save(os.path.join(img, "grey.bmp"))
    p.save(os.path.join(img, "palette.bmp"))
    Image.fromarray(noise(3, 5, 3), "RGB").save(os.path.join(img, "UPPER.PNG"))
    save_png16(os.path.join(img, "grey16_trns.png"), *grey16_trns())
    save_png16(os.path.join(img, "rgb16_trns.png"), *rgb16_trns())
    Image.fromarray(noise(7, 7, 0, hi=4), "L").save(os.path.join(img, "grey_trns.png"), transparency=2)
    # Other formats under a .png name: Pillow opens files by their contents.
    gif(os.path.join(img, "gif_inside.png"), transparency=3)
    Image.fromarray(noise(9, 11, 3), "RGB").save(os.path.join(img, "tiff_inside.png"), format="TIFF")
    Image.fromarray(noise(6, 5, 4), "RGBA").save(os.path.join(img, "tiff_rgba_inside.png"), format="TIFF")
    Image.fromarray(noise(8, 9, 4), "RGBA").save(os.path.join(img, "webp_inside.png"), format="WEBP", lossless=True)
    Image.fromarray(noise(4, 6, 3), "RGB").save(os.path.join(img, "ppm_inside.png"), format="PPM")
    Image.fromarray(noise(16, 16, 4), "RGBA").save(os.path.join(img, "ico_inside.png"), format="ICO", sizes=[(16, 16)])
    # JPEG decoders differ by a level here and there: checked for decoding only (see LOSSY).
    Image.fromarray(noise(24, 32, 3), "RGB").save(os.path.join(img, "lossy_jpeg_inside.png"), format="JPEG")
    with open(os.path.join(img, "broken.png"), "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\nnot really")
    # Skipped: under a directory named prewarm.
    Image.fromarray(noise(2, 2, 3), "RGB").save(os.path.join(img, "prewarm", "skip.png"))

    # Theme "boxed": sizes and icon sizes from theme.json, every background, nested sprites.
    t = os.path.join(root, "themes", "boxed")
    ti = os.path.join(t, "images")
    os.makedirs(os.path.join(ti, "status", "mood"))
    with open(os.path.join(t, "theme.json"), "w") as f:
        json.dump({
            "skin_layout_landscape": {"character": {"w": 120, "h": 96}, "status": {"icon_size": 24}},
            "skin_layout_portrait": {"character": {"w": 100, "h": 140}, "status": {"icon_size": 0}},
        }, f)
    for name, (w, h) in {
        "main_bg.png": (480, 222),          # same size: copied, not resampled
        "pause_bg.png": (960, 444),         # halved
        "menu_bg.png": (300, 200),          # up in width, down a little in height
        "settings_bg.png": (1000, 100),     # down in width, up in height
        "main_bg_portrait.png": (222, 480),
        "pause_bg_portrait.png": (500, 1500),  # down more in height than twice width: vertical first
    }.items():
        Image.fromarray(noise(h, w, 3), "RGB").save(os.path.join(ti, name))
    sprite(64, 64).save(os.path.join(ti, "status", "happy.png"))
    sprite(300, 200).save(os.path.join(ti, "status", "mood", "big.png"))
    sprite(20, 33).convert("LA").save(os.path.join(ti, "status", "grey.png"))
    Image.fromarray(noise(40, 40, 3), "RGB").save(os.path.join(ti, "status", "opaque.png"))
    p.save(os.path.join(ti, "status", "palette_trns.png"), transparency=0)
    save_png16(os.path.join(ti, "status", "grey16_trns.png"), *grey16_trns())
    save_png16(os.path.join(ti, "status", "rgb16_trns.png"), *rgb16_trns())
    gif(os.path.join(ti, "status", "gif.png"), transparency=5)
    Image.fromarray(noise(12, 9, 4), "RGBA").save(os.path.join(ti, "status", "webp.png"), format="WEBP", lossless=True)

    # Theme "plain": no theme.json, so the default boxes, and a background.
    t = os.path.join(root, "themes", "plain")
    ti = os.path.join(t, "images")
    os.makedirs(os.path.join(ti, "status"))
    Image.fromarray(noise(222, 480, 3), "RGB").save(os.path.join(ti, "menu_bg.png"))
    sprite(170, 170).save(os.path.join(ti, "status", "same_size.png"))

    # Theme "odd": Python takes true as 1, so 1x30 landscape sprites (named "Truex30").
    t = os.path.join(root, "themes", "odd")
    ti = os.path.join(t, "images")
    os.makedirs(os.path.join(ti, "status"))
    with open(os.path.join(t, "theme.json"), "w") as f:
        json.dump({"skin_layout_landscape": {"character": {"w": True, "h": 30}}}, f)
    sprite(40, 40).save(os.path.join(ti, "status", "tiny.png"))


# Files whose source is lossy, where decoders may differ: they must be built by both, with the
# same size, but their pixels aren't compared.
LOSSY = "lossy_"


LOCKED = noise(2, 2, 3)


def lock(root):
    """An unreadable directory, which os.walk passes over. Returns it, to unlock."""
    d = os.path.join(root, "images", "locked")
    os.makedirs(d)
    Image.fromarray(LOCKED, "RGB").save(os.path.join(d, "hidden.png"))
    os.chmod(d, 0)
    return d


def run(cmd):
    print("+", " ".join(cmd), flush=True)
    subprocess.run(cmd, check=True)


def files(root):
    out = set()
    for dp, _, fns in os.walk(root):
        for fn in fns:
            out.add(os.path.relpath(os.path.join(dp, fn), root))
    return out


def main():
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    rust = os.path.abspath(sys.argv[1])
    py_dir = sys.argv[2] if len(sys.argv) == 3 else os.environ.get("PAGERCTL_PY_DIR", DEFAULT_PY_DIR)
    build_assets = os.path.join(py_dir, "tools", "build_assets.py")
    with tempfile.TemporaryDirectory() as tmp:
        src, py, rs = (os.path.join(tmp, d) for d in ("src", "py", "rs"))
        make_tree(src)
        shutil.copytree(src, py)
        shutil.copytree(src, rs)
        locked = [lock(py), lock(rs)]
        try:
            run([sys.executable, build_assets, "--root", py, "--images-only"])
            # An empty --theme means every theme.
            run([sys.executable, build_assets, "--root", py, "--prewarm", "--theme", ""])
            run([rust, "--root", rs, "images"])
            run([rust, "--root", rs, "prewarm", "--theme", ""])
        finally:
            for d in locked:
                os.chmod(d, 0o755)

        made = files(py) - files(src)
        bad = sorted((files(py) ^ files(rs)))
        for rel in sorted(files(py) & files(rs)):
            a, b = os.path.join(py, rel), os.path.join(rs, rel)
            if LOSSY in rel:
                with open(a, "rb") as fa, open(b, "rb") as fb:
                    da, db = fa.read(), fb.read()
                same = len(da) == len(db) and da[:9] == db[:9]
                n = sum(x != y for x, y in zip(da, db))
                print(f"  {rel}: lossy source, {n} of {len(da)} bytes differ")
                if not same:
                    bad.append(rel)
            elif not filecmp.cmp(a, b, shallow=False):
                bad.append(rel)
        print(f"{len(made)} files built by build_assets.py; {len(bad)} differ")
        for rel in bad:
            where = "only in build_assets.py" if rel not in files(rs) else (
                "only in pagerctl-assetgen" if rel not in files(py) else "differs")
            print(f"  {rel}: {where}")
        if not made or bad:
            sys.exit(1)


if __name__ == "__main__":
    main()
