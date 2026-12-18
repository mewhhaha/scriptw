"""Benchmark a production React Router Worker over loopback HTTP in local workerd."""
import argparse
import hashlib
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import random
import shutil
import socket
import statistics
import subprocess
import tempfile
import time

from bench_react import NODE_DRIVER, node_requests
from test_react import FIXTURES, ROOT, ROUTES, SCRIPTW, compare, run


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def build(work, name, compiler, sources, *, explain=None):
    dest = work / name
    dest.mkdir()
    split = name in ("split", "previous", "intermediate", "control", "deferred")
    flags = ["--split"] if split else []
    for source in sources:
        flags.extend(["--preload", source])
    output = dest / "app.wasm"
    command = [compiler, "build", "embedded", *flags, work / "lazy.mjs", "-o", output]
    if explain is None:
        run(*command)
    else:
        with explain.open("wb") as stream:
            subprocess.run([*command, "--explain"], stderr=stream, timeout=120, check=True)
    chunks = sorted((dest / "app.wasm.chunks").glob("*.wasm"))
    if bool(chunks) != split:
        raise ValueError(f"Unexpected chunks for {name}")
    imports = [f'import c{f.stem} from "./{f.name}";' for f in chunks]
    pairs = [f'[{f.stem}, c{f.stem}]' for f in chunks]
    (dest / "chunks.mjs").write_text("\n".join(imports + [
        'export default new Map([' + ','.join(pairs) + ']);']))
    shutil.copyfile(FIXTURES / "workerd.mjs", dest / "host.mjs")
    modules = ['(name = "host.mjs", esModule = embed "host.mjs")',
               '(name = "chunks.mjs", esModule = embed "chunks.mjs")']
    for f in [output, *chunks]:
        modules.append(f'(name = "{f.name}", wasm = embed "{f.relative_to(dest)}")')
    (dest / "config.capnp").write_text(f"""
using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [(name = "app", worker = (compatibilityDate = "2026-12-01",
    modules = [{','.join(modules)}]))],
  sockets = [(name = "http", http = (), service = "app")]
);
""")
    return {f.name: dict(bytes=f.stat().st_size, sha256=sha(f)) for f in [output, *chunks]}


def reference_requests(work, worker, sources, rounds, routes):
    for src in [worker, *sources, FIXTURES / "request.mjs", FIXTURES / "lazy.mjs"]:
        shutil.copyfile(src, work / (src.stem + ".mjs"))
    (work / "reference.mjs").write_text("delete globalThis.crypto; globalThis.print = console.log;")
    (work / "timed.mjs").write_text(NODE_DRIVER)
    expected = [v for _, v in node_requests(work, rounds, routes)]
    if len(expected) != len(routes) * rounds:
        raise AssertionError("Incomplete Node reference")
    return expected


def trial(workerd, dest, chunks, expected, health, routes, html_chunk=None, *,
          config="config.capnp", threads=False, stdout=subprocess.DEVNULL, stderr=None):
    return list(response_steps(workerd, dest, chunks, expected, health, routes, html_chunk,
                               config=config, threads=threads, stdout=stdout, stderr=stderr))


def response_steps(workerd, dest, chunks, expected, health, routes, html_chunk=None, *,
                   config="config.capnp", threads=False, stdout=subprocess.DEVNULL, stderr=None,
                   interleave=False, observe=None, line_buffered=False, perfetto=None):
    """Yield one clock sample per response. Exhaust to validate, close on error."""
    # Queue the first request on an inherited socket, without polling readiness.
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        sock.listen()
        conn = HTTPConnection(*sock.getsockname(), timeout=45)
        fd = sock.fileno()
        start = time.perf_counter_ns()
        command = [workerd, "serve", config, "-S", f"http={fd}"]
        if perfetto is not None:
            command.append(f"--perfetto-trace={perfetto}")
        if line_buffered:
            command = ["stdbuf", "-oL", *command]
        proc = subprocess.Popen(command,
                                cwd=dest, pass_fds=(fd,), stdout=stdout, stderr=stderr)
    try:
        # Linux process CPU clock includes V8's background compiler threads.
        clock = ((~proc.pid) << 3) | 2
        cpu = main = 0
        if threads:
            # Linux per-task run time in ns. Process CPU also includes exited threads.
            sched = Path(f"/proc/{proc.pid}/task/{proc.pid}/schedstat")
        responses = []
        # Consecutive deltas sum to launch through the last response, including
        # background CPU between requests. Validate outside the timed sequence.
        for i in range(-int(health), len(expected)):
            route = "/healthz" if i < 0 else routes[i % len(routes)]
            if interleave and i > 0:
                # Exclude time waiting for the other processes from wall
                # latency. Process CPU still includes background compilation.
                start = time.perf_counter_ns()
            conn.request("GET", route)
            response = conn.getresponse()
            body = response.read()
            end = time.perf_counter_ns()
            used = time.clock_gettime_ns(clock)
            row = [end - start, used - cpu]
            if threads:
                current = int(sched.read_text().split()[0])
                if current <= 0 or current < main:
                    raise RuntimeError("Missing or invalid main-thread runtime in /proc")
                row.append(current - main)
                main = current
            start, cpu = end, used
            responses.append((i, route, response, body))
            if observe is not None:
                row.extend(observe(response))
            yield row
    finally:
        conn.close()
        proc.terminate()
        proc.wait(timeout=15)

    required = set()
    for i, route, response, body in responses:
        if i >= 0:
            # Once HTML has been served its chunk stays installed.
            required.update(chunks - {html_chunk} if route.endswith(".rsc") else chunks)
        loaded = json.loads(response.getheader("x-chunks", "null"))
        if response.status != 200 or loaded is None or sorted(loaded) != sorted(required):
            raise AssertionError((route, response.status, loaded, required, body[:200]))
        if i < 0:
            if body != b"ok":
                raise AssertionError(body)
        else:
            result = [response.status, response.getheader("content-type"),
                      response.getheader("x-memory-count"), body.decode()]
            compare(json.dumps(result, ensure_ascii=False, separators=(",", ":")), expected[i], i, route)


