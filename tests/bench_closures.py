"""Time strict closure creation and use inside native and Node WASI programs."""
import argparse
import json
from pathlib import Path
import statistics
import subprocess
import tempfile

from test_gc_loops import SCRIPTW, WASI

REFLECTION = """\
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
"""

DIRECT = """\
"use strict";
function apply(seed, step) {
    function add(x) { return x + seed + step; }
    function sub(x) { return x - seed - step; }
    function advance() { seed += step; }
    function combine(x) { return add(x) + sub(x); }
    advance();
    return combine(1) + add(2);
}
function run(count) {
    let sum = 0;
    for (let i = 0; i < count; ++i) sum += apply(i, 2);
    return sum;
}
"""

VALUES = """\
"use strict";
function make(seed, step) {
    let count = 0;
    return function () { return seed + (++count) * step; };
}
function run(count) {
    let sum = 0, last;
    for (let i = 0; i < count; ++i) {
        const next = make(i, 2);
        sum += next() + next();
        last = next;
    }
    return sum + last();
}
"""

TIMER = """\
print(run(10000));
const start = Date.now();
const result = run(250000);
print(Date.now() - start);
print(result);
"""


def measure(command, cpu=False):
    if cpu:
        import resource
        before = resource.getrusage(resource.RUSAGE_CHILDREN)
    run = subprocess.run(command, capture_output=True, check=True, timeout=60)
    warm, elapsed, result = map(int, run.stdout.split())
    if cpu:
        after = resource.getrusage(resource.RUSAGE_CHILDREN)
        elapsed = (after.ru_utime - before.ru_utime + after.ru_stime - before.ru_stime) * 1000
    return (warm, result), elapsed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous", required=True, type=Path)
    parser.add_argument("--intermediate", type=Path)
    cases = parser.add_mutually_exclusive_group()
    cases.add_argument("--direct", action="store_true", help="Exercise nested call-only declarations")
    cases.add_argument("--values", action="store_true", help="Capture stable parameters and a mutable counter")
    parser.add_argument("--cpu", action="store_true", help="Measure whole-process CPU time including startup on Unix")
    parser.add_argument("--trials", default=24, type=int)
    parser.add_argument("--json", required=True, type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        src = Path(tmp) / "micro.js"
        program = DIRECT if args.direct else VALUES if args.values else REFLECTION
        src.write_text(program + TIMER)
        expected, _ = measure(["node", "-e", "globalThis.print=console.log; require(process.argv[1])", src])
        commands = {"native": {}, "node": {}}
        compilers = {"base": args.previous}
        if args.intermediate:
            compilers["intermediate"] = args.intermediate
        compilers["current"] = SCRIPTW
        for name, compiler in compilers.items():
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
                order = list(builds)
                shift = i % len(order)
                order = order[shift:] + order[:shift]
                if len(order) == 3 and i % 2:
                    order.reverse()
                for name in order:
                    actual, elapsed = measure(builds[name], args.cpu)
                    if actual != expected:
                        raise AssertionError((host, name, actual, expected))
                    trial[name] = elapsed
                trials.append(trial)
            samples[host] = trials
            print(host, {k: statistics.median(t[k] for t in trials) for k in builds}, "ms")
        args.json.write_text(json.dumps(samples) + "\n")


if __name__ == "__main__":
    main()
