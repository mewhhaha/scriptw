"""Render the README charts from checked edge measurements without running any programs."""

import json
import lzma
from html import escape
from pathlib import Path
from statistics import geometric_mean, median

ASSETS = Path(__file__).resolve().parents[1] / "docs/benchmarks/2026-12-16"
SERIES = {
    "scriptw": ("Scriptw WASI", "#33efbc"),
    "porffor": ("Porffor α28", "#ff7889"),
    "stripped": ("Porffor α28 stripped", "#ffad74"),
    "node": ("Node 26 / V8", "#ffdc56"),
}


def chart(name, title, caption, date, rows, series=SERIES):
    """Draw zero-based horizontal bars on a common linear scale within each file."""
    width, height = 880, 96 + 42 * len(rows)
    maximum = max(value for _, value, _ in rows)
    labels = [f"{series[key][0]} {label}" for key, _, label in rows]
    svg = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="img" aria-labelledby="title desc">',
        f'<title id="title">{escape(title)}</title>',
        f'<desc id="desc">{escape(caption)}. {date}. {escape(", ".join(labels))}.</desc>',
        f'<rect width="{width}" height="{height}" rx="16" fill="#101629"/>',
        '<g font-family="DejaVu Sans, sans-serif" fill="#f7f9ff">',
        f'<text x="26" y="37" font-size="24" font-weight="bold">{escape(title)}</text>',
        f'<text x="854" y="35" text-anchor="end" font-size="15" fill="#c1cce4">{date}</text>',
        f'<text x="26" y="63" font-size="16" fill="#c1cce4">{escape(caption)}</text>',
    ]
    for i, (key, value, label) in enumerate(rows):
        text, color = series[key]
        y = 84 + 42 * i
        svg.extend([
            f'<text x="26" y="{y + 17}" font-size="18">{text}</text>',
            f'<rect x="232" y="{y}" width="485" height="22" rx="4" fill="#252e46"/>',
            f'<rect x="232" y="{y}" width="{485 * value / maximum:.3f}" height="22" rx="4" fill="{color}"/>',
            f'<text x="854" y="{y + 17}" text-anchor="end" font-size="18" font-weight="bold">{label}</text>',
        ])
    svg.extend(["</g>", "</svg>", ""])
    (ASSETS / f"{name}.svg").write_text("\n".join(svg))


def render(data):
    cases = list(data["cases"].values())
    if len(cases) != 6 or not data.get("end"):
        raise ValueError("These charts require a complete six-app run")
    date = data["start"][:10]
    runtime, compile_time, size = [], [], []
    for key in ("scriptw", "porffor", "node"):
        results = [case[key] for case in cases]
        if any(len(result["samples"]) != 48 for result in results):
            raise ValueError(f"Incomplete launch measurements for {key}")
        ms = geometric_mean(median(row[0] for row in result["samples"]) for result in results) / 1e6
        runtime.append((key, ms, f"{ms:.2f} ms"))
        if key == "node":
            continue
        for result in results:
            builds = result["builds"]
            if len(builds) != 3 or any(b["artifact"] != result["artifact"] for b in builds):
                raise ValueError(f"Incomplete builds or inconsistent output for {key}")
        seconds = geometric_mean(
            median(b["wall_ns"] for b in result["builds"]) for result in results
        ) / 1e9
        compile_time.append((key, seconds, f"{seconds:.3f} s"))
        total = sum(result["artifact"]["bytes"] for result in results)
        size.append((key, total, f"{total / 1e6:.3f} MB"))
    stripped = sum(case["porffor"]["stripped"]["bytes"] for case in cases)
    size.append(("stripped", stripped, f"{stripped / 1e6:.3f} MB"))
    chart("runtime", "Runtime", "Process launch through exit · Six edge apps · Lower is faster", date, runtime)
    chart("compile-time", "Compile time", "JavaScript to native executable · Six edge apps · Lower is faster",
          date, compile_time)
    chart("size", "Standalone executable size", "Total for six edge apps · Excludes shared system libraries",
          date, size)


def render_react(data):
    rows, series = [], {}
    count = data["rounds"] * len(data["trials_ns"])
    for route, label in (("/projects/runtime.rsc", "Flight"), ("/projects/runtime", "HTML")):
        for host, engine in (("scriptw", "Scriptw"), ("node", "Node 26")):
            samples = [ns for trial in data["trials_ns"] for ns in trial[host][route][data["warmups"]:]]
            if len(samples) != count:
                raise ValueError(f"Incomplete {engine} measurements for {route}")
            ms = median(samples) / 1e6
            key = (route, host)
            series[key] = (f"{label} · {engine}", SERIES[host][1])
            rows.append((key, ms, f"{ms:.2f} ms"))
    chart("react", "React Server Components",
          f"Median warm render · {count} requests per route and host · Lower is faster",
          data["date"], rows, series)


if __name__ == "__main__":
    with lzma.open(ASSETS / "comparison.json.xz") as source:
        render(json.load(source))
    render_react(json.loads((ASSETS / "react.json").read_text()))
