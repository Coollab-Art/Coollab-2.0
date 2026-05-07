#!/usr/bin/env python3
"""
Update the prebuilt FFmpeg distribution to a target version.

Usage:
    python update.py <version>

Example:
    python update.py 8.1

Downloads BtbN's `ffmpeg-n<version>-latest-win64-lgpl-shared-<version>.zip`,
extracts it, and replaces `bin/`, `lib/`, `include/`, and `LICENSE.txt` in
this crate. Only DLL files are kept from `bin/` (executables are dropped).

The crate's `build.rs` auto-discovers DLL filenames, so no Rust code edits
are needed after running this script.

After running, commit the changes and verify the build:
    cargo build -p editor-dioxus --manifest-path src/Cargo.toml
"""

import shutil
import sys
import tempfile
import urllib.request
import zipfile
from pathlib import Path

CRATE_DIR = Path(__file__).resolve().parent


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    version = sys.argv[1].strip()

    archive_name = f"ffmpeg-n{version}-latest-win64-lgpl-shared-{version}.zip"
    url = f"https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/{archive_name}"

    with tempfile.TemporaryDirectory(prefix="ffmpeg-prebuilt-update-") as tmp_str:
        tmp = Path(tmp_str)
        zip_path = tmp / archive_name

        print(f"Downloading {url}")
        # urlretrieve handles HTTP redirects (GitHub redirects to a presigned URL).
        urllib.request.urlretrieve(url, zip_path)
        zip_size_mb = zip_path.stat().st_size / 1024 / 1024
        print(f"Downloaded {zip_size_mb:.1f} MB")

        print(f"Extracting to {tmp}")
        extracted_root = tmp / "extracted"
        with zipfile.ZipFile(zip_path) as zf:
            zf.extractall(extracted_root)

        # The zip contains a single top-level directory like
        # `ffmpeg-n8.1-latest-win64-lgpl-shared-8.1/`.
        top_entries = [entry for entry in extracted_root.iterdir() if entry.is_dir()]
        if len(top_entries) != 1:
            print(f"Expected exactly 1 top-level directory, got {len(top_entries)}", file=sys.stderr)
            return 1
        source = top_entries[0]

        replace_distribution(source)

    print("Done. Verify with:")
    print("  cargo build --manifest-path src/Cargo.toml -p editor-dioxus")
    return 0


def replace_distribution(source: Path) -> None:
    # Wipe existing directories so stale files (renamed DLLs, removed headers, etc.) don't linger.
    for name in ("bin", "lib", "include"):
        target = CRATE_DIR / name
        if target.exists():
            shutil.rmtree(target)
    license_path = CRATE_DIR / "LICENSE.txt"
    if license_path.exists():
        license_path.unlink()

    # bin/: keep only DLLs (drop ffmpeg.exe / ffplay.exe / ffprobe.exe).
    target_bin = CRATE_DIR / "bin"
    target_bin.mkdir()
    for dll in sorted((source / "bin").glob("*.dll")):
        shutil.copy2(dll, target_bin / dll.name)
        print(f"  bin/{dll.name}")

    # lib/: keep only MSVC import libraries (`.lib`). Drop mingw `.dll.a`,
    # `.def` (used to regenerate `.lib`), and `pkgconfig/` (only consulted when
    # FFMPEG_DIR is unset).
    target_lib = CRATE_DIR / "lib"
    target_lib.mkdir()
    for lib in sorted((source / "lib").glob("*.lib")):
        shutil.copy2(lib, target_lib / lib.name)
        print(f"  lib/{lib.name}")

    # include/: copy wholesale (ffmpeg-sys-the-third compiles a header check).
    shutil.copytree(source / "include", CRATE_DIR / "include")
    print("  include/ (full)")

    shutil.copy2(source / "LICENSE.txt", license_path)
    print("  LICENSE.txt")


if __name__ == "__main__":
    sys.exit(main())
