"""Measure embedded collector phases on checked alternating RSC responses."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

from test_react import FIXTURES, ROUTES, SCRIPTW, compare, prepare, run


def instrument(wasm, symbols):
    wat = run("wasm2wat", wasm).decode()
    err = int(re.search(r'\(import "scriptw" "stderr" \(func \(;(\d+);\)', wat)[1])
    start = wat.index(f"  (func (;{symbols['gc_collect']};)")
    end = wat.index("\n  (", start)
    body = wat[start:end]
    # The collector uses local 5 for the live end and 11 for the sweep base.
    index = re.search(r"^    global.get (\d+)\n    local.tee 3\n    global.set (\d+)", body, re.M)
    heap, ceiling = index.groups()
    trace = re.search(r"^    global.get (\d+)\n    if ", body[index.end():], re.M)
    base = re.search(r"^    local.get 3\n    global.get (\d+)\n    i32.sub", body, re.M)[1]
    sweep = re.search(r"^    i32.const \d+\n    i32.const 0\n    i32.const \d+\n    memory.fill\n    local.get 11", body, re.M)
    finish = re.search(r"^    i32.const 0\n    global.set \d+\n    block \(result i64", body[sweep.start():], re.M)
    sites = [
        (index.start(), f"global.get {heap} global.get {base} i32.sub"),
        (index.end() + trace.start(), f"global.get {ceiling}"),
        (sweep.start(), "local.get 5 local.get 11 i32.sub"),
        (sweep.start() + finish.start(), "local.get 5"),
    ]
    for i, (pos, value) in reversed(list(enumerate(sites, 1))):
        code = f"    {value} i64.extend_i32_u i64.const {i << 32} i64.or call {err} drop\n"
        body = body[:pos] + code + body[pos:]
    wat = wat[:start] + body + wat[end:]
    if symbols.get("gc_slice", -1) >= 0:
        # Distinguish the first slice within a collection from later
        # slices at reserve and forced drains before the next trace.
        start = wat.index(f"  (func (;{symbols['gc_slice']};)")
        end = wat.index("\n  (", start)
        body = wat[start:end]
        cursor = re.search(r"global.set (\d+)\)$", body)[1]
        entry = body.index("\n", body.index("(local "))
        exit_pos = body.rindex("    local.get 0\n    i32.const 0\n    local.get 0")
        before = f"\n    local.get 0 i64.extend_i32_u i64.const {5 << 32} i64.or call {err} drop"
        after = (f"    local.get 0 global.get {cursor} i32.sub i64.extend_i32_u "
                 f"i64.const {6 << 32} i64.or call {err} drop\n")
        wat = wat[:start] + body[:entry] + before + body[entry:exit_pos] + after + body[exit_pos:] + wat[end:]
    source = wasm.with_suffix(".wat")
    source.write_text(wat)
    run("wat2wasm", source, "-o", wasm)


def profile(args, work, probe=instrument):
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    expected, options, _ = prepare(dd, worker, args.pairs, work)
    wasm = work / "app.wasm"
    result = subprocess.run([args.compiler, "build", "embedded", "--explain", *options, "-o", wasm],
                            check=True, stderr=subprocess.PIPE, text=True)
    symbols = next(json.loads(line)["symbols"] for line in result.stderr.splitlines() if '"symbols"' in line)
    digest = hashlib.sha256(wasm.read_bytes()).hexdigest()
    counters = probe(wasm, symbols) or []
    output = run("node", FIXTURES / "profile-gc-slices.cjs", wasm, json.dumps(ROUTES), str(args.pairs),
                 json.dumps(counters))
    rows = []
    queued = []
    for i, (line, reference) in enumerate(zip(output.splitlines(), expected, strict=True)):
        response, count, size, events, *extra = json.loads(line)
        compare(response, reference, i, ROUTES[i % len(ROUTES)])
        if counters:
            if len(events) != len(counters):
                raise ValueError(f"Incomplete counters on render {i}")
            if "shaded" in counters:
                addresses = extra[0] if extra else []
                if len(addresses) != events[counters.index("shaded")]:
                    raise ValueError(f"Incomplete barrier trace on render {i}")
                queued.append(addresses)
            rows.append([count, size, *events])
            continue
        # A resumed slice can precede a collection. The initial slice
        # sits between sweep start and end, including on the last job.
        ids = "".join(str(e[0]) for e in events)
        if ids.count("1") != count or not re.fullmatch(r"(?:56|123(?:56)?4)*", ids):
            raise ValueError(f"Incomplete collection on render {i}")
        rows.append([count, size, events])
    if counters:
        data = dict(wasm=digest, routes=ROUTES, columns=["collections", "linear_bytes", *counters], rows=rows)
        if queued:
            data["queued_blocks"] = queued
        return data
    return dict(wasm=digest, routes=ROUTES, columns=["collections", "linear_bytes", "events"],
                events=["phase", "bytes", "elapsed_ns"], phases=["index", "trace", "sweep", "end", "slice_budget", "slice_bytes"],
                rows=rows)


def main(description, probe):
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--pairs", type=int, default=280)
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    if args.pairs < 1:
        parser.error("Use a positive pair count")
    with tempfile.TemporaryDirectory() as tmp:
        args.json.write_text(json.dumps(profile(args, Path(tmp), probe)) + "\n")


if __name__ == "__main__":
    main(__doc__, instrument)
