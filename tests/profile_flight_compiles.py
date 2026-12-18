"""Map optimizing Wasm compilations to the response interval in which the trace line finished."""

import argparse
import json
import os
import re
import tempfile
from bisect import bisect_right
from contextlib import ExitStack, closing
from pathlib import Path

from bench_split_worker import build, reference_requests, response_steps, sha
from bench_worker_tiers import orders
from profile_worker_functions import (
    body_sizes,
    function_labels,
    function_names,
    optimization_events,
    source_name,
)
from test_react import FIXTURES, ROUTES, run


def prepare(work, key, compiler, sources, flags, profile=None, minimum=None):
    explain = work / (key + ".log")
    files = build(work, key, compiler, sources, explain=explain)
    (runtime,) = [r for line in explain.read_text().splitlines() if (r := json.loads(line))["scope"] == "runtime"]
    names = function_names(compiler, sources, work / "lazy.mjs", runtime["symbols"])
    dest = work / key
    sizes = body_sizes({p.stem: p for p in dest.rglob("*.wasm")})
    labels, _ = function_labels(runtime, sizes)
    plan = None
    if profile:
        from outline_cold_arms import outline

        plan = outline(dest, files, profile, minimum)
        mod = plan["chunk"]
        sizes[mod] = body_sizes({mod: dest / "app.wasm.chunks" / f"{mod}.wasm"})[mod]
        for site, i in plan["sites"].items():
            labels[mod, i] = "cold." + site
    config = (dest / "config.capnp").read_text()
    (dest / "trace.capnp").write_text(config.replace("services =", f"v8Flags = {json.dumps(flags)}, services ="))
    functions = {}
    for (mod, i), label in labels.items():
        functions[f"{mod}#{i}"] = {"symbol": label, "source": source_name(label, names), "bytes": sizes[mod][i]}
    return files, sizes, functions, plan


def join(rows, log, sizes):
    # A partial line at a response boundary belongs to the next interval.
    offsets = [row.pop() for row in rows]
    log.seek(0)
    data = log.read(offsets[-1])
    data = data[: data.rfind(b"\n") + 1]
    ends = [line.start() for line in re.finditer(b"\n", data)]
    for row in rows:
        row.append([])
    for line, mod, i, us, machine in optimization_events(data.decode(), sizes):
        rows[bisect_right(offsets, ends[line])][-1].append([f"{mod}#{i}", us, machine])


def measure(args, work):
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [FIXTURES / "utf8.mjs", FIXTURES / "host.mjs", dd / "src/dd_url.js", dd / "src/dd_web_runtime.js"]
    expected = reference_requests(work, worker, sources, args.pairs, ROUTES)
    workerd = args.workerd.resolve()
    report = {
        "cpus": sorted(os.sched_getaffinity(0)),
        "workerd": sha(workerd),
        "version": run(workerd, "--version").decode(),
        "pairs": args.pairs,
        "trials": args.trials,
        "routes": ROUTES,
        "builds": {},
        "samples": [],
        "inputs": {p.name: sha(p) for p in [worker, *sources, FIXTURES / "workerd.mjs"]},
        "columns": ["wall_ns", "cpu_ns", "main_ns", "events"],
        "event": ["function", "us", "code_bytes"],
    }
    flags = report["flags"] = ["--trace-wasm-compilation-times"]
    if args.sync_index is not None:
        flags.extend(
            ["--wasm-sync-tier-up", f"--wasm-tier-up-filter={args.sync_index}", "--wasm-tiering-budget=1300000"]
        )
    sizes, labels = {}, {}
    cases = [("previous", args.previous, None), ("split", args.compiler, args.cold_minimum)]
    if args.intermediate_minimum:
        cases.append(("intermediate", args.compiler, args.intermediate_minimum))
    for key, compiler, minimum in cases:
        files, sizes[key], labels[key], plan = prepare(
            work, key, compiler.resolve(), sources, flags, args.cold_arms if minimum else None, minimum
        )
        report["builds"][key] = {"files": files, "functions": {}, "outline": plan}
    for trial, order in enumerate(orders(list(sizes), args.trials)):
        with ExitStack() as stack:
            logs, streams, rows = {}, {}, {}
            for key in order:
                log = logs[key] = stack.enter_context(tempfile.TemporaryFile())
                chunks = {int(mod) for mod in sizes[key] if mod != "app"}
                steps = response_steps(
                    workerd,
                    work / key,
                    chunks,
                    expected,
                    False,
                    ROUTES,
                    config="trace.capnp",
                    threads=True,
                    stdout=log,
                    interleave=True,
                    line_buffered=True,
                    observe=lambda response, out=log: [os.fstat(out.fileno()).st_size],
                )
                streams[key] = stack.enter_context(closing(steps))
                rows[key] = []
            for turn in orders(order, args.pairs):
                for key in turn:
                    for _ in ROUTES:
                        rows[key].append(next(streams[key]))
            for key in order:
                if next(streams[key], None) is not None:
                    raise ValueError("Unexpected extra response")
                join(rows[key], logs[key], sizes[key])
                for row in rows[key]:
                    for name, _, _ in row[-1]:
                        report["builds"][key]["functions"][name] = labels[key][name]
        report["samples"].append(rows)
        args.json.write_text(json.dumps(report) + "\n")
        print(f"Checked trial {trial + 1}/{args.trials}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("dd", "workerd", "previous", "compiler", "json"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--sync-index", type=int, help="Diagnostic synchronous tier-up at a tenth of the budget")
    parser.add_argument("--cold-arms", type=Path)
    parser.add_argument("--cold-minimum", type=int, default=60)
    parser.add_argument("--intermediate-minimum", type=int)
    parser.add_argument("--pairs", type=int, default=160)
    parser.add_argument("--trials", type=int, default=8)
    args = parser.parse_args()
    if args.intermediate_minimum is not None and not args.cold_arms:
        parser.error("--intermediate-minimum requires --cold-arms")
    if (
        min(
            args.pairs,
            args.trials,
            args.cold_minimum,
            1 if args.intermediate_minimum is None else args.intermediate_minimum,
        )
        < 1
    ):
        parser.error("Expected positive trial, pair and instruction counts")
    with tempfile.TemporaryDirectory() as tmp:
        measure(args, Path(tmp))
