"""Compare checked workerd sessions at matched request counts or within a route window."""
import argparse
import json
import lzma
from pathlib import Path
import random
from statistics import median
from xml.sax.saxutils import escape


def load_report(path):
    opener = lzma.open if path.suffix == ".xz" else open
    with opener(path, "rt") as file:
        data = json.load(file)
    cases = {f"{build}/{mode}" for build in data["builds"] for mode in data["modes"]}
    n = data["pairs"] * 2 + int(data["health"])
    if data["columns_ns"] not in (["wall", "cpu"], ["wall", "cpu", "main"]):
        raise ValueError("Unexpected clock columns")
    if len(data["samples"]) != data["trials"] or not data["samples"]:
        raise ValueError("Incomplete trial series")
    if set(data["trace"]) != cases or set(data["bootstrap_miss"]) != cases:
        raise ValueError("Missing controls")
    for trial in data["samples"]:
        if set(trial) != cases or any(len(rows) != n for rows in trial.values()):
            raise ValueError("Unmatched cases or responses")
        for rows in trial.values():
            if any(len(r) != len(data["columns_ns"]) or min(r[:2]) <= 0 for r in rows):
                raise ValueError("Invalid clock sample")
    return data


def paired(values, reference):
    ratios = [x / y for x, y in zip(values, reference, strict=True)]
    rng = random.Random(42)
    n = len(ratios)
    samples = sorted(median(rng.choices(ratios, k=n)) for _ in range(5000))
    return tuple((x - 1) * 100 for x in (median(ratios), samples[125], samples[4874]))


def totals(rows):
    clocks = tuple(sum(column) / 1e6 for column in zip(*rows, strict=True))
    if len(clocks) == 2:
        return clocks
    wall, cpu, main = clocks
    # Clocks are sampled sequentially. Preserve small negative residuals.
    return wall, cpu, main, cpu - main


def windows(data, args):
    health = int(data["health"])
    count = 2 * data["pairs"]
    if health:
        yield "health", slice(0, 1)
    if args.skip_pairs >= data["pairs"]:
        raise ValueError("The warmup would leave no responses")
    start = health + args.skip_pairs * 2
    remaining = count - args.skip_pairs * 2
    routes = data["routes"]
    single = len(set(routes)) == 1
    selected = args.route
    if single:
        selected = "flight" if routes[0].endswith(".rsc") else "html"
        if args.route not in ("both", selected):
            raise ValueError(f"This run contains only {selected} responses")
    step = 1
    if not single and args.route != "both":
        start += int(args.route == "html")
        remaining //= 2
        step = 2
    points = args.at or sorted({x for x in (1, 2, 10, 40, 80, 120, remaining) if x <= remaining})
    for n in points:
        if n < 1 or n > remaining:
            raise ValueError(f"Choose between 1 and {remaining} responses for this window")
        route = {"both": "mixed", "flight": "Flight", "html": "HTML"}[selected]
        yield f"{n} {route}", slice(start, start + n * step, step)


