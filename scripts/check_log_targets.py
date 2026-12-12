"""Verify the editor's log lists, as its own, every package of the workspace it links that can log.

`OUR_TARGETS` in `src/apps/editor/src/logging/mod.rs` is what `log.verbose`
turns on at `debug`: a package missing from it never shows its diagnostics,
and nothing else notices. A package without a `tracing` dependency logs
nothing, so it is left out (and refused in the list), and so are the packages
the editor doesn't link (the dev-only `benchmark`), whose lines it never sees.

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
    """The editor and every workspace package it links, through path dependencies, that can log.

    An optional dependency is left out: the shipped editor never enables
    one (the bench's `test-support` crates)."""
    workspace = tomllib.loads((ROOT / "src/Cargo.toml").read_text(encoding="utf-8"))
    members = {(ROOT / "src" / member).resolve() for member in workspace["workspace"]["members"]}
    targets = set()
    pending = [ROOT / "src/apps/editor"]
    seen = set()
    while pending:
        folder = pending.pop().resolve()
        if folder in seen:
            continue
        seen.add(folder)
        if folder not in members:
            continue
        manifest = tomllib.loads((folder / "Cargo.toml").read_text(encoding="utf-8"))
        tables = [manifest.get("dependencies", {})]
        tables += [target.get("dependencies", {}) for target in manifest.get("target", {}).values()]
        if any("tracing" in dependencies for dependencies in tables):
            targets.add(manifest["package"]["name"].replace("-", "_"))
        for dependencies in tables:
            for dependency in dependencies.values():
                if (
                    isinstance(dependency, dict)
                    and "path" in dependency
                    and not dependency.get("optional", False)
                ):
                    pending.append(folder / dependency["path"])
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
            print(f"`OUR_TARGETS` names no package that can log (one with a `tracing` dependency): {', '.join(unknown)}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
