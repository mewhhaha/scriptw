"""Compare frame copies by compiler symbol and resume PC across matching Workers."""

import argparse
import json
import lzma
from collections import defaultdict
from pathlib import Path


def summarize(path, reference, limit):
    with (lzma.open if path.suffix == ".xz" else open)(path, "rt") as stream:
        report = json.load(stream)
    counts = {}
    stores = defaultdict(list)
    copies = defaultdict(int)
    sequences = defaultdict(int)
    emitted = {}
    loads = defaultdict(int)
    names = {}
    helpers = 0
    by_route = [0] * (1 + len(report["routes"]))
    for key, site in report["sites"].items():
        pc = int(key.rsplit(".", 1)[1])
        symbol = site["symbol"]
        if (symbol, pc) in counts:
            raise ValueError(f"Duplicate suspension {symbol} at {pc}")
        counts[symbol, pc] = site["hits"]
        width = len(site["slots"])
        emitted[symbol, site.get("exit", key)] = width
        if width:
            sequences[symbol, tuple(site["slots"])] += 1
        hits = sum(site["hits"])
        helpers += hits * len(site["helpers"])
        stores[symbol].append((pc, width))
        copies[symbol] += width * hits
        names[symbol] = site["source"]
        for i, n in enumerate(site["hits"]):
            by_route[i] += width * n
    for group in report["restores"].values():
        loads[group["symbol"]] += sum(group["loads"])
    if not loads.keys() <= names.keys():
        raise ValueError(f"Reload outside a recognized suspension function in {path}")
    current = (report["routes"], report["pairs"], counts, names)
    if reference and reference != current:
        raise ValueError(f"Different routes, workload or site counts in {path}")
    size = sum(file["bytes"] for file in report["files"].values())
    print(path.name, size, "bytes", len(counts), "sites", sum(map(sum, counts.values())), "suspensions")
    repeated = [(len(slots), n) for (_, slots), n in sequences.items() if n > 1]
    print(
        len(repeated),
        "repeated sequences at",
        sum(n for _, n in repeated),
        "sites,",
        sum(width * (n - 1) for width, n in repeated),
        "duplicate saves",
    )
    print(
        "save slots across distinct exits",
        sum(emitted.values()),
        "executed saves",
        sum(copies.values()),
        "init + routes",
        by_route,
        "shared calls",
        helpers,
    )
    print(
        "static reloads",
        sum(item["width"] for item in report["restores"].values()),
        "executed reloads",
        sum(loads.values()),
    )
    for symbol in sorted(copies, key=lambda s: -(copies[s] + loads[s]))[:limit]:
        widths = " ".join(f"{pc}={width}" for pc, width in sorted(stores[symbol]))
        print(
            f"  {symbol:12} {names[symbol] or '-':24} {copies[symbol]:9} saves {loads[symbol]:9} reloads  {widths}"
        )
    return current


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profiles", type=Path, nargs="+")
    parser.add_argument("--limit", type=int, default=10)
    args = parser.parse_args()
    baseline = None
    for filename in args.profiles:
        baseline = summarize(filename, baseline, args.limit)
