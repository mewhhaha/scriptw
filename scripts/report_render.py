"""Rank workerd Wasm samples, encoding reuse and direct allocation sites by route."""

import argparse
import json
import lzma
import re
from collections import Counter
from pathlib import Path


def summarize(report, route):
    names = report["symbols"]
    runs = []
    inclusive = Counter()
    for trial in report["runs"]:
        counts = Counter()
        for block in trial["blocks"]:
            if block["route"] == route:
                for hits, *stack in block["stacks"]:
                    counts[names[stack[0]]] += hits
                    # Count recursive calls and their stubs only once per sample.
                    for name in {names[k] for k in stack}:
                        inclusive[name] += hits
        runs.append(counts)
    samples = sum(runs, Counter())
    total = sum(samples.values())
    if not total:
        raise ValueError(f"No Wasm samples on {route}")

    # The counter pass alternates Flight and HTML after initialization.
    rows = report["counts"][1 if route.endswith(".rsc") else 2 :: 2]
    calls, sizes, operations, fallback = Counter(), Counter(), Counter(), Counter()
    for row in rows:
        for k, v in row.items():
            if match := re.fullmatch(r"([bc])(app|\d+)_(\d+)", k):
                dest = sizes if match[1] == "b" else calls
                dest[names[f"{match[2]}#{match[3]}"]] += v
            elif k != "stats":
                operations[k] += v
        stats = row["stats"]
        operations.update({k: v for k, v in stats.items() if isinstance(v, int)})
        fallback.update(stats["fallback"])
    return runs, samples, inclusive, calls, sizes, operations, fallback, len(rows)


def display(report, top):
    for route in dict.fromkeys(b["route"] for b in report["runs"][0]["blocks"]):
        runs, samples, inclusive, calls, sizes, ops, fallback, n = summarize(
            report, route
        )
        total = sum(samples.values())
        print(
            f"\n{route}   {total:,} Wasm samples   {sum(calls.values()) / n:,.1f} allocations   {sum(sizes.values()) / n:,.0f} bytes/request"
        )
        print("   self  inclusive    run range     function")
        for key, hits in samples.most_common(top):
            shares = [100 * r[key] / sum(r.values()) for r in runs if r]
            print(
                f"{100 * hits / total:6.2f}%  {100 * inclusive[key] / total:6.2f}%  {min(shares):5.2f}–{max(shares):5.2f}%   {key}"
            )
        print("      bytes    calls   direct allocator caller")
        for key, size in sizes.most_common(top):
            print(f"{size / n:11,.0f}  {calls[key] / n:7,.1f}   {key}")
        print(
            "Fallback keys", [(k, round(v / n, 1)) for k, v in fallback.most_common(8)]
        )
        for k in (
            "utf8_encode",
            "small",
            "repeats",
            "bytes",
            "repeatedBytes",
            "byteIndex",
            "comparisons",
            "prop_get",
            "gc_collect",
        ):
            print(f"{k:16} {ops[k] / n:10,.2f}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("--top", type=int, default=10)
    args = parser.parse_args()
    with (lzma.open if args.input.suffix == ".xz" else open)(
        args.input, "rt"
    ) as source:
        display(json.load(source), args.top)
