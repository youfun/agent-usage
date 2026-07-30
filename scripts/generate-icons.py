#!/usr/bin/env python3
"""Generate the provider-neutral Agent Usage app and menu-bar icons."""

from __future__ import annotations

import math
import shutil
import subprocess
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "crates" / "agent-usage-tray" / "assets"
APP_SIZES = (16, 32, 64, 128, 256, 512, 1024)


def polar(cx: float, cy: float, radius: float, degrees: float) -> tuple[float, float]:
    angle = math.radians(degrees)
    return cx + radius * math.cos(angle), cy + radius * math.sin(angle)


def app_icon() -> Image.Image:
    # Draw at 2x then downsample for clean arcs at all exported sizes.
    scale = 2
    size = 1024 * scale
    image = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)

    def box(values: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
        return tuple(value * scale for value in values)

    dark = "#1D2329"
    border = "#39424B"
    track = "#4A555F"
    mint = "#7BD6A8"
    muted = "#A8B3BC"

    draw.rounded_rectangle(box((28, 28, 996, 996)), radius=218 * scale, fill=dark, outline=border, width=10 * scale)
    ring = box((190, 190, 834, 834))
    ring_width = 62 * scale
    draw.arc(ring, start=0, end=360, fill=track, width=ring_width)
    draw.arc(ring, start=-90, end=150, fill=mint, width=ring_width)

    cx = cy = 512 * scale
    ring_radius = 322 * scale
    cap_radius = ring_width / 2
    for degrees in (-90, 150):
        x, y = polar(cx, cy, ring_radius, degrees)
        color = mint
        draw.ellipse((x - cap_radius, y - cap_radius, x + cap_radius, y + cap_radius), fill=color)

    # Sparse meter ticks keep the icon legible without tying it to one provider.
    for degrees in range(-90, 271, 45):
        outer = polar(cx, cy, 245 * scale, degrees)
        inner = polar(cx, cy, 215 * scale, degrees)
        draw.line((inner, outer), fill=muted, width=10 * scale)

    needle_end = polar(cx, cy, 172 * scale, 30)
    draw.line(((cx, cy), needle_end), fill=mint, width=24 * scale)
    hub = 42 * scale
    draw.ellipse((cx - hub, cy - hub, cx + hub, cy + hub), fill=mint)
    inner_hub = 17 * scale
    draw.ellipse((cx - inner_hub, cy - inner_hub, cx + inner_hub, cy + inner_hub), fill=dark)

    return image.resize((1024, 1024), Image.Resampling.LANCZOS)


def tray_icon(size: int) -> Image.Image:
    scale = 4
    canvas = size * scale
    image = Image.new("RGBA", (canvas, canvas), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)
    ink = (0, 0, 0, 255)
    track = (0, 0, 0, 110)
    margin = 5 * scale
    width = max(2, round(size * 0.09)) * scale
    bounds = (margin, margin, canvas - margin, canvas - margin)
    draw.arc(bounds, start=-215, end=35, fill=track, width=width)
    draw.arc(bounds, start=-90, end=35, fill=ink, width=width)

    cx = cy = canvas / 2
    radius = size * 0.22 * scale
    end = polar(cx, cy, radius, -28)
    draw.line(((cx, cy), end), fill=ink, width=max(2, round(size * 0.08)) * scale)
    hub = max(2, round(size * 0.07)) * scale
    draw.ellipse((cx - hub, cy - hub, cx + hub, cy + hub), fill=ink)
    return image.resize((size, size), Image.Resampling.LANCZOS)


def build_icns(source: Image.Image) -> None:
    if shutil.which("iconutil") is None:
        raise SystemExit("iconutil is required to build AppIcon.icns")
    with tempfile.TemporaryDirectory() as temporary:
        iconset = Path(temporary) / "AppIcon.iconset"
        iconset.mkdir()
        for size in (16, 32, 128, 256, 512):
            source.resize((size, size), Image.Resampling.LANCZOS).save(iconset / f"icon_{size}x{size}.png")
            doubled = size * 2
            source.resize((doubled, doubled), Image.Resampling.LANCZOS).save(
                iconset / f"icon_{size}x{size}@2x.png"
            )
        subprocess.run(
            ["iconutil", "-c", "icns", str(iconset), "-o", str(ASSETS / "AppIcon.icns")],
            check=True,
        )


def main() -> None:
    ASSETS.mkdir(parents=True, exist_ok=True)
    source = app_icon()
    source.save(ASSETS / "icon-source.png")
    for size in APP_SIZES:
        source.resize((size, size), Image.Resampling.LANCZOS).save(ASSETS / f"icon-{size}.png")
    for size in (32, 64):
        tray_icon(size).save(ASSETS / f"tray-template-{size}.png")
    build_icns(source)
    print(f"generated Agent Usage icons in {ASSETS}")


if __name__ == "__main__":
    main()
