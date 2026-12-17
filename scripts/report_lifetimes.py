"""Summarize allocation lifetimes and validate them against independent Worker probes."""

import argparse
import re
from collections import Counter, defaultdict
from pathlib import Path
from statistics import mean, median

from report_hotspots import read
from report_worker_tiers import load_report


def check(trace, control, worker):
    if not trace["files"] == control["files"] == worker["files"]:
        raise ValueError("Different Wasm builds")
    # The original GC probe skips initialization. The separate allocation
    # counters include it, but usually run for fewer pairs.
    for a, b in zip(trace["rows"][1:], control["rows"][1:], strict=True):
        if a["memory"] != b["memory"]:
            raise ValueError("Linear memory changed under instrumentation")
        left, right = a["stats"], b["stats"]
        if left["sizes"] != right["sizes"]:
            raise ValueError("Allocation histograms differ")
        for x, y in zip(left["collections"], right["collections"], strict=True):
            if any(x[k] != v for k, v in y.items()):
                raise ValueError("Collection boundaries or live heap changed")
    for row, counts in zip(trace["rows"], worker["counts"]):
        totals = sum(map(Counter, row["stats"]["allocations"].values()), Counter())
        sizes = sum(v for k, v in counts.items() if re.fullmatch(r"b(app|\d+)_\d+", k))
        if totals["calls"] != counts["alloc"] or totals["requested"] != sizes:
            raise ValueError("Independent allocation counters disagree")


def report_pointers(collections):
    sources = defaultdict(Counter)
    for c in collections:
        rows = c["pointers"]
        if sum(t["calls"] for t in rows.values()) != c["index"]["lookups"]:
            raise ValueError("Pointer replay disagrees with mark lookup count")
        for name, counts in rows.items():
            sources[name].update(counts)
    total = sum(sources.values(), Counter())
    print(
        "Index source     Lookups   Search reads    Headers    Payload starts   Other"
    )
    for name, row in [*sorted(sources.items()), ("All", total)]:
        other = row["calls"] - row["headers"] - row["starts"]
        print(
            f"{name:12} {row['calls']:11,} {row['reads']:14,} {row['headers']:10,} {row['starts']:17,} {other:9,}"
        )
    print(
        f"{total['repeats']:,} repeated owners within a collection   {total['same']:,} consecutive   {total['exact']:,} identical consecutive pointers"
    )
    print(
        f"Simulated 64-slot cache   {total['hits64']:,} exact hits   {total['hitReads64']:,} search reads avoided"
    )


