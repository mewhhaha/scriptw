"""Measure checked React Router Flight and HTML responses on two warm, serial hosts."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import statistics
import tempfile
import time

from test_react import FIXTURES, ROOT, ROUTES, SCRIPTW, codec_argument, compare, prepare, run


# Install native codecs before DD replaces the global text codecs. Return the
# serialized result as UTF-8 bytes so V8 must materialize the whole response.
NODE_DRIVER = """
import { TextEncoder, TextDecoder } from "node:util";
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", {ignoreBOM: true});
globalThis.__dd_typed = {
  utf8Encode: text => encoder.encode(text).buffer,
  utf8Decode: (buffer, offset, length) => decoder.decode(new Uint8Array(buffer, offset, length))
};
await import("./host.mjs");
await import("./dd_url.mjs");
await import("./dd_web_runtime.mjs");
const { render } = await import("./request.mjs");
const routes = JSON.parse(process.argv[2]);
const rows = [];
for (let i = 0; i < Number(process.argv[3]); ++i) {
  for (const path of routes) {
    const start = process.hrtime.bigint();
    const result = Buffer.from(await render(path));
    const elapsed = Number(process.hrtime.bigint() - start);
    rows.push([elapsed, result]);
  }
}
for (const [ns, result] of rows) print(JSON.stringify([ns, result.toString()]));
"""


def scriptw_requests(program, rounds):
    rows = []
    with program.instantiate() as app:
        for _ in range(rounds):
            for path in ROUTES:
                start = time.perf_counter_ns()
                response = app.call("render", path)
                elapsed = time.perf_counter_ns() - start
                rows.append((elapsed, response))
    return rows


def node_requests(work, rounds, routes=ROUTES):
    output = run("node", "--import", work / "reference.mjs", work / "timed.mjs",
                 json.dumps(routes), str(rounds))
    return [json.loads(row) for row in output.splitlines()]


def checked_samples(rows, expected):
    if len(rows) != len(expected):
        raise AssertionError(f"Expected {len(expected)} responses, got {len(rows)}")
    samples = {path: [] for path in ROUTES}
    for i, (ns, result) in enumerate(rows):
        path = ROUTES[i % len(ROUTES)]
        compare(result, expected[i], i, path)
        samples[path].append(ns)
    return samples


def measure(dd, worker, args, work):
    rounds = args.warmups + args.rounds
    expected, options, linker = prepare(dd, worker, rounds, work, codec=args.codec)
    (work / "timed.mjs").write_text(NODE_DRIVER)
    builds = {}
    for command, suffix in [(("build", "embedded"), ".wasm"), (("precompile", "--embedded"), ".so")]:
        samples = []
        for i in range(3):
            output = work / f"worker-{i}{suffix}"
            start = time.perf_counter_ns()
            run(SCRIPTW, *command, *options, "-o", output)
            samples.append(time.perf_counter_ns() - start)
        builds[suffix] = dict(elapsed_ns=samples, bytes=output.stat().st_size)
    program = linker.link(work / "worker-2.so")
    hosts = {"scriptw": lambda: scriptw_requests(program, rounds),
             "node": lambda: node_requests(work, rounds)}
    trials = []
    for i in range(args.repeat):
        trial = {}
        for name in (hosts if i % 2 == 0 else reversed(hosts)):
            trial[name] = checked_samples(hosts[name](), expected)
        trials.append(trial)
        print(f"Trial {i + 1} matched {len(expected)} responses per host")
    inputs = [worker, dd / "src/dd_web_runtime.js", dd / "src/dd_url.js",
              *sorted(FIXTURES.glob("*.*")), ROOT / "build/scriptw-compiler"]
    revision = run("git", "-C", ROOT, "rev-parse", "HEAD").decode().strip()
    if run("git", "-C", ROOT, "status", "--porcelain", "--", "src", "scripts", "tests"):
        revision += "-dirty"
    return dict(date=datetime.now(timezone.utc).date().isoformat(),
                revision=revision,
                node=run("node", "-p", "process.versions.node").decode().strip(),
                python=platform.python_version(), cpus=sorted(os.sched_getaffinity(0)),
                sha256={p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in inputs},
                builds=builds, codec=args.codec, warmups=args.warmups, rounds=args.rounds, trials_ns=trials)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", required=True, type=Path)
    parser.add_argument("--worker", type=Path)
    parser.add_argument("--warmups", type=int, default=32)
    parser.add_argument("--rounds", type=int, default=64)
    parser.add_argument("--repeat", type=int, default=4)
    parser.add_argument("--json", type=Path)
    codec_argument(parser)
    args = parser.parse_args()
    if args.warmups < 0 or min(args.rounds, args.repeat) < 1:
        parser.error("Use nonnegative warmups and positive rounds and repeats")
    worker = args.worker or args.dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    with tempfile.TemporaryDirectory() as tmp:
        report = measure(args.dd.resolve(), worker.resolve(), args, Path(tmp))
    if args.json:
        args.json.write_text(json.dumps(report, indent=2) + "\n")
    for path in ROUTES:
        for name in ("scriptw", "node"):
            times = sorted(ns / 1e6 for trial in report["trials_ns"]
                           for ns in trial[name][path][args.warmups:])
            print(f"{name} {path} median {statistics.median(times):.3f} ms, "
                  f"p95 {times[math.ceil(0.95 * len(times)) - 1]:.3f} ms")
    for suffix, build in report["builds"].items():
        print(f"{suffix} {build['bytes']} bytes, median build "
              f"{statistics.median(build['elapsed_ns']) / 1e6:.3f} ms")


if __name__ == "__main__":
    main()
