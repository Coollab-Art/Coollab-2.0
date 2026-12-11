#!/usr/bin/env python3
"""
Replace this crate's FFmpeg with the one a run of `build-ffmpeg.yml` published.

Usage:
    python update.py <release tag>

Example:
    python update.py ffmpeg-n9.0.3-1

Downloads the release's three archives (Windows x64, Linux x64, macOS
universal) and puts their libraries side by side in `lib/`, where their names
don't collide, beside the headers in `include/`, the licenses in `licenses/`
and `SOURCE.txt`.

When the FFmpeg major version changes, also bump `ffmpeg-the-third` in
`src/Cargo.toml` to a release whose `+ffmpeg-X.Y` matches.
"""

import shutil
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

CRATE_DIR = Path(__file__).resolve().parent
REPOSITORY = "Coollab-Art/Coollab-2.0"
PLATFORMS = ("windows-x64", "linux-x64", "macos-universal")


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    tag = sys.argv[1].strip()

    with tempfile.TemporaryDirectory(prefix="ffmpeg-prebuilt-update-") as temporary:
        extracted = {}
        for platform in PLATFORMS:
            archive_name = f"ffmpeg-{platform}.tar.gz"
            url = f"https://github.com/{REPOSITORY}/releases/download/{tag}/{archive_name}"
            archive = Path(temporary) / archive_name
            print(f"Downloading {url}")
            urllib.request.urlretrieve(url, archive)
            extracted[platform] = Path(temporary) / platform
            with tarfile.open(archive) as opened:
                opened.extractall(extracted[platform], filter="data")
        replace_distribution(extracted)

    print("Done. Check the build with: cargo build -p editor")
    return 0


def replace_distribution(extracted: dict) -> None:
    for name in ("bin", "lib", "include", "licenses"):
        shutil.rmtree(CRATE_DIR / name, ignore_errors=True)
    for name in ("LICENSE.txt", "SOURCE.txt"):
        (CRATE_DIR / name).unlink(missing_ok=True)

    # Every platform installs the same headers, licenses and source note.
    first = extracted[PLATFORMS[0]]
    shutil.copytree(first / "include", CRATE_DIR / "include")
    shutil.copytree(first / "licenses", CRATE_DIR / "licenses")
    shutil.copy2(first / "SOURCE.txt", CRATE_DIR / "SOURCE.txt")

    target_lib = CRATE_DIR / "lib"
    target_lib.mkdir()
    for platform in PLATFORMS:
        for library in sorted((extracted[platform] / "lib").iterdir()):
            if (target_lib / library.name).exists():
                raise SystemExit(f"{library.name} is in two platforms' libraries")
            shutil.copy2(library, target_lib / library.name)
            size_in_megabytes = library.stat().st_size / 1024 / 1024
            print(f"  lib/{library.name} ({platform}, {size_in_megabytes:.1f} MB)")


if __name__ == "__main__":
    sys.exit(main())
