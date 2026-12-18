"""Render the README charts from checked edge measurements without running any programs."""

import json
import lzma
from html import escape
from pathlib import Path
from statistics import geometric_mean, median

ASSETS = Path(__file__).resolve().parents[1] / "docs/benchmarks/2026-12-16"
WARM = ASSETS.with_name("2026-12-17")
README = ASSETS.with_name("2026-12-18") / "preview7"
SERIES = {
    "scriptw": ("Scriptw WASI", "#33efbc"),
    "porffor": ("Porffor α28", "#ff7889"),
    "stripped": ("Porffor α28 stripped", "#ffad74"),
    "node": ("Node 26 / V8", "#ffdc56"),
}


def chart(name, title, caption, date, rows, series=SERIES, directory=ASSETS):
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
    (directory / f"{name}.svg").write_text("\n".join(svg))


def render(data, directory=ASSETS):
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
    chart("runtime", "Runtime", "Process launch through exit · Six edge apps · Lower is faster", date, runtime, directory=directory)
    chart("compile-time", "Compile time", "JavaScript to native executable · Six edge apps · Lower is faster",
          date, compile_time, directory=directory)
    chart("size", "Standalone executable size", "Total for six edge apps · Excludes shared system libraries",
          date, size, directory=directory)


def render_react(data, directory=ASSETS):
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
          data["date"], rows, series, directory)


def render_handlers(data, directory=WARM):
    labels = {"json-api": "JSON API", "router": "Router", "query": "Query",
              "middleware": "Middleware", "html": "HTML", "nested-result": "Nested result"}
    engines = {"scriptw": "Scriptw", "node": "Node 26", "porffor": "Porffor"}
    rows = {}
    for case in data["handlers"]["cases"]:
        label = labels[case["name"].removeprefix("warm-edge-")]
        for key in engines:
            result = case["engines"][key]
            if "mismatch" in result or "unsupported" in result or len(result["samples"]) != data["rounds"]:
                raise ValueError(f"Incomplete {key} results for {label}")
            rows.setdefault(label, {})[key] = median(result["samples"])
    if len(rows) != len(labels):
        raise ValueError("Missing warm workloads")
    maximum = max(max(row.values()) for row in rows.values())
    desc = ". ".join(label + " " + ", ".join(f"{engines[k]} {v:.1f}" for k, v in row.items())
                     for label, row in rows.items())
    svg = [
        '<svg xmlns="http://www.w3.org/2000/svg" width="880" height="448" viewBox="0 0 880 448" '
        'role="img" aria-labelledby="title desc">',
        '<title id="title">Warm edge handlers</title>',
        f'<desc id="desc">Median microseconds per batch. {escape(desc)}.</desc>',
        '<rect width="880" height="448" rx="16" fill="#101629"/>',
        '<g font-family="DejaVu Sans, sans-serif" fill="#f7f9ff">',
        '<text x="26" y="37" font-size="24" font-weight="bold">Warm edge handlers</text>',
        f'<text x="854" y="35" text-anchor="end" font-size="15" fill="#c1cce4">{data["date"]}</text>',
        '<text x="26" y="68" font-size="16" fill="#c1cce4">Median µs per batch · Lower is faster</text>',
    ]
    for i, (key, name) in enumerate(engines.items()):
        x, color = 646 + 104 * i, SERIES[key][1]
        svg.append(f'<text x="{x}" y="68" text-anchor="end" font-size="17" fill="{color}">{name}</text>')
        for j, (label, row) in enumerate(rows.items()):
            y = 90 + j * 58
            if i == 0:
                svg.append(f'<text x="26" y="{y + 23}" font-size="18">{label}</text>')
                svg.append(f'<rect x="176" y="{y}" width="380" height="36" rx="4" fill="#252e46"/>')
            value = row[key]
            svg.append(f'<rect x="176" y="{y + i * 13}" width="{380 * value / maximum:.3f}" '
                       f'height="10" rx="2" fill="{color}"/>')
            svg.append(f'<text x="{x}" y="{y + 23}" text-anchor="end" font-size="18" '
                       f'font-weight="bold" fill="{color}">{value:.1f}</text>')
    (directory / "warm.svg").write_text("\n".join(svg + ["</g>", "</svg>", ""]))


