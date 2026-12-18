"""Measure matched React renders on warm native instances of two to four builds."""

import argparse
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import tempfile
import time

from test_react import ROUTES, SCRIPTW, compare, prepare, run
from report_worker_tiers import paired


def measure(args, work):
    worker = args.dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    routes = {"mixed": ROUTES, "flight": ROUTES[:1], "html": ROUTES[1:]}[args.mix]
    # Keep the same request count in each run, including warmup.
    factor = len(ROUTES) // len(routes)
    warmups = args.warmups * factor
    rounds = (args.warmups + args.pairs) * factor
    expected, options, linker = prepare(args.dd, worker, rounds, work, routes)
    compilers = {"previous": args.previous, "current": args.compiler}
    if args.intermediate:
        compilers["intermediate"] = args.intermediate
    if args.control:
        compilers["control"] = args.control
    programs, builds = {}, {}
    for name, cli in compilers.items():
        library = work / (name + ".so")
        run(cli, "precompile", "--embedded", *options, "-o", library)
        builds[name] = dict(bytes=library.stat().st_size,
                            sha256=hashlib.sha256(library.read_bytes()).hexdigest())
        programs[name] = linker.link(library)

    trials, collections, memory = [], [], []
    for trial in range(args.trials):
        names = list(programs)
        cycle, offset = divmod(trial, len(names))
        order = names[offset:] + names[:offset]
        if cycle % 2:
            order.reverse()
        rows = {name: {route: [] for route in routes} for name in names}
        counts = {name: {route: [] for route in routes} for name in names}
        with ExitStack() as stack:
            apps = {name: stack.enter_context(programs[name].instantiate()) for name in order}
            for i in range(rounds):
                for name in order if i % 2 == 0 else reversed(order):
                    app = apps[name]
                    for j, route in enumerate(routes):
                        before = app.gc_count
                        start = time.thread_time_ns()
                        response = app.call("render", route)
                        if args.maintain:
                            # Include the synchronous maintenance cost on the
                            # response that offered the idle opportunity.
                            app.maintain()
                        elapsed = time.thread_time_ns() - start
                        counts[name][route].append(app.gc_count - before)
                        index = i * len(routes) + j
                        compare(response, expected[index], index, route)
                        rows[name][route].append(elapsed)
            # Linear memory only grows. Read the high water mark outside timing.
            memory.append({name: app.memory_bytes for name, app in apps.items()})
        trials.append(rows)
        collections.append(counts)
        print(f"Checked trial {trial + 1}/{args.trials}", flush=True)

    windows = (routes[:1], routes[1:], routes) if len(routes) == 2 else (routes,)
    for window in windows:
        totals = {name: [sum(sum(row[name][route][warmups:]) for route in window)
                         for row in trials] for name in programs}
        for ref in programs:
            if ref != "current":
                mid, low, high = paired(totals["current"], totals[ref])
                print(f"{'+'.join(window)} vs {ref} {mid:+.2f}% [{low:+.2f}, {high:+.2f}]")
    return dict(cpus=sorted(os.sched_getaffinity(0)), builds=builds, warmups=warmups, routes=routes,
                pairs=args.pairs, maintain=args.maintain, thread_cpu_ns=trials, collections=collections,
                linear_bytes=memory)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", required=True, type=Path)
    parser.add_argument("--previous", required=True, type=Path)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--intermediate", type=Path)
    parser.add_argument("--control", type=Path, help="Fourth build for a two-factor comparison")
    parser.add_argument("--maintain", action="store_true",
                        help="Offer idle maintenance after each render and include its CPU")
    parser.add_argument("--mix", choices=("mixed", "flight", "html"), default="mixed")
    parser.add_argument("--warmups", type=int, default=24)
    parser.add_argument("--pairs", type=int, default=64)
    parser.add_argument("--trials", type=int, default=12)
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    if args.warmups < 0 or min(args.pairs, args.trials) < 1:
        parser.error("Use nonnegative warmups and positive pairs and trials")
    args.dd = args.dd.resolve()
    with tempfile.TemporaryDirectory() as tmp:
        result = measure(args, Path(tmp))
        args.json.write_text(json.dumps(result) + "\n")
