"""
Bake the Coollab gradient + color-dodge overlay into the announcement images
and emit web-optimised JPEGs into the website blog folder.

Source images: `images/{vjing,outputs,effects}.png` next to this script
(the same PNGs the Instagram carousel uses). These are 1800px-wide resized
versions of the higher-resolution originals which live on the team Google Drive.

Outputs: `website/static/img/blog/coollab-2-announcement/<name>.jpg` -
1200px wide, JPEG q85, with the Coollab gradient + color-dodge blend at
OPACITY pre-applied so the cover image used by the blog index card matches
the in-post images.

Run from the repo root:
    python communication/deliverables/2-Coollab-2-0-Announcement/bake_overlay.py

Tunables: TARGET_WIDTH, OPACITY, JPEG_QUALITY below.
"""

import os
import numpy as np
from PIL import Image

# Source PNGs - shared with the Instagram carousel folder.
ORIGINALS_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "images")

# Where the baked JPEGs are written. The website blog post + cover image
# reference these paths, so don't change without updating the .md too.
OUTPUT_DIR = os.path.join(
    os.path.dirname(os.path.abspath(__file__)),
    "..",
    "..",
    "..",
    "website",
    "static",
    "img",
    "blog",
    "coollab-2-announcement",
)

TARGET_WIDTH = 1200
OPACITY = 0.5
JPEG_QUALITY = 85

PEACH = np.array([0xF4, 0xAD, 0x7F], dtype=np.float64) / 255.0
PURPLE = np.array([0x86, 0x56, 0xD7], dtype=np.float64) / 255.0
BLUE = np.array([0x30, 0xA7, 0xF5], dtype=np.float64) / 255.0


def make_gradient(width, height):
    """3-stop linear gradient, peach -> purple -> blue, left-to-right (CSS 90deg)."""
    x = np.linspace(0.0, 1.0, width, dtype=np.float64)
    grad = np.empty((width, 3), dtype=np.float64)
    left = x <= 0.5
    t = x[left] / 0.5
    grad[left] = PEACH * (1 - t[:, None]) + PURPLE * t[:, None]
    right = ~left
    t = (x[right] - 0.5) / 0.5
    grad[right] = PURPLE * (1 - t[:, None]) + BLUE * t[:, None]
    return np.broadcast_to(grad[None, :, :], (height, width, 3)).copy()


def color_dodge(base, blend):
    """CSS color-dodge: min(1, base / (1 - blend)); blend==1 maps to 1."""
    inv = 1.0 - blend
    safe = np.maximum(inv, 1e-6)
    out = np.where(inv > 1e-6, base / safe, 1.0)
    return np.clip(out, 0.0, 1.0)


def process(src_path, dst_path, target_width, opacity, quality):
    img = Image.open(src_path).convert("RGB")
    # Resize first (faster gradient math on the smaller image).
    if img.width > target_width:
        new_h = round(img.height * target_width / img.width)
        img = img.resize((target_width, new_h), Image.LANCZOS)
    arr = np.array(img, dtype=np.float64) / 255.0
    h, w = arr.shape[:2]
    blended = color_dodge(arr, make_gradient(w, h))
    final = arr * (1.0 - opacity) + blended * opacity
    out = np.clip(final * 255.0, 0, 255).astype(np.uint8)
    Image.fromarray(out, mode="RGB").save(
        dst_path, "JPEG", quality=quality, optimize=True
    )


if __name__ == "__main__":
    if not os.path.isdir(ORIGINALS_DIR):
        raise SystemExit(
            f"Source folder not found: {ORIGINALS_DIR}\n"
            f"Expected `vjing.png`, `outputs.png`, `effects.png` (same files "
            f"the Instagram cards use). Re-download from Google Drive if needed."
        )
    output_dir = os.path.abspath(OUTPUT_DIR)
    os.makedirs(output_dir, exist_ok=True)
    for name in ("vjing", "outputs", "effects"):
        src = os.path.join(ORIGINALS_DIR, f"{name}.png")
        dst = os.path.join(output_dir, f"{name}.jpg")
        print(f"Processing {name}")
        process(src, dst, TARGET_WIDTH, OPACITY, JPEG_QUALITY)
    print(f"Done. Outputs in {output_dir}")
