"""Prints where a samply recording spent its time, as text: per thread, the
functions with the most samples, by self time and by inclusive time.

Record with samply as `guidelines/profiling.md` says, then run
`python scripts/summarize_profile.py profile.json.gz`. The symbols come from
the `.syms.json` file samply writes next to the profile; without it, frames
show as addresses, and a library samply found no symbols for shows as
`library!fun_<address>`.
"""

import argparse
import bisect
import gzip
import json
import sys
from collections import Counter
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("profile", type=Path, help="the profile samply saved (.json or .json.gz)")
    parser.add_argument("--top", type=int, default=25, help="functions listed per thread")
    parser.add_argument("--thread", help="only threads whose name contains this")
    parser.add_argument("--min-samples", type=int, default=20, help="skip threads with fewer samples")
    args = parser.parse_args()

    profile = read_json(args.profile)
    symbols = Symbols(symbols_path(args.profile))
    strings = profile.get("shared", {}).get("stringArray")
    for thread in profile["threads"]:
        name = thread.get("name", "?")
        if args.thread and args.thread not in name:
            continue
        summarize_thread(profile, thread, strings, symbols, args.top, args.min_samples)


def read_json(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as file:
        return json.load(file)


def symbols_path(profile_path):
    name = profile_path.name
    if name.endswith(".gz"):
        name = name[: -len(".gz")]
    return profile_path.with_name(name + ".syms.json")


class Symbols:
    """samply's presymbolicated tables: per library, symbols sorted by address."""

    def __init__(self, path):
        self.libraries = {}
        if not path.exists():
            print(f"(no {path.name}: frames show as addresses)", file=sys.stderr)
            return
        data = read_json(path)
        string_table = data["string_table"]
        for library in data["data"]:
            table = sorted(library["symbol_table"], key=lambda symbol: symbol["rva"])
            addresses = [symbol["rva"] for symbol in table]
            names = [string_table[symbol["symbol"]] for symbol in table]
            self.libraries[library["debug_name"].lower()] = (addresses, names)

    def name(self, library_name, address):
        found = self.libraries.get((library_name or "").lower())
        if found is None or address is None:
            return None
        addresses, names = found
        index = bisect.bisect_right(addresses, address) - 1
        return names[index] if index >= 0 else None


def summarize_thread(profile, thread, strings, symbols, top, min_samples):
    samples = thread["samples"]
    stacks = samples["stack"]
    weights = samples.get("weight") or [1] * len(stacks)
    total = sum(weight for stack, weight in zip(stacks, weights) if stack is not None)
    if total < min_samples:
        return
    strings = thread.get("stringArray", strings) or []
    stack_table = thread["stackTable"]
    frame_table = thread["frameTable"]
    func_table = thread["funcTable"]
    resource_table = thread.get("resourceTable", {})
    libraries = profile.get("libs", [])

    frame_names = {}

    def frame_name(frame):
        if frame in frame_names:
            return frame_names[frame]
        func = frame_table["func"][frame]
        name = strings[func_table["name"][func]] if strings else str(func)
        resource = func_table.get("resource", [None] * (func + 1))[func]
        library_name = None
        if resource is not None and resource >= 0 and resource_table:
            library = resource_table["lib"][resource]
            if library is not None and library < len(libraries):
                library_name = libraries[library].get("debugName") or libraries[library].get("name")
        address = frame_table.get("address", [None] * (frame + 1))[frame]
        symbol = symbols.name(library_name, address) if address is not None and address >= 0 else None
        if symbol is not None:
            name = without_parameters(symbol)
        if library_name and (name.startswith("0x") or name.startswith("fun_")):
            # No symbol, only an address in a library: name the library at least.
            name = f"{library_name}!{name}"
        frame_names[frame] = name
        return name

    self_counts = Counter()
    inclusive_counts = Counter()
    for stack, weight in zip(stacks, weights):
        if stack is None:
            continue
        self_counts[frame_name(stack_table["frame"][stack])] += weight
        seen = set()
        while stack is not None:
            name = frame_name(stack_table["frame"][stack])
            if name not in seen:
                inclusive_counts[name] += weight
                seen.add(name)
            stack = stack_table["prefix"][stack]

    print(f"== {thread.get('name', '?')} ({total} samples)")
    print("   self%   incl%  function (by self time)")
    for name, count in self_counts.most_common(top):
        print(f"  {100 * count / total:6.1f}  {100 * inclusive_counts[name] / total:6.1f}  {name[:140]}")
    print("   incl%  function (by inclusive time)")
    for name, count in inclusive_counts.most_common(top):
        print(f"  {100 * count / total:6.1f}  {name[:140]}")
    print()


def without_parameters(symbol):
    """`a::b(ref$<slice2$<u8> >, bool)` -> `a::b`: a PDB's names carry their
    parameter types, which double their length and tell nothing at this level."""
    if not symbol.endswith(")"):
        return symbol
    depth = 0
    for index in range(len(symbol) - 1, -1, -1):
        if symbol[index] == ")":
            depth += 1
        elif symbol[index] == "(":
            depth -= 1
            if depth == 0:
                return symbol[:index] if index > 0 else symbol
    return symbol


if __name__ == "__main__":
    main()
