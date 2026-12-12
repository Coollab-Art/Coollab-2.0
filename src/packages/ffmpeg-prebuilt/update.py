#!/usr/bin/env python3
"""
Fetches the archive for this machine's platform from the release `release.json` pins (built by
`build-ffmpeg.yml`), checks its checksum, and unpacks it into `include/`, `lib/`, `licenses/` and
`SOURCE.txt` (none of them in git), with a copy of `release.json` in `lib/` saying which release
they are. Does nothing when they are that release's already.

Usage:
    python update.py                  fetch the pinned release, for this machine's platform
    python update.py --pin <tag>      pin another release (after `build-ffmpeg.yml` published it),
                                      then fetch it

When the FFmpeg major version changes, also bump `ffmpeg-the-third` in `src/Cargo.toml` to a
release whose `+ffmpeg-X.Y` matches.
"""

import hashlib
import json
import platform
import shutil
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

CRATE_DIR = Path(__file__).resolve().parent
RELEASE_JSON = CRATE_DIR / "release.json"
# The `release.json` of the unpacked files: what `build.rs` compares with the pinned one, byte for byte.
FETCHED_RELEASE_JSON = CRATE_DIR / "lib" / "release.json"
REPOSITORY = "Coollab-Art/Coollab-2.0"
PLATFORMS = ("windows-x64", "linux-x64", "macos-universal")


def main() -> int:
    arguments = sys.argv[1:]
    if arguments[:1] == ["--pin"] and len(arguments) == 2:
        pin(arguments[1].strip())
    elif arguments:
        print(__doc__, file=sys.stderr)
        return 2
    if FETCHED_RELEASE_JSON.exists() and FETCHED_RELEASE_JSON.read_bytes() == RELEASE_JSON.read_bytes():
        print("The pinned FFmpeg is here already.")
        return 0
    pinned = json.loads(RELEASE_JSON.read_text())
    tag = pinned["tag"]
    platform_name = this_platform()
    with tempfile.TemporaryDirectory(prefix="ffmpeg-prebuilt-") as temporary:
        archive = download(tag, platform_name, Path(temporary))
        if sha256(archive) != pinned["sha256"][platform_name]:
            raise SystemExit(f"{archive.name} of {tag} does not match its checksum in release.json")
        for name in ("include", "lib", "licenses"):
            shutil.rmtree(CRATE_DIR / name, ignore_errors=True)
        (CRATE_DIR / "SOURCE.txt").unlink(missing_ok=True)
        with tarfile.open(archive) as opened:
            opened.extractall(CRATE_DIR, filter="data")
    # Last, so an unpacking that fails leaves no marker.
    shutil.copyfile(RELEASE_JSON, FETCHED_RELEASE_JSON)
    print(f"Fetched FFmpeg {tag} for {platform_name}.")
    return 0


def pin(tag: str) -> None:
    """Writes `tag` and its archives' checksums into `release.json`."""
    checksums = {}
    with tempfile.TemporaryDirectory(prefix="ffmpeg-prebuilt-pin-") as temporary:
        for name in PLATFORMS:
            checksums[name] = sha256(download(tag, name, Path(temporary)))
    RELEASE_JSON.write_text(json.dumps({"tag": tag, "sha256": checksums}, indent=2) + "\n", newline="\n")


def this_platform() -> str:
    machine = platform.machine().lower()
    if sys.platform == "darwin":
        # A universal build, for both architectures.
        return "macos-universal"
    if machine in ("amd64", "x86_64"):
        if sys.platform == "win32":
            return "windows-x64"
        if sys.platform.startswith("linux"):
            return "linux-x64"
    raise SystemExit(f"no FFmpeg is built for {sys.platform}-{machine}")


def download(tag: str, platform_name: str, folder: Path) -> Path:
    name = f"ffmpeg-{platform_name}.tar.gz"
    url = f"https://github.com/{REPOSITORY}/releases/download/{tag}/{name}"
    print(f"Downloading {url}")
    archive = folder / name
    urllib.request.urlretrieve(url, archive)
    return archive


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


if __name__ == "__main__":
    sys.exit(main())
