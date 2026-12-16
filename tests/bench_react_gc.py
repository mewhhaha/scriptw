"""Measure request queues and optional idle GC with the DD React worker."""
import argparse
from collections import deque
import json
import math
from pathlib import Path
import statistics
import tempfile
import time

from test_react import ROUTES, SCRIPTW, codec_argument, compare, prepare, run


def p95(values):
    return sorted(values)[math.ceil(len(values) * 0.95) - 1]


def measure(vm, expected, routes, depth, gap, min_idle, maintain):
    # A saturated queue replaces each completed request immediately. In
    # burst mode all requests in a batch arrive together. Schedule the next
    # arrival before maintenance so an overrun delays the following batch.
    arrivals = deque()
    samples = []
    responses = []
    start = time.perf_counter()
    due = start
    for i in range(len(expected)):
        path = routes[i % len(routes)]
        if not arrivals:
            delay = due - time.perf_counter()
            if delay > 0:
                time.sleep(delay)
            arrivals.extend([due] * min(depth, len(expected) - i))
        arrival = arrivals.popleft()
        before = vm.gc_count
        begin = time.perf_counter()
        cpu = time.process_time()
        responses.append(vm.call("render", path))
        end = time.perf_counter()
        render_cpu = time.process_time() - cpu
        during = vm.gc_count - before
        if gap == 0 and i + 1 + len(arrivals) < len(expected):
            arrivals.append(end)
        idle_cpu = idle_wall = 0
        idle_gc = 0
        if not arrivals and i + 1 < len(expected):
            due = end + gap
            if maintain and time.perf_counter() + min_idle < due:
                cpu = time.process_time()
                now = time.perf_counter()
                collected = vm.maintain()
                idle_wall = time.perf_counter() - now
                idle_cpu = time.process_time() - cpu
                idle_gc = vm.gc_count - before - during
                if bool(idle_gc) != collected:
                    raise AssertionError("incorrect maintenance status")
        samples.append(dict(route=path, queue_ms=(begin-arrival)*1000,
                            latency_ms=(end-arrival)*1000, render_cpu_ms=render_cpu*1000,
                            render_gc=during, idle_gc=idle_gc, idle_ms=idle_wall*1000,
                            idle_cpu_ms=idle_cpu*1000))
    elapsed = end - start
    # Keep oracle comparisons outside the measured queue.
    for i, response in enumerate(responses):
        compare(response, expected[i], i, samples[i]["route"])
    return dict(maintenance=maintain, gap_ms=gap*1000, min_idle_ms=min_idle*1000, depth=depth,
                requests_per_s=len(expected)/elapsed, memory_bytes=vm.memory_bytes,
                cpu_ms=statistics.mean(r["render_cpu_ms"] + r["idle_cpu_ms"] for r in samples),
                samples=samples)


def report(result):
    rows = result["samples"]
    pauses = [r["idle_ms"] for r in rows if r["idle_gc"]]
    print(f'gap {result["gap_ms"]:g} ms, maintenance {result["maintenance"]}, '
          f'{len(rows)} matched, {result["requests_per_s"]:.1f} req/s, '
          f'{result["cpu_ms"]:.3f} ms CPU/req, {result["memory_bytes"]} bytes, '
          f'{sum(r["idle_gc"] for r in rows)} idle collections')
    if pauses:
        print(f'  maintenance p95 {p95(pauses):.3f} ms')
    for path in dict.fromkeys(r["route"] for r in rows):
        group = [r for r in rows if r["route"] == path]
        print(f'  {path} p95 {p95([r["latency_ms"] for r in group]):.3f} ms, '
              f'p95 queue {p95([r["queue_ms"] for r in group]):.3f} ms, '
              f'{sum(r["render_gc"] for r in group)} in-call collections')
        # A collection can be charged to a different route from the one
        # that produced the garbage. Compare whole calls within each route.
        for collected, label in ((False, "without GC"), (True, "with GC")):
            cpu = [r["render_cpu_ms"] for r in group if bool(r["render_gc"]) == collected]
            if cpu:
                print(f'    {len(cpu)} calls {label}, median render CPU {statistics.median(cpu):.3f} ms, '
                      f'p95 {p95(cpu):.3f} ms')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", required=True, type=Path)
    parser.add_argument("--worker", type=Path)
    parser.add_argument("--rounds", type=int, default=96)
    parser.add_argument("--depth", type=int, default=4)
    parser.add_argument("--gap-ms", type=float, default=10)
    parser.add_argument("--min-idle-ms", type=float, default=5,
                        help="minimum spare time to offer the guest (0 to test overruns)")
    parser.add_argument("--repeat", type=int, default=2)
    parser.add_argument("--routes", choices=("mixed", "rsc", "html"), default="mixed")
    parser.add_argument("--json", type=Path)
    codec_argument(parser)
    args = parser.parse_args()
    routes = {"mixed": ROUTES, "rsc": ROUTES[:1], "html": ROUTES[1:]}[args.routes]
    if min(args.rounds, args.depth, args.repeat) < 1 or args.rounds * len(routes) <= args.depth:
        parser.error("use positive counts and enough requests for multiple bursts")
    if not math.isfinite(args.gap_ms) or args.gap_ms <= 0:
        parser.error("use a finite positive burst gap")
    if not math.isfinite(args.min_idle_ms) or args.min_idle_ms < 0:
        parser.error("use a finite nonnegative minimum idle window")
    bundle = args.worker or args.dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        expected, options, linker = prepare(args.dd.resolve(), bundle.resolve(), args.rounds, work, routes, codec=args.codec)
        lib = work / "worker.so"
        run(SCRIPTW, "precompile", "--embedded", *options, "-o", lib)
        program = linker.link(lib)
        for rep in range(args.repeat):
            for gap in (0, args.gap_ms / 1000):
                for enabled in ([True, False] if rep % 2 else [False, True]):
                    with program.instantiate() as vm:
                        result = measure(vm, expected, routes, args.depth, gap, args.min_idle_ms / 1000, enabled)
                    result["codec"] = args.codec
                    results.append(result)
                    report(result)
    if args.json:
        args.json.write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()
