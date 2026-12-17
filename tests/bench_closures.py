"""Time strict closure creation and use inside native and Node WASI programs."""
import argparse
import json
from pathlib import Path
import statistics
import subprocess
import tempfile

from test_gc_loops import SCRIPTW, WASI

PROGRAM = """\
"use strict";
function run(count) {
    let sum = 0, last;
    for (let i = 0; i < count; ++i) {
        const seed = i;
        const read = function (n) { return seed + n; };
        if (read.prototype.constructor !== read) throw Error("constructor");
        sum += read(1) + read.name.length + read.length;
        last = read;
    }
    return sum + last(2);
}
print(run(10000));
const start = Date.now();
const result = run(250000);
print(Date.now() - start);
print(result);
"""


def measure(command):
    run = subprocess.run(command, capture_output=True, check=True, timeout=60)
    warm, elapsed, result = map(int, run.stdout.split())
    return (warm, result), elapsed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous", required=True, type=Path)
    parser.add_argument("--trials", default=24, type=int)
    parser.add_argument("--json", required=True, type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        src = Path(tmp) / "micro.js"
        src.write_text(PROGRAM)
        expected, _ = measure(["node", "-e", "globalThis.print=console.log; require(process.argv[1])", src])
        commands = {"native": {}, "node": {}}
        for name, compiler in [("base", args.previous), ("current", SCRIPTW)]:
            exe = Path(tmp) / name
            wasm = exe.with_suffix(".wasm")
            subprocess.run([compiler, "precompile", src, "-o", exe], check=True)
            subprocess.run([compiler, "build", "wasi", src, "-o", wasm], check=True)
            commands["native"][name] = [exe]
            commands["node"][name] = ["node", "--no-warnings", "-e", WASI, wasm]
        samples = {}
        for host, builds in commands.items():
            trials = []
            for i in range(args.trials):
                trial = {}
                for name in (reversed(builds) if i % 2 else builds):
                    actual, elapsed = measure(builds[name])
                    if actual != expected:
                        raise AssertionError((host, name, actual, expected))
                    trial[name] = elapsed
                trials.append(trial)
            samples[host] = trials
            print(host, {k: statistics.median(t[k] for t in trials) for k in builds}, "ms")
        args.json.write_text(json.dumps(samples) + "\n")


if __name__ == "__main__":
    main()