def payback(data, reference, name):
    """First complete pair after the last tie or loss, censored at the last pair."""
    offset = int(data["health"])
    points = []
    for trial in data["samples"]:
        delta = last_loss = 0
        rows = zip(trial[name][offset:], trial[reference][offset:], strict=True)
        for i, (candidate, baseline) in enumerate(rows, 1):
            delta += candidate[1] - baseline[1]
            if i % 2 == 0 and delta >= 0:
                last_loss = i
        points.append(last_loss + 2)
    limit = 2 * data["pairs"]
    won = sum(p <= limit for p in points)
    # Include censored trials when locating both middle order statistics.
    points.sort()
    n = len(points)
    middle = points[(n-1)//2:n//2+1]
    if min(middle) > limit:
        result = f">{limit}"
    elif max(middle) > limit:
        result = "censored"
    else:
        result = f"{median(middle):g}"
    return result, won


def chart(path, groups, data, args):
    # Each session length has its own scale. Split the median total using
    # the main-thread share of the same observations at the median.
    threads = "main" in data["columns_ns"]
    labels = dict(args.label)
    unknown = labels.keys() - data["trace"].keys()
    if unknown:
        raise ValueError(f"Unknown chart series {sorted(unknown)}")
    order = list(dict.fromkeys([*labels, *data["trace"]]))
    y = 93
    elements = []

    def label(x, y, text, size=15, color="#f4f7ff"):
        elements.append(f'<text x="{x}" y="{y}" font-size="{size}" fill="{color}">'
                        f'{escape(text)}</text>')

    label(26, 36, "React Router · median process CPU by session length", 23)
    note = "Health separate" if data["health"] else "Direct start"
    label(26, 63, f"{note} · {args.skip_pairs} warmup pairs · ms · separate scale per group",
          15, "#c1cce4")
    if threads:
        label(630, 63, "Main thread", 15, "#39eaba")
        label(754, 63, "Other threads", 15, "#ff9289")
    for title, cases in groups:
        label(26, y + 6, title.replace("mixed", "alternating responses"), 17, "#9ec3ff")
        y += 16
        scale = 520 / max(median(row[1] for row in rows) for rows in cases.values())
        for name in order:
            rows = cases[name]
            ordered = sorted(rows, key=lambda row: row[1])
            n = len(rows)
            middle = ordered[(n-1)//2:n//2+1]
            cpu = median(row[1] for row in middle)
            main = median(row[2] for row in middle) if threads else cpu
            build, mode = name.split("/")
            if mode.isdecimal():
                budget = int(mode)
                display = f"Budget {budget // 1000000}M" if budget % 1000000 == 0 else mode
            else:
                display = "V8 default" if mode == "default" else "Liftoff only"
            if len(data["builds"]) > 1:
                role = {"previous": "Prior", "intermediate": "Middle", "split": "New"}
                display = role.get(build, build) + " · " + display
            label(26, y + 15, labels.get(name, display))
            x = 225
            for value, color in [(main, "#39eaba"), (cpu - main, "#ff9289")]:
                width = max(0, value * scale)
                elements.append(f'<rect x="{x:.2f}" y="{y}" width="{width:.2f}" '
                                f'height="17" fill="{color}"/>')
                x += width
            label(round(x + 10), y + 15, f"{cpu:,.2f}")
            y += 27
        y += 21
    path.write_text(f'<svg xmlns="http://www.w3.org/2000/svg" width="900" height="{y}" '
                    f'viewBox="0 0 900 {y}" role="img">\n'
                    '<title>React Router process CPU in milliseconds</title>\n'
                    f'<rect width="900" height="{y}" rx="16" fill="#101629"/>\n'
                    '<g font-family="DejaVu Sans, sans-serif">\n' +
                    "\n".join(elements) + "\n</g></svg>\n")


def compilation_report(data, reference, function):
    traces = data.get("compilations")
    if not traces or not reference.endswith("/default"):
        raise ValueError("Use --compile-trials and a default-mode reference for per-function comparisons")
    if not any(function in events for t in traces for events in t.values()):
        raise ValueError(f"No optimization events for {function}")
    print(f"{function} · {len(traces)} matched default-mode traces · verify the same index in each build")
    print("Median optimization duration and machine bytes per trace, including zero for absent events")
    durations = {}
    sizes = {}
    for build in data["builds"]:
        rows = [t[build].get(function, []) for t in traces]
        durations[build] = [sum(us for us, _ in row) for row in rows]
        sizes[build] = [sum(n for _, n in row) for row in rows]
    ref = reference.split("/")[0]
    for build, values in durations.items():
        line = (f"  {build:16} {sum(v > 0 for v in values):3}/{len(traces)} observed"
                f"  {median(values)/1000:8.2f} ms  {median(sizes[build]):8g} bytes")
        if build != ref and all(durations[ref]):
            change, low, high = paired(values, durations[ref])
            line += f"  {change:+6.1f}% [{low:+6.1f}, {high:+6.1f}]"
        print(line)


def report(data, args):
    names = list(data["trace"])
    ref = args.reference
    if ref not in names:
        raise ValueError(f"Unknown reference. Choose from {names}")
    print(f"{data['started']}   {data['trials']} paired trials   CPU affinity {data['cpus']}")
    for key, build in data["builds"].items():
        print(key, build["version"], sum(f["bytes"] for f in build["files"].values()), "Wasm bytes")
    print(f"Separate traces through {data['trace_pairs']} pairs (Liftoff / TurboFan)")
    for name in names:
        trace = data["trace"][name]
        miss = "  bootstrap cache miss in timed run" if data["bootstrap_miss"][name] else ""
        print(f"  {name:22} {trace['Liftoff']:5} / {trace['TurboFan']:4}{miss}")
    if data.get("interleave"):
        print("Workers rotated after each pair. Wall times exclude other Workers. Bootstrap cache unmeasured.")
    if args.function:
        compilation_report(data, ref, args.function)
    print(f"Median totals in ms, paired % change vs {ref} [95% bootstrap interval]")
    print(f"Skip {args.skip_pairs} pairs. Health is separate. Direct starts include launch in the first response.")
    extra = "     main    other" if "main" in data["columns_ns"] else ""
    print(f"window      build/mode                 wall      cpu{extra}    "
          "wall change                cpu change")
    groups = []
    for label, selection in windows(data, args):
        times = {key: [totals(t[key][selection]) for t in data["samples"]] for key in names}
        groups.append((label, times))
        for name, rows in times.items():
            middle = [median(column) for column in zip(*rows)]
            line = f"{label:11} {name:22}" + "".join(f"{m:9.2f}" for m in middle)
            if name != ref:
                for i in (0, 1):
                    change, low, high = paired([r[i] for r in rows], [r[i] for r in times[ref]])
                    line += f"  {change:+6.1f} [{low:+6.1f}, {high:+6.1f}]"
            print(line)
    if not args.skip_pairs and args.route == "both":
        print(f"Median response count from which cumulative CPU stayed below {ref}")
        print("Checked at pair boundaries through the final response, excluding health")
        for name in names:
            if name != ref:
                count, won = payback(data, ref, name)
                print(f"  {name:22} {count:>6}    ended ahead in {won}/{data['trials']} trials")
    if args.svg:
        chart(args.svg, groups, data, args)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path, help="bench_worker_tiers JSON or JSON.xz")
    parser.add_argument("--reference", default="split/default", help="build/mode for paired comparisons")
    parser.add_argument("--function", help="Compare matched compilation traces for MODULE#INDEX")
    parser.add_argument("--svg", type=Path, help="Draw median CPU bars for each window")
    parser.add_argument("--label", nargs=2, action="append", default=[], metavar=("BUILD/MODE", "TEXT"),
                        help="Name an SVG series. Repeated labels set the display order.")
    parser.add_argument("--route", choices=("both", "flight", "html"), default="both")
    parser.add_argument("--skip-pairs", type=int, default=0, help="Exclude this many initial pairs")
    parser.add_argument("--at", type=int, nargs="+", help="Cumulative response counts after filtering")
    args = parser.parse_args()
    if args.skip_pairs < 0:
        parser.error("Warmup must be nonnegative")
    try:
        report(load_report(args.data), args)
    except ValueError as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
