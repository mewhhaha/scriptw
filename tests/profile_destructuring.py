"""Count Wasm calls and cached property fallback paths during destructuring."""

import argparse
import json
from pathlib import Path
import re
import subprocess
import tempfile

from bench_destructuring import programs
from bench_peers import NODE
from profile_allocations import HOST
from wasm_effects import compile_graph


def profile(cli, source, work):
    js = work / "app.js"
    js.write_text(source)
    wasm = js.with_suffix(".wasm")
    symbols = compile_graph(cli, "wasi", js, wasm).symbols
    wat = subprocess.check_output(["wasm2wat", wasm], text=True)
    counters = ("alloc", "gc_collect", "cached_get", "iter_guard", "iter_step", "call")
    # Count these calls only inside cached_get. One read can try more
    # than one path, so their sum is not a count of distinct misses.
    misses = ("prop_find_own", "record_slot", "prop_get")
    targets = {symbols[k]: k for k in counters if symbols.get(k, -1) >= 0}
    lookups = {symbols[k]: k for k in misses if symbols.get(k, -1) >= 0}
    lines = []
    caller = None
    for line in wat.splitlines():
        if match := re.match(r"  \(func \(;(\d+);\)", line):
            caller = int(match[1])
        if match := re.match(r" +(?:return_)?call (\d+)", line):
            fid = int(match[1])
            key = targets.get(fid)
            if caller == symbols["cached_get"] and fid in lookups:
                key = lookups[fid]
            if key:
                lines.append(f"    global.get ${key} i32.const 1 i32.add global.set ${key}")
        if line.startswith('  (export "memory"'):
            for key in (*counters, *misses):
                lines.append(f'  (global ${key} (export "{key}") (mut i32) (i32.const 0))')
        lines.append(line)
    path = js.with_suffix(".wat")
    path.write_text("\n".join(lines))
    subprocess.run(["wat2wasm", path, "-o", wasm], check=True)
    run = subprocess.run(["node", "--no-warnings", "-e", HOST, wasm], capture_output=True, check=True)
    if run.stdout != subprocess.check_output(["node", "-e", NODE + source]):
        raise ValueError("portable result mismatch")
    stats = json.loads(run.stderr)
    return {key: stats[key] for key in (*counters, *misses)}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=Path("build/bin/scriptw"))
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        results = {k: profile(args.compiler, src, Path(work)) for k, src in programs()}
    args.json.write_text(json.dumps(results, indent=2) + "\n")
