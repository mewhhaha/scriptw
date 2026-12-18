"""Summarize GC phase markers and paired native or workerd response costs."""

import argparse
import json
import lzma
from math import ceil
from pathlib import Path
from statistics import median

from report_worker_tiers import paired


def counters(data, skip):
    rows = data["rows"][2 * skip:]
    for name, values in zip(data["columns"], zip(*rows, strict=True), strict=True):
        if name == "linear_bytes":
            print("peak linear bytes", max(values))
        else:
            print(name, sum(values))


def phases(data, skip):
    for i, route in enumerate(data["routes"]):
        rows = data["rows"][2 * skip + i::2]
        spans, resumes, first, forced = [], 0, 0, 0
        requests, largest = 0, 0
        for _, _, events in rows:
            times, swept = [], 0
            for tag, value, elapsed in events:
                if tag <= 4:
                    times.append(elapsed)
                    if tag == 4:
                        spans.append([b - a for a, b in zip(times, times[1:])])
                        times = []
                elif tag == 5:
                    if value == 0xffffffff:
                        forced += 1
                    elif times:
                        first += 1
                    else:
                        resumes += 1
                elif tag == 6:
                    swept += value
            requests += swept > 0
            largest = max(largest, swept)
        print(f"{route}  {len(spans)} collections, {requests} requests with slices, "
              f"{first} initial, {resumes} resumed, {forced} forced, max sliced bytes {largest}")
        if spans:
            # The trace window includes weak edges and promotion. Sweep
            # includes the initial slice, subsequent slices run separately.
            for j, label in enumerate(("index", "trace", "sweep")):
                us = median(row[j] for row in spans) / 1000
                pct = median(row[j] / sum(row) for row in spans) * 100
                print(f"  {label:<8} {us:7.1f} us  {pct:5.1f}%")
    print("Peak linear bytes", max(row[1] for row in data["rows"]))


def compare(data, reference, skip):
    worker = "samples" in data
    trials = data["samples"] if worker else data["thread_cpu_ns"]
    if worker:
        if data["health"] or set(data["modes"]) != {"default"}:
            raise ValueError("Use default-only alternating trials without health checks")
    else:
        for name in data["builds"]:
            print(name, "peak linear bytes", max(t[name] for t in data["linear_bytes"]))
    if reference not in data["builds"]:
        raise ValueError(f"Unknown reference {reference}")

    def window(trial, name, i, column):
        if worker:
            rows = trial[name + "/default"]
            selected = rows if i is None else rows[2 * skip + i::2]
            return [r[column] for r in selected]
        routes = data["routes"] if i is None else [data["routes"][i]]
        return [v for r in routes for v in trial[name][r][skip:]]

    def percentile95(values):
        return sorted(values)[ceil(len(values) * 0.95) - 1]

    print("Median milliseconds and paired change vs", reference)
    for i, label in [(0, "Flight"), (1, "HTML"), (None, "Session")]:
        metrics = [("CPU", 1, sum)]
        if i is not None:
            metrics.append(("p95 CPU", 1, percentile95))
            if worker:
                metrics.append(("p95 wall", 0, percentile95))
        for metric, col, func in metrics:
            values = {name: [func(window(t, name, i, col)) for t in trials] for name in data["builds"]}
            for name, row in values.items():
                line = f"{label:<8} {metric:<9} {name:<13} {median(row)/1e6:9.3f}"
                if name != reference:
                    mid, low, high = paired(row, values[reference])
                    line += f"  {mid:+.2f}% [{low:+.2f}, {high:+.2f}]"
                print(line)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path, nargs="+")
    parser.add_argument("--reference", default="previous")
    parser.add_argument("--skip-pairs", type=int, help="Override warmup for route statistics")
    args = parser.parse_args()
    for path in args.reports:
        with (lzma.open if path.suffix == ".xz" else open)(path, "rt") as file:
            data = json.load(file)
        if len(data["routes"]) != 2 or not data["routes"][0].endswith(".rsc"):
            parser.error("Expected alternating Flight and HTML responses")
        print(path)
        skip = args.skip_pairs
        if skip is None:
            skip = 60 if "samples" in data else data.get("warmups", 24)
        length = len(data["rows"]) // 2 if "rows" in data else data["pairs"] + data.get("warmups", 0)
        if not 0 <= skip < length:
            parser.error("Skip fewer pairs than the run contains")
        if "rows" in data and "events" not in data:
            counters(data, skip)
        elif "rows" in data:
            phases(data, skip)
        else:
            compare(data, args.reference, skip)