def summarize(report):
    rng = random.Random(42)
    control = "previous" if "previous" in report["builds"] else "bundled"
    routes = report.get("routes", ROUTES)
    worker_comparison = "candidate-worker.js" in report["inputs"]
    comparisons = []
    if "intermediate" in report["builds"]:
        comparisons = [("intermediate", control), ("split", control),
                       ("split", "intermediate"), ("split", "bundled")]
    elif "deferred" in report["builds"]:
        comparisons = [("deferred", control), ("split", control), ("split", "deferred")]
    elif worker_comparison:
        comparisons = [("split", control)]
    for scenario, trials in report["samples"].items():
        offset = int(scenario == "health")
        phases = [("launch", slice(0, 1), statistics.median)]
        start = offset + len(routes) * report["warmups"]
        for i, route in enumerate(routes):
            name = "RSC" if route.endswith(".rsc") else "HTML"
            if offset + i:
                phases.append((f"first {name}", slice(offset + i, offset + i + 1), statistics.median))
            label = "later" if "deferred" in report["builds"] else "warm"
            phases.append((f"{label} {name}", slice(start + i, None, len(routes)), statistics.median))
        if worker_comparison and len(routes) > 1:
            phases.append(("launch through both", slice(0, offset + len(routes)), sum))
        if worker_comparison:
            phases.append(("launch through last response", slice(None), sum))
        for phase, selection, aggregate in phases:
            for idx, metric in enumerate(["wall", "cpu"]):
                times = {key: [aggregate(r[idx] for r in t[key][selection])/1e6
                               for t in trials] for key in report["builds"]}

                def ratio(ids):
                    def med(key):
                        return statistics.median(times[key][i] for i in ids)
                    return med("split") / med(control)

                n = len(trials)
                boot = sorted(ratio(rng.choices(range(n), k=n)) for _ in range(2000))
                print(scenario, phase, metric, *(f"{k}={statistics.median(v):.3f}" for k, v in times.items()),
                      f"split/{control}={ratio(range(n)):.3f} [{boot[50]:.3f}, {boot[1949]:.3f}]")
                # Check sensitivity to changes in host load across trials.
                for candidate, reference in comparisons:
                    pairs = [x / y for x, y in zip(times[candidate], times[reference])]
                    sampler = random.Random(42)
                    bounds = sorted(statistics.median(sampler.choices(pairs, k=n)) for _ in range(5000))
                    print(f"  paired {candidate}/{reference}={statistics.median(pairs):.3f} "
                          f"[{bounds[125]:.3f}, {bounds[4874]:.3f}]")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--workerd", type=Path, required=True)
    reference = parser.add_mutually_exclusive_group(required=True)
    reference.add_argument("--published", type=Path, help="Released compiler for a bundled reference")
    reference.add_argument("--previous-split", type=Path, help="Earlier compiler for a split reference")
    reference.add_argument("--candidate-worker", type=Path,
                           help="Compare two Workers using the same split compiler and original Node reference")
    parser.add_argument("--deferred-worker", type=Path,
                        help="Include the deferred SSR Worker in a three-way comparison with --html-chunk")
    parser.add_argument("--html-chunk", action="store_true",
                        help="Include the candidate's sibling html.mjs and require lazy HTML installation")
    parser.add_argument("--routes", nargs="+", choices=("flight", "html"), default=["flight", "html"],
                        help="Request order per round, e.g. --routes flight for Flight only")
    parser.add_argument("--intermediate-split", type=Path, help="Additional split compiler for an ablation")
    parser.add_argument("--json", type=Path, required=True)
    parser.add_argument("--keep-builds", type=Path, help="Copy each Worker build for separate profiling")
    parser.add_argument("--trials", type=int, default=18)
    starts = parser.add_mutually_exclusive_group()
    starts.add_argument("--direct-only", action="store_true", help="Skip health-first starts")
    starts.add_argument("--health-only", action="store_true", help="Start each process with a health check")
    parser.add_argument("--warmups", type=int, default=3)
    parser.add_argument("--rounds", type=int, default=6)
    args = parser.parse_args()
    if min(args.trials, args.warmups, args.rounds) < 1:
        parser.error("trials, warmups and rounds must be positive")
    if len(set(args.routes)) != len(args.routes):
        parser.error("Specify each route once per round")
    routes = [ROUTES[0 if name == "flight" else 1] for name in args.routes]
    if args.candidate_worker and args.intermediate_split:
        parser.error("A Worker comparison uses only the current compiler")
    if args.html_chunk and not args.candidate_worker:
        parser.error("--html-chunk requires --candidate-worker")
    if args.deferred_worker and not args.html_chunk:
        parser.error("--deferred-worker requires --html-chunk and --candidate-worker")
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [FIXTURES / "utf8.mjs", FIXTURES / "host.mjs", dd / "src/dd_url.js",
               dd / "src/dd_web_runtime.js"]
    workerd = args.workerd.resolve()
    if args.candidate_worker:
        compilers = dict(previous=SCRIPTW)
        if args.deferred_worker:
            compilers["deferred"] = SCRIPTW
        compilers["split"] = SCRIPTW
    else:
        compilers = (dict(previous=args.previous_split.resolve()) if args.previous_split
                     else dict(published=args.published.resolve()))
        if args.intermediate_split:
            compilers["intermediate"] = args.intermediate_split.resolve()
        compilers.update(bundled=SCRIPTW, split=SCRIPTW)
    # A release archive can be unpacked inside an unrelated checkout.
    revision = None
    if (ROOT / ".git").exists():
        revision = run("git", "-C", ROOT, "rev-parse", "HEAD").decode().strip()
    report = dict(revision=revision, routes=routes,
                  node=run("node", "-v").decode().strip(),
                  workerd=run(workerd, "--version").decode().strip(),
                  cpus=sorted(os.sched_getaffinity(0)), warmups=args.warmups, rounds=args.rounds,
                  inputs={s.name: sha(s) for s in [worker, *sources, FIXTURES / "request.mjs",
                                                  FIXTURES / "lazy.mjs", FIXTURES / "workerd.mjs"]},
                  builds={}, samples={})
    if not args.direct_only:
        report["samples"]["health"] = []
    if not args.health_only:
        report["samples"]["direct"] = []
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        expected = reference_requests(work, worker, sources, args.warmups + args.rounds, routes)
        chunks = {}
        for key, compiler in compilers.items():
            if key == "deferred":
                shutil.copyfile(args.deferred_worker, work / "worker.mjs")
                report["inputs"]["deferred-worker.js"] = sha(work / "worker.mjs")
            if key == "split" and args.candidate_worker:
                shutil.copyfile(args.candidate_worker, work / "worker.mjs")
                report["inputs"]["candidate-worker.js"] = sha(work / "worker.mjs")
                if args.html_chunk:
                    shutil.copyfile(args.candidate_worker.with_name("html.mjs"), work / "html.mjs")
                    report["inputs"]["html.mjs"] = sha(work / "html.mjs")
            report["builds"][key] = build(work, key, compiler, sources)
            files = sorted((work / key / "app.wasm.chunks").glob("*.wasm"))
            chunks[key] = {int(f.stem) for f in files}
            if key == "split" and args.html_chunk:
                # Each chunk carries its module source for Function.prototype.toString.
                # Identify the renderer independently of the compiler's unit numbering.
                source = (work / "html.mjs").read_bytes()
                matches = [int(f.stem) for f in files if source in f.read_bytes()]
                if not source or len(matches) != 1 or len(chunks[key]) != len(chunks["previous"]) + 1:
                    raise AssertionError(f"Expected a separate HTML chunk, got {matches} in {chunks}")
                report["html_chunk"] = matches[0]
            if args.keep_builds:
                shutil.copytree(work / key, args.keep_builds / key)
        for i in range(args.trials):
            keys = list(compilers)
            shift = i % len(keys)
            keys = keys[shift:] + keys[:shift]
            # With four builds, reversing alternate rotations would put
            # each build in only two positions. Reverse after a full cycle.
            if (i if len(keys) % 2 else i // len(keys)) % 2:
                keys.reverse()
            scenarios = list(report["samples"])
            for scenario in (scenarios if i % 2 else reversed(scenarios)):
                report["samples"][scenario].append({
                    k: trial(workerd, work / k, chunks[k], expected, scenario == "health",
                             routes, report.get("html_chunk") if k == "split" else None)
                    for k in keys})
            args.json.write_text(json.dumps(report) + "\n")
            print("Completed", i + 1, flush=True)
    summarize(report)


if __name__ == "__main__":
    main()
