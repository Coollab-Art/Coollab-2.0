"""Verify the editor's log lists every package of the workspace as its own.

`OUR_TARGETS` in `src/apps/editor/src/logging/mod.rs` is what `log.verbose`
turns on at `debug`: a package missing from it never shows its diagnostics,
and nothing else notices. Proc-macro crates (`*_derive`) log nothing and are
left out.

From the repo root: `python scripts/check_log_targets.py`
"""

import pathlib
import re
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[1]
LOGGING = ROOT / "src/apps/editor/src/logging/mod.rs"
# Targets that are no crate: the editor's own `coollab::*` lines.
NOT_CRATES = {"coollab"}


def package_targets() -> set[str]:
    workspace = tomllib.loads((ROOT / "src/Cargo.toml").read_text(encoding="utf-8"))
    targets = set()
    for member in workspace["workspace"]["members"]:
        if not (member.startswith("packages/") or member == "apps/editor"):
            continue
        manifest = tomllib.loads((ROOT / "src" / member / "Cargo.toml").read_text(encoding="utf-8"))
        name = manifest["package"]["name"].replace("-", "_")
        if not name.endswith("_derive"):
            targets.add(name)
    return targets


def listed_targets() -> set[str]:
    source = LOGGING.read_text(encoding="utf-8")
    block = re.search(r"const OUR_TARGETS: &\[&str\] = &\[(.*?)\];", source, re.DOTALL)
    if block is None:
        sys.exit(f"no `OUR_TARGETS` list in {LOGGING.relative_to(ROOT).as_posix()}")
    return set(re.findall(r'"([^"]+)"', block.group(1))) - NOT_CRATES


def main() -> int:
    packages, listed = package_targets(), listed_targets()
    missing, unknown = sorted(packages - listed), sorted(listed - packages)
    if missing or unknown:
        where = LOGGING.relative_to(ROOT).as_posix()
        if missing:
            print(f"Packages missing from `OUR_TARGETS` in {where}: {', '.join(missing)}", file=sys.stderr)
        if unknown:
            print(f"`OUR_TARGETS` names no package: {', '.join(unknown)}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
