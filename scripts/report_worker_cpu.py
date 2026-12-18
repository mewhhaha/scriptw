"""Summarize sampled background compilation CPU and matched Wasm functions."""

import argparse
import json
import lzma
from collections import defaultdict
from math import ceil
from pathlib import Path
from statistics import median

from report_worker_tiers import paired


def pool(reports):
    base = reports[0]
    for report in reports[1:]:
        for field in ("period_ns", "cpus", "workerd", "flags", "pairs", "routes", "inputs", "columns", "job"):
            if report[field] != base[field]:
                raise ValueError(f"Different {field} in reports")
    builds = {}
    for key, build in base["builds"].items():
        if all(r["builds"].get(key, {}).get("files") == build["files"] for r in reports):
            functions = {}
            for r in reports:
                functions.update(r["builds"][key]["functions"])
            builds[key] = {**build, "functions": functions}
    if "previous" not in builds or len(builds) < 2:
        raise ValueError("Pool only matching reference and candidate binaries")
    return {**base, "builds": builds, "samples": [t for report in reports for t in report["samples"]]}


def compare_functions(data, names):
    for name in names:
        ref, candidate = [data["builds"][k]["functions"][name] for k in ("previous", "split")]
        if not ref["symbol"] or ref["symbol"] != candidate["symbol"] or ref["source"] != candidate["source"]:
            raise ValueError(f"Different functions for {name}")
        matched = []
        for trial in data["samples"]:
            rows = [
                [job[0] * data["period_ns"] / 1e6 for job in trial[key]["jobs"] if job[3] == name]
                for key in ("previous", "split")
            ]
            if all(len(row) == 1 and row[0] > 0 for row in rows):
                matched.append((rows[0][0], rows[1][0]))
        if not matched:
            print(name, "no matched samples")
            continue
        before, after = zip(*matched, strict=True)
        mid, lo, hi = paired(after, before)
        print(
            f"{name} {ref['source'] or ref['symbol']} {len(matched)} pairs {ref['bytes']} -> {candidate['bytes']} B "
            f"{median(before):.2f} -> {median(after):.2f} ms {mid:+.2f}% [{lo:+.2f}, {hi:+.2f}]"
        )


def summarize(data, limit, skip):
    period = data["period_ns"] / 1e6
    reference = []
    for key, build in data["builds"].items():
        samples = [trial[key] for trial in data["samples"]]
        totals = [sum(job[0] for job in sample["jobs"]) * period for sample in samples]
        if key == "previous":
            reference = totals
        cpu = [sum(r[1] for r in sample["rows"]) / 1e6 for sample in samples]
        clock = [sample["sampled_ns"] / 1e6 for sample in samples]
        ratios = [x / y for x, y in zip(totals, cpu, strict=True)]
        errors = [abs(x / y - 1) for x, y in zip(clock, cpu, strict=True)]
        change, lo, hi = paired(totals, reference)
        print(f"{key}  {len(totals)} trials  {median(totals):.2f} ms  {change:+.2f}% [{lo:+.2f}, {hi:+.2f}]")
        print(f"  process CPU share {median(ratios):.2%}, max sampling discrepancy {max(errors):.2%}")
        if skip < data["pairs"]:
            for index, route in enumerate(data["routes"]):
                rows = [sample["rows"][2 * skip + index :: 2] for sample in samples]
                shares = [sum(r[3] for r in window) * period * 1e6 / sum(r[1] for r in window) for window in rows]
                tail = [sorted(window, key=lambda row: -row[1])[: ceil(len(window) / 20)] for window in rows]
                tail_share = [
                    sum(r[3] for r in window) * period * 1e6 / sum(r[1] for r in window) for window in tail
                ]
                print(f"  warm {route} compiler share {median(shares):.2%}, top 5% {median(tail_share):.2%}")
        hits = defaultdict(list)
        for sample in samples:
            for n, _, _, name in sample["jobs"]:
                if name:
                    hits[name].append(n * period)
        print(f"  identified singleton CPU {sum(map(sum, hits.values())) / sum(totals):.2%}")
        if not limit:
            continue
        print("  module#id   symbol                 source                       bytes  jobs    median ms")
        for fid in sorted(hits, key=lambda fid: -sum(hits[fid]))[:limit]:
            f = build["functions"][fid]
            print(
                f"  {fid:12}{f['symbol'] or '-':23}{f['source'] or '-':29}{f['bytes']:6}  {len(hits[fid]):4}   {median(hits[fid]):10.2f}"
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path, nargs="+", help="Pool identical builds from matched batches")
    parser.add_argument(
        "--compare", nargs="+", default=[], help="Compare stable MODULE#INDEX names between previous and split"
    )
    parser.add_argument("--limit", type=int, default=20)
    parser.add_argument("--skip-pairs", type=int, default=60)
    args = parser.parse_args()
    reports = []
    for path in args.reports:
        with (lzma.open if path.suffix == ".xz" else open)(path, "rt") as stream:
            reports.append(json.load(stream))
    data = reports[0] if len(reports) == 1 else pool(reports)
    summarize(data, args.limit, args.skip_pairs)
    compare_functions(data, args.compare)
