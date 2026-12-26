#!/usr/bin/env python3
"""Takes sample screenshots from the demo, into target/demo-screenshots/.

    cargo build --features demo
    xvfb-run -a -s "-screen 0 3200x2000x24" python3 .github/scripts/readme-screenshots.py

The README shows pictures from the real app instead. Everything shown is invented: the
demo supplies the music (src/demo/local_library.rs), and this script draws the
covers and puts them in the demo's artwork cache, so it needs no network and
no account. It needs Pillow, and a screen as large as the pictures; xvfb-run
provides one.
"""

import argparse
import colorsys
import hashlib
import os
import random
import subprocess
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parents[2]
# Name, demo surface and window size, WIDTHxHEIGHT. The artist page is taller,
# so that the local albums under the releases show.
SHOTS = [
    ("main", "local-playlist", "1440x900"),
    ("album", "local-album", "1440x900"),
    ("artist", "local-artist", "1440x1540"),
]
# The artwork numbers src/demo.rs and src/demo/local_library.rs ask for.
SEEDS = [1, *range(100, 108), *range(200, 208), *range(300, 310), *range(753, 758), *range(760, 763), 772]
SIDE = 640


def colour(hue, saturation, value):
    return tuple(round(channel * 255) for channel in colorsys.hsv_to_rgb(hue % 1, saturation, value))


def cover(seed):
    """An abstract cover: a two-colour fade under discs, bars, hills or rings."""
    draw_from = random.Random(seed)
    hue = (seed * 0.381966) % 1
    top, bottom = colour(hue, 0.65, 0.85), colour(hue + 0.12, 0.8, 0.3)
    fade = Image.linear_gradient("L").resize((SIDE, SIDE))
    picture = Image.composite(Image.new("RGB", (SIDE, SIDE), bottom), Image.new("RGB", (SIDE, SIDE), top), fade)
    draw = ImageDraw.Draw(picture)
    light, dark = colour(hue + 0.45, 0.35, 0.98), colour(hue + 0.55, 0.7, 0.25)
    pattern = seed % 4
    if pattern == 0:
        x, y = draw_from.randint(220, 420), draw_from.randint(200, 300)
        draw.ellipse((x - 150, y - 150, x + 150, y + 150), fill=light)
        for step in range(4):
            level = 380 + step * 62
            draw.rectangle((0, level, SIDE, level + 18 + step * 9), fill=dark)
    elif pattern == 1:
        for bar in range(9):
            height = draw_from.randint(120, 480)
            left = 62 + bar * 58
            draw.rounded_rectangle((left, 560 - height, left + 36, 560), 18, fill=light if bar % 3 else dark)
    elif pattern == 2:
        draw.ellipse((400, 80, 540, 220), fill=light)
        for step in range(4):
            shade = colour(hue + 0.12 + step * 0.03, 0.7, 0.62 - step * 0.14)
            base = 330 + step * 75
            points = [(x, base + draw_from.randint(-55, 55)) for x in range(0, SIDE + 81, 80)]
            draw.polygon([(0, SIDE), *points, (SIDE + 80, SIDE)], fill=shade)
    else:
        for step in range(6):
            radius = 290 - step * 48
            draw.ellipse((320 - radius, 320 - radius, 320 + radius, 320 + radius), fill=(light, dark, top)[step % 3])
    return picture.filter(ImageFilter.GaussianBlur(0.8))


def fill_cache(folder):
    """Stores each cover where the app looks for its address: under the SHA-1 of it."""
    folder.mkdir(parents=True, exist_ok=True)
    for seed in SEEDS:
        file = folder / "cover.tmp"
        cover(seed).save(file, "PNG")
        data = file.read_bytes()
        file.unlink()
        for size in (640, 300, 64):
            url = f"https://picsum.photos/seed/spotifast{seed}/{size}/{size}"
            (folder / hashlib.sha1(url.encode()).hexdigest()).write_bytes(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--app", type=Path, default=ROOT / "target/debug/spotifast", help="a build with the demo feature")
    parser.add_argument("--output", type=Path, default=ROOT / "target/demo-screenshots")
    options = parser.parse_args()
    options.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as scratch:
        for name, surface, size in SHOTS:
            data = Path(scratch) / name
            fill_cache(data / "cache" / "art")
            target = options.output / f"{name}.png"
            subprocess.run(
                [options.app.resolve(), "--demo", "--demo-data", data, "--demo-show", surface, "--demo-language", "en"]
                + ["--demo-size", size, "--demo-shot-delay", "4000", "--demo-shot", target.resolve()],
                check=True,
                timeout=120,
                env=os.environ | {"LIBGL_ALWAYS_SOFTWARE": "1"},
            )
            print(target)


if __name__ == "__main__":
    main()
