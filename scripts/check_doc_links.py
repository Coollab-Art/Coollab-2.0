"""Verify every intra-doc link in the workspace resolves.

A doc comment's [`Item`] link that names nothing renders as plain text, and
nothing else notices it went stale after a rename. This runs `cargo doc` with
`rustdoc::broken_intra_doc_links` denied, over the workspace's own crates only
(`--no-deps` leaves out the dependencies, the `src-external/` forks among
them). Private items are documented too: most doc comments are on them, and
their links would go unchecked otherwise. So a public item's doc may link a
private one, which resolves in these docs.

From the repo root: `python scripts/check_doc_links.py`. Arguments replace
`--workspace`, to check a few crates: `python scripts/check_doc_links.py -p slots -p utils`.
"""

import os
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]


def main() -> int:
    crates = sys.argv[1:] or ["--workspace"]
    command = ["cargo", "doc", "--no-deps", "--document-private-items", *crates]
    environment = dict(os.environ, RUSTDOCFLAGS="-D rustdoc::broken_intra_doc_links -A rustdoc::private_intra_doc_links")
    return subprocess.run(command, cwd=ROOT / "src", env=environment).returncode


sys.exit(main())