def report(trace):
    rows = [r["stats"] for r in trace["rows"]]
    if len(rows) < 3 or len(rows) % 2 != 1:
        raise ValueError("Expected initialization and paired requests")
    for label, route in (("Flight", rows[1::2]), ("HTML", rows[2::2])):
        n = len(route)
        totals = defaultdict(Counter)
        callers = defaultdict(Counter)
        for row in route:
            for site, data in row["allocations"].items():
                totals[site].update(data)
            for site, names in row["callers"].items():
                for name, (_, small, _, large) in names.items():
                    callers[site][name] += small * trace["sample"]["interval"] + large
        all_sites = sum(totals.values(), Counter())
        print(
            f"\n{label} per request ({n} requests)   {all_sites['calls'] / n:,.1f} calls   {all_sites['requested'] / n:,.0f} requested bytes"
        )
        print(
            "Site                 Calls   Requested    Reserved    Largest sampled JS callers (estimated bytes)"
        )
        for site in sorted(totals, key=lambda s: -totals[s]["requested"]):
            t = totals[site]
            top = ", ".join(
                f"{name} {size / n:,.0f}" for name, size in callers[site].most_common(3)
            )
            print(
                f"{trace['sites'][site]:17} {t['calls'] / n:8,.1f} {t['requested'] / n:11,.0f} {t['reserved'] / n:11,.0f}    {top}"
            )
    collections = [c for r in rows for c in r["collections"]]
    full = sum(c["base"] == trace["heap"] for c in collections)
    print(
        f"\nIncluding initialization   {full} full and {len(collections) - full} minor collections   {max(r['memory'] for r in trace['rows']):,} peak linear bytes"
    )
    all_alloc = Counter()
    first = defaultdict(Counter)
    arrays, regex = Counter(), Counter()
    for r in rows:
        regex.update(r.get("regex", {}))
        for t in r["allocations"].values():
            all_alloc.update(t)
    for c in collections:
        arrays.update(c["arrays"])
        for site, t in c["first"].items():
            first[site].update(t)
    print(
        f"{all_alloc['calls']:,} calls   {all_alloc['requested']:,} requested   {all_alloc['reserved']:,} reserved   {all_alloc['reused'] / all_alloc['reserved']:.2%} from bins"
    )
    print(
        "First trace          Blocks    Marked     Block bytes      Live bytes   Live share"
    )

    def display(name, t):
        print(
            f"{name:16} {t['blocks']:10,} {t['marked']:9,} {t['bytes']:15,} {t['liveBytes']:15,} {t['liveBytes'] / t['bytes']:11.2%}"
        )

    for site in sorted(first, key=lambda s: -first[s]["bytes"]):
        display(trace["sites"][site], first[site])
    if first:
        total = sum(first.values(), Counter())
        display("All", total)
        rewound = sum(r.get("rewound", 0) for r in rows)
        print(
            f"{rewound:,} rewound bytes   {all_alloc['reserved'] - total['bytes'] - rewound:,} bytes awaiting first trace"
        )
    if collections and all("pinStores" in c for c in collections):
        stores = sum(c["pinStores"] for c in collections)
        pinned = sum(c.get("pinned", 0) for c in collections)
        print(
            f"{stores:,} region flag stores   {pinned:,} distinct flags   {stores - pinned:,} redundant stores"
        )
    if collections and all("index" in c for c in collections):
        index = Counter()
        for c in collections:
            index.update(c["index"])
        entries = sum(c["entries"] for c in collections)
        blocks = sum(c["blocks"] for c in collections)
        print(
            f"{trace['indexSlotBytes']} B slots   {index['eager']:,} eager entries   {index['filled']:,} filled on demand"
        )
        print(
            f"{index['lookups']:,} mark lookups   {index['touched']:,}/{entries:,} slots used   {index['headerReads']:,} block headers read"
        )
        print(
            f"{index['same']:,}/{index['comparable']:,} comparable slots had the same owner address   {index['reused']:,} of those were used"
        )
        print(
            f"{index['stableGroups']:,}/{index['groups']:,} full 4 KiB groups had identical index pointers   {index['stableBlocks']:,}/{blocks:,} block starts in those groups"
        )
    if collections and all("pointers" in c for c in collections):
        report_pointers(collections)
    swept = sum(c["swept"] for c in collections)
    if swept:
        if all("headerReads" in c for c in collections):
            reads = sum(c["headerReads"] for c in collections)
            print(
                f"{reads:,} sweep header reads across {swept:,} blocks below live ends"
            )
        for width in collections[0]["regions"]:
            bins = sum((Counter(c["regions"][width]) for c in collections), Counter())
            print(
                f"{int(width):,} B regions   {bins['empty']:,}/{bins['total']:,} contain no marks   {bins['emptyHeaders']:,}/{swept:,} swept headers ({bins['emptyHeaders'] / swept:.2%})"
            )
            if "smallHeaders" in bins:
                print(
                    f"  {bins['smallHeaders']:,} headers in empty regions with only coalescible blocks ({bins['smallHeaders'] / swept:.2%})"
                )
    print("Four-slot arrays at first trace", dict(arrays))
    for capacity in (16, 64):
        hits = regex[f"hits{capacity}"]
        size = regex[f"bytes{capacity}"]
        print(
            f"RegExp LRU {capacity} (simulated over rx_compile calls only)   {hits:,}/{regex['calls']:,} hits   {size:,} requested bytes on hits ({size / all_alloc['requested']:.2%})"
        )


def positions(trace, paths, skip):
    # Compare request positions only. Timed runs do not observe GC.
    sessions = []
    for path in paths:
        data = load_report(path)
        matches = [
            name
            for name, build in data["builds"].items()
            if build["files"] == trace["files"]
        ]
        if (
            len(matches) != 1
            or data["health"]
            or 2 * data["pairs"] + 1 != len(trace["rows"])
            or data["modes"] != {"default": []}
            or data["routes"] != trace["routes"]
        ):
            raise ValueError(
                f"{path} requires a single matching build and the same request sequence"
            )
        sessions.extend(s[matches[0] + "/default"] for s in data["samples"])
    print(
        f"\nProcess CPU at corresponding positions in {len(sessions)} sessions (ms per response)"
    )
    for i, route in enumerate(("Flight", "HTML")):
        for collected in (False, True):
            indices = [
                j
                for j in range(2 * skip + i, len(trace["rows"]) - 1, 2)
                if bool(trace["rows"][j + 1]["stats"]["collections"]) == collected
            ]
            if indices:
                cpu = median(mean(s[j][1] for j in indices) for s in sessions) / 1e6
                print(
                    f"{route}   GC in probe {collected}   {len(indices)} positions   {cpu:.3f} ms"
                )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "trace", type=Path, help="profile_render_gc.py --lifetimes JSON or JSON.xz"
    )
    parser.add_argument(
        "--control",
        type=Path,
        help="Matching profile_render_gc.py run without --lifetimes",
    )
    parser.add_argument("--worker", type=Path, help="Matching profile_render.py run")
    parser.add_argument(
        "--sessions",
        nargs="+",
        type=Path,
        help="Optional matching bench_worker_tiers reports",
    )
    parser.add_argument("--skip-pairs", type=int, default=60)
    args = parser.parse_args()
    trace = read(args.trace)
    if bool(args.control) != bool(args.worker):
        parser.error("Use --control and --worker together")
    if "sites" not in trace:
        parser.error("Use a profile collected with --lifetimes")
    if args.control:
        check(trace, read(args.control), read(args.worker))
    report(trace)
    if args.sessions:
        if not 0 <= 2 * args.skip_pairs < len(trace["rows"]) - 1:
            parser.error("Choose a nonnegative warmup shorter than the session")
        positions(trace, args.sessions, args.skip_pairs)


if __name__ == "__main__":
    main()
