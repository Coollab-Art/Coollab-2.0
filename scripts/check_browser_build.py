"""Verify the crates a browser build needs still build for one.

`runtime`, `compiler`, the scene formats, `coollab-scenes` and `tasks` (and the packages under them)
must stay buildable for `wasm32-unknown-unknown`: the Player has to run in a
browser, and so will a restricted editor one day. This runs clippy for that
target with `src/wasm-clippy/clippy.toml`, which forbids the calls that
compile there but fail or panic at runtime (filesystem, threads,
`std::time::Instant`, blocking on a future). Native-only code sits behind
`#[cfg(not(target_arch = "wasm32"))]` and is not checked. See
`189-Browser Build Check.md`.

The editor is not in the list: `egui-winit` does not build for a browser, and
its platform shell is not separated from the rest of it yet.

From the repo root: `python scripts/check_browser_build.py`. It needs the
target: `rustup target add wasm32-unknown-unknown`.
"""

import os
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
CRATES = [
    "runtime",
    "compiler",
    "shader-utils",
    "scene-format",
    "isf",
    "table",
    "image-file",
    "video-file",
    "coollab-formats",
    "coollab-scenes",
    "tasks",
]


def main() -> int:
    command = ["cargo", "clippy", "--target", "wasm32-unknown-unknown"]
    for crate in CRATES:
        command += ["-p", crate]
    command += ["--", "-D", "warnings"]

    environment = dict(os.environ, CLIPPY_CONF_DIR=str(ROOT / "src" / "wasm-clippy"))
    return subprocess.run(command, cwd=ROOT / "src", env=environment).returncode


sys.exit(main())
