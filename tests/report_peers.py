"""Write the checked three-engine backlog, optionally gating a controlled rerun."""
import argparse
import collections
import json
from pathlib import Path
import random
from statistics import median


def valid(engine):
    return not ("mismatch" in engine or "unsupported" in engine) and bool(engine["samples"])


def interval(current, peer):
    """Paired bootstrap of the ratio of medians, using the same round indices."""
    n = len(current)
    if n < 5 or len(peer) != n or min(peer) <= 0 or min(current) <= 0:
        return None
    rng = random.Random(406)
    ratios = []
    for _ in range(3000):
        indices = rng.choices(range(n), k=n)
        ratios.append(median(current[j] for j in indices) / median(peer[j] for j in indices))
    ratios.sort()
    return ratios[75], ratios[2924]


def compare(current, peer):
    for engine in (current, peer):
        if not valid(engine):
            return ("mismatch" if "mismatch" in engine else "unsupported", "—")
    a, b = current["samples"], peer["samples"]
    ci = interval(a, b)
    if not ci:
        return "inconclusive", "—"
    lo, hi = ci
    label = "lead" if hi < 0.98 else "loss" if lo > 1.02 else "inconclusive"
    return label, f"{median(a)/median(b):.3f} [{lo:.3f}, {hi:.3f}]"


def result(engine):
    if valid(engine):
        return f'{median(engine["samples"]):.3f}'
    return "mismatch" if "mismatch" in engine else "unsupported"


def gate(data, previous):
    # Enable deliberately on the same controlled host. A machine description
    # alone cannot tell whether an otherwise identical CPU was under load.
    for field in ("fixture", "cpu", "machine", "kernel"):
        if previous[field] != data[field]:
            raise ValueError(f"{field} changed")
    for tool in ("wtime-aot", "porffor", "node", "clang"):
        if previous["tools"][tool] != data["tools"][tool]:
            raise ValueError(f"{tool} changed")
    current = {row["name"]: row for row in data["cases"]}
    bad = []
    for old in previous["cases"]:
        name = old["name"]
        new = current[name]
        if (old["source"],old["stdout"]) != (new["source"],new["stdout"]):
            raise ValueError(f"source or oracle changed for {name}")
        a, b = (row["engines"]["scriptw"] for row in (new, old))
        if not valid(b):
            continue
        if not valid(a):
            bad.append(name)
            continue
        ci = interval(a["samples"], b["samples"])
        if not ci:
            raise ValueError(f"insufficient comparable rounds for {name}")
        if ci[0] > 1.05:
            bad.append(name)
    if bad:
        raise SystemExit("Regressions in " + ", ".join(bad))


def report(data):
    for warm in (False, True):
        group = []
        counts = collections.Counter()
        for row in data["cases"]:
            if bool(row["batches"]) != warm:
                continue
            sw, node, porf = (row["engines"][k] for k in ("scriptw", "node", "porffor"))
            a, ra = compare(sw, node)
            b, rb = compare(sw, porf)
            if a == b == "lead":
                outcome = "win"
            else:
                outcome = ", ".join(f"{peer} {status}" for peer, status in (("Node",a),("Porffor",b))
                                    if status != "lead")
            counts["win" if outcome=="win" else "open"] += 1
            group.append([row["name"], result(sw), result(node), result(porf), ra, rb, outcome])
        if group:
            title = "Warm handlers in µs per batch" if warm else "Fresh processes in ms"
            print(f"## {title}\n")
            print(f'{counts["win"]} wins and {counts["open"]} open comparisons.\n')
            print("| Workload | Scriptw | Node | Porffor | vs Node | vs Porffor | Status |")
            print("| --- | ---: | ---: | ---: | --- | --- | --- |")
            for line in sorted(group, key=lambda x: (x[-1]=="win",x[0])):
                print("| " + " | ".join(line) + " |")
            print()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("samples", type=Path)
    parser.add_argument("--gate", type=Path)
    args = parser.parse_args()
    data = json.loads(args.samples.read_text())
    report(data)
    if args.gate:
        gate(data, json.loads(args.gate.read_text()))
