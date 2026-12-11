#!/usr/bin/env python3
"""
Fetches this machine's FFmpeg: the archive of its platform that the release pinned in
`release.json` holds, made by `build-ffmpeg.yml`, checked against its checksum, unpacked into
`include/`, `lib/`, `licenses/` and `SOURCE.txt` (none of them in git). Does nothing when they
are that release's already.

Usage:
    python update.py                  fetch the pinned release, for this machine's platform
    python update.py --pin <tag>      pin another release (after `build-ffmpeg.yml` published it),
                                      then fetch it

When the FFmpeg major version changes, also bump `ffmpeg-the-third` in `src/Cargo.toml` to a
release whose `+ffmpeg-X.Y` matches.
"""

import hashlib
import json
import shutil
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

CRATE_DIR = Path(__file__).resolve().parent
PINNED = CRATE_DIR / "release.json"
# Which release the unpacked files came from: what `build.rs` compares with the pinned one.
FETCHED = CRATE_DIR / "lib" / "FETCHED_RELEASE.txt"
REPOSITORY = "Coollab-Art/Coollab-2.0"
PLATFORMS = ("windows-x64", "linux-x64", "macos-universal")


def main() -> int:
    arguments = sys.argv[1:]
    if arguments[:1] == ["--pin"] and len(arguments) == 2:
        pin(arguments[1].strip())
    elif arguments:
        print(__doc__, file=sys.stderr)
        return 2
    pinned = json.loads(PINNED.read_text())
    tag = pinned["tag"]
    if FETCHED.exists() and FETCHED.read_text().strip() == tag:
        print(f"FFmpeg {tag} is here already.")
        return 0
    platform = this_platform()
    with tempfile.TemporaryDirectory(prefix="ffmpeg-prebuilt-") as temporary:
        archive = download(tag, platform, Path(temporary))
        if sha256(archive) != pinned["sha256"][platform]:
            raise SystemExit(f"{archive.name} of {tag} does not match its checksum in release.json")
        unpacked = Path(temporary) / platform
        with tarfile.open(archive) as opened:
            opened.extractall(unpacked, filter="data")
        install(unpacked)
    FETCHED.write_text(tag + "\n")
    print(f"Fetched FFmpeg {tag} for {platform}.")
    return 0


def pin(tag: str) -> None:
    """Writes `tag` and its archives' checksums into `release.json`."""
    checksums = {}
    with tempfile.TemporaryDirectory(prefix="ffmpeg-prebuilt-pin-") as temporary:
        for platform in PLATFORMS:
            checksums[platform] = sha256(download(tag, platform, Path(temporary)))
    PINNED.write_text(json.dumps({"tag": tag, "sha256": checksums}, indent=2) + "\n")


def this_platform() -> str:
    if sys.platform == "win32":
        return "windows-x64"
    if sys.platform == "darwin":
        return "macos-universal"
    if sys.platform.startswith("linux"):
        return "linux-x64"
    raise SystemExit(f"no FFmpeg is built for {sys.platform}")


def download(tag: str, platform: str, folder: Path) -> Path:
    name = f"ffmpeg-{platform}.tar.gz"
    url = f"https://github.com/{REPOSITORY}/releases/download/{tag}/{name}"
    print(f"Downloading {url}")
    archive = folder / name
    urllib.request.urlretrieve(url, archive)
    return archive


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def install(unpacked: Path) -> None:
    for name in ("bin", "lib", "include", "licenses"):
        shutil.rmtree(CRATE_DIR / name, ignore_errors=True)
    (CRATE_DIR / "SOURCE.txt").unlink(missing_ok=True)
    for name in ("include", "lib", "licenses"):
        shutil.copytree(unpacked / name, CRATE_DIR / name)
    shutil.copy2(unpacked / "SOURCE.txt", CRATE_DIR / "SOURCE.txt")


if __name__ == "__main__":
    sys.exit(main())
