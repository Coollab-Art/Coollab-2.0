"""Generate every app icon of the editor from the brand masters.

Writes into `src/apps/editor/app-resources/icons/`, whose output is committed:
re-run this only when a master changes. Needs Pillow (`pip install pillow`).

- Windows `.ico`, the Linux hicolor PNGs and the window icon come from the
  *fit* master (the shape filling its canvas): icons on those platforms are
  expected to fill their square, and Flathub rejects heavily padded ones.
- The macOS `.icns` comes from the master on the dark background, masked to
  Apple's rounded square inside the 824/1024 grid. An opaque squircle is what
  macOS 26 expects; anything else gets put on a grey plate of its own.

See `201-Cross-Platform Release Builds.md`.

From the repo root: `python scripts/generate_icons.py`
"""

import math
import pathlib

from PIL import Image, ImageDraw

ROOT = pathlib.Path(__file__).resolve().parents[1]
MASTERS = ROOT / "communication" / "brand" / "assets"
OUTPUT = ROOT / "src" / "apps" / "editor" / "app-resources" / "icons"
# Must match `APP_ID` in `src/apps/editor/src/main.rs`: Linux finds the icon by
# this name, through the `.desktop` file of the same name.
APP_ID = "com.coollab_art.Coollab"

# A little air around the shape, so it doesn't touch the edges of a taskbar tile.
FIT_MARGIN = 0.02
LINUX_SIZES = [16, 32, 48, 64, 128, 256, 512]
ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]
ICNS_SIZES = [16, 32, 64, 128, 256, 512, 1024]
WINDOW_ICON_SIZE = 256

# Apple's grid: a 1024 canvas, the artwork in an 824 rounded square. Its
# "continuous" corners are close to a superellipse of this exponent.
MACOS_CANVAS = 1024
MACOS_SQUIRCLE = 824
SQUIRCLE_EXPONENT = 5.0


def main() -> None:
    OUTPUT.mkdir(parents=True, exist_ok=True)

    fit = with_margin(Image.open(MASTERS / "logo.png").convert("RGBA"), FIT_MARGIN)
    for size in LINUX_SIZES:
        folder = OUTPUT / "hicolor" / f"{size}x{size}" / "apps"
        folder.mkdir(parents=True, exist_ok=True)
        resized(fit, size).save(folder / f"{APP_ID}.png", optimize=True)
    resized(fit, WINDOW_ICON_SIZE).save(OUTPUT / "window.png", optimize=True)
    largest = resized(fit, ICO_SIZES[-1])
    largest.save(
        OUTPUT / "Coollab.ico",
        sizes=[(size, size) for size in ICO_SIZES],
        append_images=[resized(fit, size) for size in ICO_SIZES[:-1]],
    )

    macos = macos_icon(Image.open(MASTERS / "logo_LARGE_Color_BG-dark_Coollab.png").convert("RGBA"))
    macos.save(
        OUTPUT / "Coollab.icns",
        append_images=[resized(macos, size) for size in ICNS_SIZES[:-1]],
    )
    print(f"icons written to {OUTPUT.relative_to(ROOT).as_posix()}")


def resized(image: Image.Image, size: int) -> Image.Image:
    return image.resize((size, size), Image.Resampling.LANCZOS)


def with_margin(image: Image.Image, margin: float) -> Image.Image:
    canvas = Image.new("RGBA", image.size, (0, 0, 0, 0))
    inner = round(image.width * (1 - 2 * margin))
    offset = (image.width - inner) // 2
    canvas.alpha_composite(resized(image, inner), (offset, offset))
    return canvas


def macos_icon(dark_master: Image.Image) -> Image.Image:
    artwork = resized(dark_master, MACOS_SQUIRCLE)
    artwork.putalpha(squircle_mask(MACOS_SQUIRCLE))
    canvas = Image.new("RGBA", (MACOS_CANVAS, MACOS_CANVAS), (0, 0, 0, 0))
    offset = (MACOS_CANVAS - MACOS_SQUIRCLE) // 2
    canvas.alpha_composite(artwork, (offset, offset))
    return canvas


def squircle_mask(size: int) -> Image.Image:
    """A superellipse, drawn 4x larger and scaled down for anti-aliased edges."""
    supersampled = size * 4
    half = supersampled / 2
    points = []
    steps = 2048
    for step in range(steps):
        angle = 2 * math.pi * step / steps
        x = half + half * _signed_power(math.cos(angle), 2 / SQUIRCLE_EXPONENT)
        y = half + half * _signed_power(math.sin(angle), 2 / SQUIRCLE_EXPONENT)
        points.append((x, y))
    mask = Image.new("L", (supersampled, supersampled), 0)
    ImageDraw.Draw(mask).polygon(points, fill=255)
    return mask.resize((size, size), Image.Resampling.LANCZOS)


def _signed_power(value: float, exponent: float) -> float:
    return (1 if value >= 0 else -1) * abs(value) ** exponent


main()
