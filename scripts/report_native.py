"""Compare paired native CPU samples from bench_strings.benchmark and its callers."""

import argparse
import json
import lzma
from math import ceil, isfinite
from pathlib import Path
from statistics import median
from xml.sax.saxutils import escape

from report_worker_tiers import paired


def read(path):
    with (lzma.open if path.suffix == ".xz" else open)(path, "rt") as source:
        cases = json.load(source)
    result = {}
    for case, rows in cases.items():
        before, after = rows["previous"], rows["current"]
        if (
            not before
            or len(before) != len(after)
            or not all(isfinite(t) and t > 0 for t in before + after)
        ):
            raise ValueError(f"Invalid paired CPU samples for {case} in {path}")
        result[case] = median(before), median(after), paired(after, before)
    return result


def chart(path, results, cases):
    colors = ("#43f2c8", "#ff75ac", "#ffe34a", "#67bcff")
    maximum = max(100 + data[k][2][0] for data in results.values() for k in cases)
    limit = max(110, 10 * ceil(maximum / 10))
    scale = 520 / limit
    height = 88 + len(cases) * (44 + 24 * len(results))
    svg = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 900 {height}" role="img">',
        "<title>Native CPU relative to each paired baseline</title>",
        '<rect width="900" height="100%" rx="14" fill="#101629"/>',
        '<g font-family="system-ui,sans-serif" fill="#f3f6ff">',
        '<text x="20" y="33" font-size="21" font-weight="bold">Native CPU by workload</text>',
        '<text x="20" y="59" font-size="15">Shorter is faster · Dashed line marks baseline · Labels show median paired change</text>',
    ]
    y = 90
    for case in cases:
        svg.append(
            f'<text x="20" y="{y}" font-size="16" font-weight="bold">{escape(case)}</text>'
        )
        y += 11
        top = y - 2
        for i, (name, data) in enumerate(results.items()):
            change = data[case][2][0]
            width = (100 + change) * scale
            color = colors[i % len(colors)]
            svg.extend(
                [
                    f'<text x="20" y="{y + 13}" font-size="15">{escape(name)}</text>',
                    f'<rect x="202" y="{y}" width="{width:.2f}" height="15" fill="{color}" rx="3"/>',
                    f'<text x="744" y="{y + 13}" font-size="15">{change:+.2f}%</text>',
                ]
            )
            y += 24
        x = 202 + 100 * scale
        svg.append(
            f'<path d="M{x:.2f} {top} V{y - 6}" stroke="#fff" stroke-dasharray="3 3"/>'
        )
        y += 33
    path.write_text("\n".join([*svg, "</g></svg>", ""]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--series", nargs=2, action="append", required=True, metavar=("LABEL", "JSON")
    )
    parser.add_argument("--case", action="append", help="Select and order workloads")
    parser.add_argument("--svg", type=Path)
    args = parser.parse_args()
    results = {label: read(Path(path)) for label, path in args.series}
    if len(results) != len(args.series):
        parser.error("Choose distinct series labels")
    cases = args.case or list(next(iter(results.values())))
    if not cases or any(set(cases) - data.keys() for data in results.values()):
        parser.error("Choose workloads present in every series")
    print("Median CPU ms per process and paired change [95% bootstrap interval]")
    for case in cases:
        print(case)
        for label, data in results.items():
            old, new, (change, low, high) = data[case]
            print(
                f"  {label:20} {old:8.2f} {new:8.2f}   {change:+6.2f}% [{low:+6.2f}, {high:+6.2f}]"
            )
    if args.svg:
        chart(args.svg, results, cases)


if __name__ == "__main__":
    main()
