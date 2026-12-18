"""Rank workerd optimization completions in expensive Flight responses."""

import argparse
import json
import lzma
from collections import defaultdict
from math import ceil
from pathlib import Path
from statistics import median

from report_worker_tiers import paired


def rank(data, skip):
    if not 0 <= skip < data["pairs"]:
        raise ValueError("Warmup must leave at least one pair")
    for key, build in data["builds"].items():
        rows, tail = [], []
        for trial in data["samples"]:
            flight = trial[key][2 * skip :: 2]
            rows.extend(flight)
            tail.extend(sorted(flight, key=lambda row: -row[1])[: ceil(len(flight) / 20)])
        print(
            key,
            "with completions",
            sum(bool(r[-1]) for r in tail),
            "/",
            len(tail),
            "top 5% and",
            sum(bool(r[-1]) for r in rows),
            "/",
            len(rows),
            "all warm Flight",
        )
        all_times, tail_times = defaultdict(list), defaultdict(list)
        for group, out in [(rows, all_times), (tail, tail_times)]:
            for row in group:
                for fid, us, _ in row[-1]:
                    out[fid].append(us)
        print("function     symbol                    bytes  tail   all   tail sum us  median us  source")
        for fid in sorted(tail_times, key=lambda f: -sum(tail_times[f])):
            f = build["functions"][fid]
            print(
                f"{fid:12} {f['symbol'] or '-':24} {f['bytes']:6} {len(tail_times[fid]):5}"
                f" {len(all_times[fid]):5} {sum(tail_times[fid]):13} {median(all_times[fid]):10g}"
                f"  {f['source'] or ''}"
            )


def compare(data, fid):
    # Use a common set of response positions even when tier-up shifts.
    observations = {}
    for key in data["builds"]:
        samples = []
        for trial in data["samples"]:
            matches = [
                (i, us, size) for i, row in enumerate(trial[key]) for name, us, size in row[-1] if name == fid
            ]
            if len(matches) != 1:
                raise ValueError(f"Expected one completion for {fid} per trial in {key}, got {len(matches)}")
            samples.append(matches[0])
        observations[key] = samples
    indices = sorted({i for samples in observations.values() for i, _, _ in samples})
    print(fid, "response positions", [i + 1 for i in indices])
    for key, samples in observations.items():
        print(
            key,
            "median response",
            median(i + 1 for i, _, _ in samples),
            "median machine bytes",
            median(b for _, _, b in samples),
        )
        for label, metric in [
            ("trace ms", lambda k: [us / 1000 for _, us, _ in observations[k]]),
            (
                "main ms at shared positions",
                lambda k: [sum(t[k][i][2] for i in indices) / 1e6 for t in data["samples"]],
            ),
        ]:
            values = metric(key)
            delta, lo, hi = paired(values, metric("previous"))
            print(f"  {label} {median(values):.3f} {delta:+.2f}% [{lo:+.2f}, {hi:+.2f}]")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("--skip-pairs", type=int, default=60)
    parser.add_argument("--compare", help="Compare one stable MODULE#INDEX across all builds")
    args = parser.parse_args()
    with (lzma.open if args.input.suffix == ".xz" else open)(args.input, "rt") as stream:
        report = json.load(stream)
    if args.compare:
        compare(report, args.compare)
    else:
        rank(report, args.skip_pairs)