def render_split(data):
    trials = data["samples"]["health"]
    series = {"published": ("Preview 2", "#ffdc56"), "bundled": ("Main bundled", "#33efbc"),
              "split": ("Main split", "#ff7889")}
    rows = []
    for key in series:
        ms = median(trial[key][1][0] for trial in trials) / 1e6
        rows.append((key, ms, f"{ms:.2f} ms"))
    chart("split", "First React Server Components request",
          f"Local workerd after a health check · Median of {len(trials)} HTTP requests · Lower is faster",
          data["date"], rows, series, WARM)


def render_chunk_calls(data):
    rows, series = [], {}
    for i, route in enumerate(["Flight", "HTML"]):
        for variant, name, color in [("previous", "Original", "#ff7889"),
                                     ("intermediate", "Local calls", "#ffdc56"),
                                     ("split", "Both", "#33efbc")]:
            key = route + variant
            series[key] = (f"{route} · {name}", color)
            samples = data["counts"][variant]["samples"][4+i::2]
            counts = {sum(row["hits"].values()) for row in samples}
            if len(counts) != 1:
                raise ValueError(f"Inconsistent warm stub counts for {key}")
            value = counts.pop()
            rows.append((key, value, f"{value:,}"))
    chart("chunk-calls", "Lazy function stubs reached per warm request",
          "React Router storefront · Both = local calls + direct closure dispatch",
          data["date"], rows, series, WARM)


def render_cold(data):
    trials = data["http"]["candidate"]["samples"]["direct"]
    colors = {"previous": "#ff7889", "split": "#33efbc", "bundled": "#ffdc56"}
    labels = {"previous": "Before", "split": "Preview 3", "bundled": "Bundled"}
    rows, series = [], {}
    for i, stage in enumerate(["Flight", "HTML"]):
        for variant in labels:
            key = stage + variant
            series[key] = (f"{stage} · {labels[variant]}", colors[variant])
            ms = median(t[variant][i][0] for t in trials) / 1e6
            rows.append((key, ms, f"{ms:.1f} ms"))
    chart("cold", "Cold React Worker in local workerd",
          "Median HTTP time · Flight includes process startup · HTML follows Flight in the same process",
          data["date"], rows, series, WARM)


def render_readme():
    with lzma.open(README / "measurements.json.xz") as source:
        data = json.load(source)
    cold = data["standalone"]
    warm = data["handlers"]
    react = data["react"]
    if not cold["revision"] == warm["revision"] == react["revision"]:
        raise ValueError("Mismatched Scriptw revisions")
    for tool in ("scriptw", "node", "porffor"):
        artifact = "compiler" if tool == "scriptw" else tool
        if cold["tools"][artifact]["sha256"] != warm["tools"][tool]["sha256"]:
            raise ValueError(f"Mismatched {tool} builds")
    if cold["tools"]["compiler"]["sha256"] != react["sha256"]["scriptw-compiler"]:
        raise ValueError("Mismatched React compiler")
    if cold["versions"]["node"] != "v" + react["node"]:
        raise ValueError("Mismatched Node versions")
    render(cold, README)
    render_handlers(data, README)
    render_react(react, README)


if __name__ == "__main__":
    render_readme()
    with lzma.open(ASSETS / "comparison.json.xz") as source:
        render(json.load(source))
    render_react(json.loads((ASSETS / "react.json").read_text()))
    with lzma.open(WARM / "arrays.json.xz") as source:
        latest = json.load(source)
    render_handlers(latest)
    render_react(latest["react"], WARM)
    with lzma.open(WARM / "split.json.xz") as source:
        render_split(json.load(source)["launch"])
    with lzma.open(WARM / "chunk-calls.json.xz") as source:
        render_chunk_calls(json.load(source))
    with lzma.open(WARM / "cold.json.xz") as source:
        render_cold(json.load(source))
