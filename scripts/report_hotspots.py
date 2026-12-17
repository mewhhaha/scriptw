"""Find recurring Wasm costs across profile_handlers and profile_render reports."""

import argparse
import json
import lzma
from collections import Counter
from math import ceil
from pathlib import Path
from statistics import median

from report_render import summarize

HANDLERS = {
    "json-api": "JSON API",
    "router": "Router",
    "query": "Query",
    "middleware": "Middleware",
    "html": "Edge HTML",
    "nested-result": "Nested",
}

# Object kinds in src/rt_layout.goose for the measured NaN-box ABI.
KINDS = {
    "-1": "primitive",
    "0": "Object",
    "1": "Array",
    "2": "Function",
    "4": "Map",
    "5": "Set",
    "8": "Promise",
    "10": "TypedArray",
    "21": "WeakMap",
    "40": "module",
}

# Disjoint sets of leaf functions. Do not assign a merged builtin group to
# any single operation or attribute its callees to it.
GROUPS = {
    "Property lookup": "get_receiver prop_get cached_get prop_find_own prop_scan prop_bucket record_slot index_read",
    "Collection": "gc_collect gc_mark gc_index gc_sweep",
    "Allocation": "alloc alloc_raw",
    "Generic call": "call",
    "JSON": "builtin.json checked_stringify",
    "String access": "utf16_at str_offset str_index_of str_slice str_eq str_cmp",
}


def read(path):
    with (lzma.open if path.suffix == ".xz" else open)(path, "rt") as source:
        return json.load(source)


def shares(runs):
    # Compute within each process first. Sampling periods differ, and a
    # longer run must not get a larger vote in a typical workload.
    rows = []
    for run in runs:
        total = sum(v for k, v in run.items() if k != "outside_wasm")
        if not total:
            raise ValueError("No Wasm samples in one of the runs")
        row = Counter(
            {k: v * 100 / total for k, v in run.items() if k != "outside_wasm"}
        )
        groups = {
            name: sum(row[k] for k in keys.split()) for name, keys in GROUPS.items()
        }
        groups["JSON"] += sum(v for k, v in row.items() if k.startswith("json_"))
        row.update(groups)
        rows.append(row)
    keys = set().union(*rows)
    return Counter({k: median(r[k] for r in rows) for k in keys})


def profiles(native, worker):
    columns = {}
    for key, label in HANDLERS.items():
        case = native["cases"]["warm-edge-" + key]
        columns[label] = shares(case["cycles_by_period"].values())
        calls = case["calls_per_batch"]["original"]
        ids = Counter({k[9:]: v for k, v in calls.items() if k.startswith("dispatch.")})
        print(
            f"{label:12} {calls['alloc']:8,.1f} allocations/batch",
            f"{calls.get('cached_get.prop_get', 0):4,.0f}/{calls['cached_get']:5,.0f} fallbacks",
            f"{calls['call']:5,.0f} calls",
            *[f"{k} {v:g}" for k, v in ids.most_common(3)],
        )
    routes = dict.fromkeys(b["route"] for b in worker["runs"][0]["blocks"])
    for route in routes:
        label = "Flight" if route.endswith(".rsc") else "SSR"
        runs, _, _, calls, sizes, ops, fallback, n = summarize(worker, route)
        columns[label] = shares(runs)
        print(
            f"{label:12} {sum(calls.values()) / n:8,.1f} allocations/request",
            f"{sum(sizes.values()) / n:10,.0f} bytes",
            f"{sum(fallback.values()) / n:,.1f}/{ops['cached_get'] / n:,.1f} fallbacks",
        )
        receivers = Counter()
        for row in worker["counts"][1 if label == "Flight" else 2 :: 2]:
            kinds = row["stats"].get("receivers", {})
            for kind, names in kinds.items():
                receivers.update({(kind, name): count for name, count in names.items()})
        if receivers:
            if sum(receivers.values()) != sum(fallback.values()):
                raise ValueError(f"Incomplete receiver counts for {route}")
            print("  Receiver and key per request")
            for (kind, name), count in receivers.most_common(8):
                receiver = KINDS.get(kind, "kind " + kind)
                print(f"  {receiver}.{name:<16} {count / n:8,.1f}")
    return columns


