"""Shares one build of assimp between every worktree of this repository, instead of one build each.

    python scripts/shared_assimp.py   # print the cargo config linking the shared build

assimp (`src-external/assimp`, built from source by `asset-importer-sys`'s build script through
CMake) takes minutes to compile and is the same in every worktree. So one checkout's build is
copied once into a cache outside the repository, keyed by the assimp commit and the crate version,
and the other worktrees replay it: a cargo config at the worktree's root (`.cargo/config.toml`,
written by `setup_worktree.py`) overrides the build script of the `links = "assimp"` package
(https://doc.rust-lang.org/cargo/reference/build-scripts.html#overriding-build-scripts), so cargo
never runs it and links the cached libraries. Its `OUT_DIR` points at the cache too, since the
crate includes the `bindings.rs` the build script generated there. Every cargo command run in the
worktree picks the config up, `cargo run -p tests` included.

A new assimp commit or crate version is a new key: the first worktree to meet it builds assimp
itself, and the next `setup_worktree.py` publishes that build.
"""

import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

from target_pool import target_folder

ROOT = Path(__file__).resolve().parent.parent
BUILD_SCRIPT_PACKAGE = "asset-importer-sys"


def main():
    config, message = shared_assimp_config(ROOT, main_checkout_root(ROOT))
    print(message)
    if config is not None:
        print(config)


def shared_assimp_config(checkout, main_checkout):
    """The cargo config linking the cached build, publishing one first if the cache lacks it - None
    when there is no build to share yet - and what it did."""
    cache = cache_folder(checkout)
    if not (cache / "override.toml").is_file():
        sources = [main_checkout, checkout] if main_checkout != checkout else [checkout]
        if not any(publish(source, cache) for source in sources):
            return None, "No build of this assimp to share yet: this checkout builds it, and the next worktree shares it."
    # Recently used: the sweep keeps it (`target_pool.sweep`).
    os.utime(cache)
    return (cache / "override.toml").read_text(encoding="utf-8"), f"Linking the shared assimp build in {cache}"


def cache_folder(checkout):
    assimp_commit = git(checkout, "rev-parse", "HEAD:src-external/assimp")
    lock = (checkout / "src" / "Cargo.lock").read_text(encoding="utf-8")
    version = re.search(rf'name = "{BUILD_SCRIPT_PACKAGE}"\nversion = "([^"]+)"', lock).group(1)
    root = Path(os.environ["LOCALAPPDATA"]) if sys.platform == "win32" else Path.home() / ".cache"
    return root / "coollab-dev" / "assimp" / f"{assimp_commit[:12]}-sys{version}-{host_triple()}"


def publish(checkout, cache):
    """Copies what `checkout`'s last successful build script run produced into `cache`. False when it has none."""
    outputs = [
        output
        for output in (target_folder(checkout) / "debug" / "build").glob(f"{BUILD_SCRIPT_PACKAGE}-*/output")
        if "cargo:include=" in output.read_text(encoding="utf-8", errors="replace")
    ]
    if not outputs:
        return False
    output = max(outputs, key=lambda path: path.stat().st_mtime)
    directives = [line[len("cargo:") :].split("=", 1) for line in output.read_text(encoding="utf-8", errors="replace").splitlines() if line.startswith("cargo:") and "=" in line]
    out_dir = output.parent / "out"
    staging = cache.with_name(cache.name + ".partial")
    shutil.rmtree(staging, ignore_errors=True)
    (staging / "lib").mkdir(parents=True)
    link_libraries = []
    for key, value in directives:
        if key == "rustc-link-search":
            folder = Path(value.removeprefix("native="))
            for library in [*folder.glob("*.lib"), *folder.glob("*.a")]:
                shutil.copy2(library, staging / "lib" / library.name)
        elif key == "rustc-link-lib":
            link_libraries.append(value)
    shutil.copytree(out_dir / "include", staging / "include")
    shutil.copy2(out_dir / "bindings.rs", staging / "bindings.rs")
    (staging / "override.toml").write_text(override_config(cache, link_libraries), encoding="utf-8")
    # Renamed into place last, so a cache folder is complete or absent.
    shutil.rmtree(cache, ignore_errors=True)
    staging.rename(cache)
    return True


def override_config(cache, link_libraries):
    folder = cache.as_posix()
    quoted = lambda values: "[" + ", ".join(f'"{value}"' for value in values) + "]"
    return f"""# Written by scripts/shared_assimp.py: links the assimp build shared by every worktree,
# instead of running asset-importer-sys's build script.
[target.{host_triple()}.assimp]
rustc-link-search = {quoted([f"native={folder}/lib"])}
rustc-link-lib = {quoted(link_libraries)}
rustc-env = {{ OUT_DIR = "{folder}" }}
root = "{folder}"
include = "{folder}/include"
include_paths = "{folder}/include"
"""


def main_checkout_root(checkout):
    return Path(git(checkout, "rev-parse", "--path-format=absolute", "--git-common-dir")).parent.resolve()


def host_triple():
    rustc = shutil.which("rustc") or shutil.which("rustc", path=str(Path.home() / ".cargo" / "bin")) or "rustc"
    version = subprocess.run([rustc, "-vV"], cwd=ROOT / "src", check=True, capture_output=True, text=True).stdout
    return re.search(r"^host: (.+)$", version, re.MULTILINE).group(1).strip()


def git(checkout, *arguments):
    return subprocess.run(["git", *arguments], cwd=checkout, check=True, capture_output=True, text=True).stdout.strip()


if __name__ == "__main__":
    main()
