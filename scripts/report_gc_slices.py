"""Summarize GC phases, store checks and paired native or workerd response costs."""

import argparse
import json
import lzma
from math import ceil
from pathlib import Path
from statistics import median

from report_worker_tiers import paired


def tail_events(data, skip):
    """Rank within each trial so a busy trial cannot dominate the tail."""
    trials = data["samples"]
    if len(trials) != data["trials"] or not trials:
        raise ValueError("Incomplete diagnostic trials")
    columns = data["columns"]
    cpu, main, gc, resume, opt = (columns.index(name) for name in
                                  ("cpu_ns", "main_ns", "collections", "resumes", "turbofan"))
    for name in sorted(trials[0]):
        print(name)
        for i, route in enumerate(data["routes"]):
            rows, tail = [], []
            for trial in trials:
                if len(trial[name]) != 2 * data["pairs"]:
                    raise ValueError(f"Incomplete responses for {name}")
                window = trial[name][2 * skip + i::2]
                rows.extend(window)
                tail.extend(sorted(window, key=lambda row: -row[cpu])[:ceil(len(window) / 20)])
            for label, sample in (("all", rows), ("top 5%", tail)):
                collected = sum(bool(r[gc] or r[resume]) for r in sample)
                compiled = sum(r[opt] > 0 for r in sample) if name.endswith("/trace") else "n/a"
                residual = median(r[cpu] - r[main] for r in sample)
                print(f"{route} {label} n={len(sample)} GC={collected} optimizing={compiled} "
                      f"median CPU={median(r[cpu] for r in sample)/1e6:.3f} "
                      f"main={median(r[main] for r in sample)/1e6:.3f} other={residual/1e6:.3f} ms")


def counters(data, skip):
    rows = data["rows"][2 * skip:]
    columns = data["columns"]
    totals = dict(zip(columns, map(sum, zip(*rows, strict=True)), strict=True))
    if "outside" in totals:
        loops = [(value, totals[name.removesuffix("_stores") + "_entries"], name.removesuffix("_stores"))
                 for name, value in totals.items() if name.endswith("_stores")]
        print("outside loops", totals["outside"], "inside loops", sum(row[0] for row in loops))
        for kind in ("leaf", "calls", "nested"):
            group = [row for row in loops if row[2].endswith("_" + kind)]
            print(kind, len(group), "loops,", sum(row[0] for row in group), "checks,",
                  sum(row[1] for row in group), "entries")
        print("     checks     entries  loop")
        for checks, entries, name in sorted(loops, reverse=True)[:20]:
            print(f"{checks:11} {entries:11}  {name}")
        return
    if len(columns) > 2 and all(name.startswith("f") and name[1:].partition("_")[0].isdigit()
                                for name in columns[2:]):
        stores = [(totals[name], name) for name in columns[2:]]
        total = sum(v for v, _ in stores)
        print("store checks", total)
        for count, name in sorted(stores, reverse=True)[:20]:
            if count:
                print(f"{count:11} {count / total:7.2%} {name}")
        return
    for name, values in zip(columns, zip(*rows, strict=True), strict=True):
        if name == "linear_bytes":
            print("peak linear bytes", max(values))
        else:
            print(name, sum(values))
    extra = ("loop_entries", "slot_checks", "ranges", "records")
    if "stores" in totals and any(name in totals for name in extra):
        print("total decisions", totals["stores"] + sum(totals.get(name, 0) for name in extra))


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


def pool(reports):
    """Keep only identical builds, preserving each trial's original pairs."""
    first = reports[0]
    worker = "samples" in first
    fields = ("routes", "pairs", "cpus", "warmups", "maintain", "health", "interleave",
              "modes", "columns_ns", "workerd_sha256", "inputs", "system", "node")
    if "builds" not in first or any("builds" not in row or ("samples" in row) != worker or
                                    any(row.get(k) != first.get(k) for k in fields) for row in reports):
        raise ValueError("Pool only matching timing configurations")
    names = {}
    for label, build in first["builds"].items():
        matches = [[k for k, v in row["builds"].items() if v == build] for row in reports]
        if all(len(keys) == 1 for keys in matches):
            names[label] = [keys[0] for keys in matches]
    if len(names) < 2:
        raise ValueError("Need at least two unambiguous builds common to every report")
    result = dict(first, builds={name: first["builds"][name] for name in names})
    suffixes = ["/" + mode for mode in first["modes"]] if worker else [""]
    for field in (("samples",) if worker else ("thread_cpu_ns", "linear_bytes", "collections")):
        result[field] = [{name + suffix: trial[keys[i] + suffix]
                          for name, keys in names.items() for suffix in suffixes}
                         for i, row in enumerate(reports) for trial in row[field]]
    result["trials"] = len(result["samples" if worker else "thread_cpu_ns"])
    print("Pooled trials", result["trials"], "using first report labels", names)
    return result