def ranked(columns, keys, threshold):
    def score(key):
        values = [c[key] for c in columns.values()]
        return -sum(v >= threshold for v in values), -median(values), key

    return sorted(keys, key=score)


def chart(path, columns, groups):
    colors = ("#43f2c8", "#ff75ac", "#ffe34a", "#67bcff", "#ce98ff", "#ff9958")
    scale = 5 * ceil(max(c[g] for c in columns.values() for g in groups) / 5) or 5
    width = 186 + 117 * len(columns)
    svg = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} 408" role="img">',
        "<title>Median share of exclusive Wasm samples per workload</title>",
        '<rect width="100%" height="100%" fill="#101629" rx="14"/>',
        '<g font-family="system-ui,sans-serif" fill="#f3f6ff">',
        '<text x="20" y="34" font-size="21" font-weight="bold">Where warm Wasm spends time</text>',
        (
            f'<text x="20" y="60" font-size="15">Median share of Wasm samples per process · '
            f"Bars show 0–{scale}% · Native x64 for the first six workloads, workerd for the last two</text>"
        ),
    ]
    for j, name in enumerate(columns):
        svg.append(
            f'<text x="{178 + j * 117}" y="98" font-size="15" font-weight="bold">{name}</text>'
        )
    for i, group in enumerate(groups):
        y = 134 + i * 48
        color = colors[i % len(colors)]
        svg.append(
            f'<text x="20" y="{y + 6}" font-size="16" fill="{color}">{group}</text>'
        )
        for j, data in enumerate(columns.values()):
            x = 178 + j * 117
            svg.append(
                f'<text x="{x}" y="{y}" font-size="15">{data[group]:.1f}%</text>'
            )
            for length, fill in ((100, "#303a53"), (100 * data[group] / scale, color)):
                svg.append(
                    f'<rect x="{x}" y="{y + 7}" width="{length:.2f}" height="9" rx="3" fill="{fill}"/>'
                )
    path.write_text("\n".join([*svg, "</g></svg>", ""]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--native",
        required=True,
        type=Path,
        help="profile_handlers --all-handlers JSON or JSON.xz",
    )
    parser.add_argument(
        "--worker", required=True, type=Path, help="profile_render JSON or JSON.xz"
    )
    parser.add_argument("--svg", type=Path)
    parser.add_argument(
        "--threshold", type=float, default=3, help="Minimum percent for coverage"
    )
    parser.add_argument("--top", type=int, default=12)
    args = parser.parse_args()
    if not 0 < args.threshold <= 100 or args.top < 1:
        parser.error(
            "Choose a threshold in (0, 100] and a positive number of functions"
        )
    columns = profiles(read(args.native), read(args.worker))
    groups = ranked(columns, GROUPS, args.threshold)
    # Numeric ids and generated JS names are local to each compiled program.
    keys = {
        k
        for c in columns.values()
        for k in c
        if k not in GROUPS
        and not k.startswith(("func.", "js.", "js_fast.", "guard.", "call_adapter."))
    }
    functions = ranked(columns, keys, args.threshold)[: args.top]
    print(
        f"\nMedian exclusive Wasm sample share (%)    coverage at ≥{args.threshold:g}%"
    )
    print(f"{'':24}", *(f"{name:>10}" for name in columns), "  count")
    for key in [*groups, *functions]:
        if key == functions[0]:
            print()
        values = [c[key] for c in columns.values()]
        print(
            f"{key:24}",
            *(f"{v:10.1f}" for v in values),
            f"{sum(v >= args.threshold for v in values):6}",
        )
    if args.svg:
        chart(args.svg, columns, groups)


if __name__ == "__main__":
    main()
