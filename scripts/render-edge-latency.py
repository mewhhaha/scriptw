"""Render the 2026-12-04 (v0.1.0-preview.12) edge comparison from its published process samples."""

import json
import lzma
from pathlib import Path
from statistics import median

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.ticker import MaxNLocator, StrMethodFormatter


ASSETS = Path(__file__).resolve().parents[1] / "docs/rust-rewrite/assets/local-20261204-p12"
COLORS = ("#006b70", "#a75119")


def render(measurements):
    workloads = sorted(key for key in measurements["process"] if key.startswith("edge-"))
    cold, tenant, warm = [], [], []
    for key in workloads:
        launches = measurements["process"][key]["times_ns"]
        cold.append([median(launches[actor]) / 1_000_000 for actor in ("scriptw_run", "node26")])

        # Sum the four actual tenant phases (state+linker, register, instantiate, execute),
        # excluding runtime_precompiled's diagnostic /proc residency snapshots.
        stages = measurements["stages"][key]
        sw_tenant = median(sum(row[3:7]) for row in stages["candidate-file"]) / 1_000
        n26_tenant = median(row[-1] for row in stages["node26"]) / 1_000
        tenant.append([sw_tenant, n26_tenant])

        warm_meds = measurements["warm_pinned"]["medians_us"][key]
        warm.append([warm_meds["scriptw_run"], warm_meds["node26_classic"]])

    panels = (
        ("Fresh process", "Launch through exit (scriptw-run)", "Median milliseconds", cold, max(map(max, cold)), ".2f"),
        ("Fresh tenant", "Create Store or context and run", "Median microseconds", tenant, max(map(max, tenant)), ",.0f"),
        ("Warm execution", "Steady-state run(), 1 CPU", "Median microseconds", warm, max(map(max, warm)), ",.1f"),
    )
    figure, axes = plt.subplots(1, 3, figsize=(10.9, 4.55), sharey=True)
    figure.subplots_adjust(left=.134, right=.984, top=.70, bottom=.13, wspace=.14)
    for axis, (title, subtitle, unit, pairs, maximum, number_format) in zip(axes, panels):
        for actor, (color, name) in enumerate(zip(COLORS, ("Scriptw", "Node 26 / V8"))):
            values = [pair[actor] for pair in pairs]
            positions = [index + (actor - .5) * .34 for index in range(len(pairs))]
            bars = axis.barh(positions, values, height=.29, color=color, label=name)
            labels = [format(value, number_format) for value in values]
            axis.bar_label(bars, labels=labels, padding=3, fontsize=8.4)

        axis.set_title(title, loc="left", fontsize=13, fontweight="bold", pad=22)
        axis.text(0, 1.035, subtitle, transform=axis.transAxes, fontsize=9, color="#475569")
        axis.set_xlabel(unit, fontsize=9, color="#475569")
        axis.set_xlim(0, maximum * 1.25)
        axis.xaxis.set_major_locator(MaxNLocator(nbins=4, steps=(1, 2, 2.5, 5, 10)))
        axis.xaxis.set_major_formatter(StrMethodFormatter("{x:,.0f}"))
        axis.set_axisbelow(True)
        axis.grid(axis="x", color="#e2e3e7", linewidth=.7)
        axis.spines[["left", "top", "right"]].set_visible(False)
        axis.spines["bottom"].set_color("#cbd5e1")
        axis.tick_params(axis="both", length=0, pad=4, labelsize=9)

    axes[0].set_yticks(range(len(workloads)), [key.removeprefix("edge-") for key in workloads])
    axes[0].set_ylim(len(workloads) - .45, -.55)
    figure.text(.025, .905, "Edge workload latency", fontsize=18, fontweight="bold")
    figure.text(.025, .845, f"Ryzen 7 7800X3D · {measurements['date']} · Lower is faster",
                fontsize=10, color="#475569")
    handles, labels = axes[0].get_legend_handles_labels()
    figure.legend(handles, labels, ncol=2, loc="upper right", bbox_to_anchor=(.99, .979),
                  frameon=False, fontsize=10, handlelength=1.1, columnspacing=1.3)
    return figure


if __name__ == "__main__":
    with lzma.open(ASSETS / "measurements.json.xz", "rt") as source:
        data = json.load(source)
    with plt.rc_context({"font.family": "DejaVu Sans", "svg.fonttype": "none",
                         "svg.hashsalt": "scriptw-edge-latency-20261204-p12"}):
        figure = render(data)
        output = ASSETS / "edge-latency.svg"
        figure.savefig(output, metadata={"Date": None, "Title": "Edge workload latency"})
        plt.close(figure)
        output.write_text("\n".join(line.rstrip() for line in output.read_text().splitlines()) + "\n")
