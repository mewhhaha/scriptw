"""Compare checked allocation and promise dispatch profiles from profile_render_allocations.py --jobs."""

import argparse
import json
import lzma
from pathlib import Path


def summarize(path, names, baseline):
    with (lzma.open if path.suffix == ".xz" else open)(path, "rt") as source:
        routes = json.load(source)["routes"]
    jobs = {route: row["dispatch"] for route, row in routes.items()}
    if baseline is not None and jobs != baseline:
        raise ValueError(f"Different routes, job totals or resume counts in {path}")
    for route, row in routes.items():
        counts = row["dispatch"]
        functions = row["functions"]
        resumes = sum(counts.values()) - counts["jobs"]
        stacks = row["stacks"]
        allocations, requested = map(sum, zip(*stacks.values(), strict=True))
        if (allocations, requested) != (row["calls"], row["requested"]) or resumes > counts["jobs"]:
            raise ValueError(f"Inconsistent allocation or dispatch counts in {path}")
        frames = {key: pair for key, pair in stacks.items() if key.startswith("frame ")}
        print(f"{path.name} {route}")
        print(
            f"  {allocations} allocations, {requested} requested bytes, {counts['jobs']} jobs, {resumes} resumes"
        )
        print(
            f"  {sum(n for n, _ in frames.values())} frames, {sum(b for _, b in frames.values())} frame bytes"
        )
        for fid, name in functions.items():
            if name not in names:
                continue
            symbol = "js." + fid
            calls = [pair for key, pair in stacks.items() if key.split()[-1] in (symbol, "js_fast." + fid)]
            n, size = frames.get("frame " + symbol, (0, 0))
            print(
                f"  {symbol} {name}  {n} frames, {size} frame bytes, "
                f"{sum(b for _, b in calls)} caller bytes, {counts.get(symbol, 0)} resumes"
            )
    return jobs


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profiles", type=Path, nargs="+")
    parser.add_argument("--functions", nargs="+", default=["entries", "pipeTo"])
    args = parser.parse_args()
    reference = None
    for filename in args.profiles:
        reference = summarize(filename, args.functions, reference)
