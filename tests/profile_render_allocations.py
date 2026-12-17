"""Attribute requested heap bytes to Wasm call stacks on checked React renders."""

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
    # Pass the size before alignment and headers to the unused test channel.
    # A single probe at entry also covers return_call and indirect calls.
    start = re.search(rf"^  \(func \(;{symbols['alloc']};\)[^\n]*(?:\n    \(local [^\n]*)?",
                      wat, re.MULTILINE).end()
    source = wasm.with_suffix(".wat")
    probe = f"\n    local.get 0 i64.extend_i32_u call {err} drop"
    wat = wat[:start] + probe + wat[start:]
    # The iterator dispatchers build results with new_record(2). Tag the
    # next allocation with the active builtin ID to distinguish producers
    # even when next was cached or called through a shared adapter.
    for name in ("builtin.iterators", "builtin.generators"):
        if symbols.get(name, -1) < 0:
            continue
        a = wat.index(f"  (func (;{symbols[name]};)")
        b = wat.index("\n  (", a + 1)
        marker = f"local.get 0 i64.extend_i32_u i64.const 32 i64.shl call {err} drop "
        body = re.sub(rf"(?m)^( +)(call {symbols['new_record']})$", rf"\g<1>{marker}\g<2>", wat[a:b])
        wat = wat[:a] + body + wat[b:]
    source.write_text(wat)
    run("wat2wasm", source, "-o", wasm)


def profile(dd, cli, work):
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    expected, options, _ = prepare(dd, worker, 4, work)
    wasm = work / "app.wasm"
    result = subprocess.run([cli, "build", "embedded", "--explain", *options, "-o", wasm],
                            check=True, stderr=subprocess.PIPE, text=True)
    symbols = next(json.loads(line)["symbols"] for line in result.stderr.splitlines()
                   if '"symbols"' in line)
    digest = hashlib.sha256(wasm.read_bytes()).hexdigest()
    instrument(wasm, symbols)
    names = {fid: name for name, fid in symbols.items() if fid >= 0}
    labels = work / "names.json"
    labels.write_text(json.dumps(names))
    rows = json.loads(run("node", FIXTURES / "profile-allocations.cjs", wasm, labels, json.dumps(ROUTES)))
    if len(rows) != len(expected):
        raise ValueError("Incomplete render sequence")
    routes = {}
    for i, (text, hits) in enumerate(rows):
        route = ROUTES[i % len(ROUTES)]
        compare(text, expected[i], i, route)
        if i >= len(rows) - len(ROUTES):
            routes[route] = dict(calls=sum(n for n, _ in hits.values()),
                                 requested=sum(b for _, b in hits.values()), stacks=hits)
    return dict(wasm=digest, columns=["calls", "requested"], routes=routes)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        data = profile(args.dd.resolve(), args.compiler, Path(tmp))
        args.json.write_text(json.dumps(data) + "\n")