def compare(data, reference, skip, mode="default"):
    worker = "samples" in data
    trials = data["samples"] if worker else data["thread_cpu_ns"]
    if worker:
        if data["health"] or mode not in data["modes"]:
            raise ValueError("Use an available mode and alternating trials without health checks")
        print("workerd mode", mode)
    else:
        if mode != "default":
            raise ValueError("Mode selection requires workerd trials")
        for name in data["builds"]:
            print(name, "peak linear bytes", max(t[name] for t in data["linear_bytes"]))
    if reference not in data["builds"]:
        raise ValueError(f"Unknown reference {reference}")

    def window(trial, name, i, column):
        if worker:
            rows = trial[name + "/" + mode]
            if isinstance(i, slice):
                selected = rows[i]
            else:
                selected = rows if i is None else rows[2 * skip + i::2]
            return [r[column] for r in selected]
        routes = data["routes"] if i is None else [data["routes"][i]]
        return [v for r in routes for v in trial[name][r][skip:]]

    def percentile95(values):
        return sorted(values)[ceil(len(values) * 0.95) - 1]

    print("Median milliseconds and paired change vs", reference)
    windows = [(0, "Flight"), (1, "HTML")]
    if worker:
        # Row zero includes launch. The first pair loads both renderers.
        windows.append((slice(0, 2), "First"))
        if skip > 1:
            windows.append((slice(2, 2 * skip), "Early"))
        windows.append((slice(2 * skip, None), "Warm"))
    windows.append((None, "Session"))
    for i, label in windows:
        metrics = [("CPU", 1, sum)]
        if isinstance(i, int):
            metrics.append(("p95 CPU", 1, percentile95))
            if worker:
                metrics.append(("p95 wall", 0, percentile95))
                if "main" in data["columns_ns"]:
                    metrics.append(("p95 main", data["columns_ns"].index("main"), percentile95))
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
    parser.add_argument("--mode", default="default", help="workerd mode within each timing report")
    parser.add_argument("--pool", action="store_true", help="Pool paired trials for matching Wasm hashes")
    parser.add_argument("--skip-pairs", type=int, help="Override warmup for route statistics")
    parser.add_argument("--check-queue", action="store_true",
                        help="Require identical ordered barrier additions per response, including warmup")
    args = parser.parse_args()
    if args.check_queue and len(args.reports) < 2:
        parser.error("Provide at least two queue traces")
    if args.pool and (args.check_queue or len(args.reports) < 2):
        parser.error("Pooling requires at least two timing reports")
    reports = []
    reference = None
    for path in args.reports:
        with (lzma.open if path.suffix == ".xz" else open)(path, "rt") as file:
            data = json.load(file)
        if len(data["routes"]) != 2 or not data["routes"][0].endswith(".rsc"):
            parser.error("Expected alternating Flight and HTML responses")
        print(path)
        if args.pool:
            reports.append(data)
            if len(reports) < len(args.reports):
                continue
            data = pool(reports)
        if args.check_queue:
            trace = data.get("queued_blocks")
            if trace is None or len(trace) != len(data["rows"]):
                parser.error(f"Missing barrier trace in {path}")
            if reference is None:
                reference = data
            elif data["routes"] != reference["routes"] or len(trace) != len(reference["rows"]):
                parser.error("Expected matching routes and response counts")
            else:
                for index, (blocks, expected) in enumerate(zip(trace, reference["queued_blocks"], strict=True)):
                    if blocks != expected:
                        parser.error(f"Barrier additions differ on response {index} in {path}")
                print("Matching barrier additions on", len(trace), "responses")
        skip = args.skip_pairs
        if skip is None:
            skip = 60 if "samples" in data else data.get("warmups", 24)
        length = len(data["rows"]) // 2 if "rows" in data else data["pairs"] + data.get("warmups", 0)
        if not 0 <= skip < length:
            parser.error("Skip fewer pairs than the run contains")
        if "turbofan" in data.get("columns", []):
            tail_events(data, skip)
        elif "rows" in data and "events" not in data:
            counters(data, skip)
        elif "rows" in data:
            phases(data, skip)
        else:
            compare(data, args.reference, skip, args.mode)
