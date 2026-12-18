"""Attribute requested heap bytes to Wasm call stacks on checked React renders."""

import argparse
import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path

from profile_worker_functions import function_names
from test_react import FIXTURES, ROUTES, SCRIPTW, compare, prepare, run


def async_probes(wat, symbols, err):
    # Negative stderr markers are separate from allocator sizes and
    # iterator producer IDs. The queue head advances once per job.
    start = wat.index(f"  (func (;{symbols['promise_drain']};)")
    end = wat.index("\n  (", start + 1)
    drain = wat[start:end]
    head = "local.tee 10\n"
    # Match the internal resume call by its generator receiver and
    # one-argument ABI, independent of the builtin's numeric ID.
    resumes = re.findall(
        rf"i32.const \d+\n +local.get 12\n +local.get 6\n +i32.const 1\n +i64.const -?\d+\n +call {symbols['call_builtin']}\b",
        drain,
    )
    if drain.count(head) != 1 or len(resumes) != 1:
        raise ValueError("Unexpected microtask dispatch")
    (resume,) = resumes
    drain = drain.replace(head, f"{head}    i64.const -1 call {err} drop\n")
    # Generator -> frame -> callee -> table slot. Scriptw assigns a
    # table slot to each JS function in IR order.
    drain = drain.replace(
        resume,
        f"""
        i64.const -2 local.get 12 i32.wrap_i64 i32.load offset=28
        i32.load offset=4 i32.load offset=24 i64.extend_i32_u i64.sub call {err} drop
        {resume}""",
    )
    wat = wat[:start] + drain + wat[end:]
    js = {index for name, index in symbols.items() if name.startswith("js.")}

    def frames(match):
        body = match[0]
        if int(match[1]) not in js or "local.set 10" not in body:
            return body
        alloc = rf"(?m)^( +)(call {symbols['alloc']}\n +local.set 9\n +local.get 9\n +local.get 4\n)"
        return re.sub(alloc, rf"\g<1>i64.const -4294967296 call {err} drop \g<2>", body)

    return re.sub(r"^  \(func \(;(\d+);\).*?(?=\n  \(\S|\Z)", frames, wat, flags=re.MULTILINE | re.DOTALL)


def instrument(wasm, symbols, jobs=False):
    wat = run("wasm2wat", wasm).decode()
    err = int(re.search(r'\(import "scriptw" "stderr" \(func \(;(\d+);\)', wat)[1])
    # Pass the size before alignment and headers to the unused test channel.
    # A single probe at entry also covers return_call and indirect calls.
    start = re.search(
        rf"^  \(func \(;{symbols['alloc']};\)[^\n]*(?:\n    \(local [^\n]*)?", wat, re.MULTILINE
    ).end()
    source = wasm.with_suffix(".wat")
    probe = f"\n    local.get 0 i64.extend_i32_u call {err} drop"
    wat = wat[:start] + probe + wat[start:]
    if jobs:
        wat = async_probes(wat, symbols, err)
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


def profile(dd, cli, work, jobs=False):
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    expected, options, _ = prepare(dd, worker, 4, work)
    wasm = work / "app.wasm"
    result = subprocess.run(
        [cli, "build", "embedded", "--explain", *options, "-o", wasm],
        check=True,
        stderr=subprocess.PIPE,
        text=True,
    )
    symbols = next(json.loads(line)["symbols"] for line in result.stderr.splitlines() if '"symbols"' in line)
    digest = hashlib.sha256(wasm.read_bytes()).hexdigest()
    instrument(wasm, symbols, jobs)
    if jobs:
        preloads = [options[i + 1] for i, opt in enumerate(options) if opt == "--preload"]
        functions = function_names(cli, preloads, options[-1], symbols)
    names = {fid: name for name, fid in symbols.items() if fid >= 0}
    labels = work / "names.json"
    labels.write_text(json.dumps(names))
    rows = json.loads(run("node", FIXTURES / "profile-allocations.cjs", wasm, labels, json.dumps(ROUTES)))
    if len(rows) != len(expected):
        raise ValueError("Incomplete render sequence")
    routes = {}
    for i, (text, hits, counts) in enumerate(rows):
        route = ROUTES[i % len(ROUTES)]
        compare(text, expected[i], i, route)
        if i >= len(rows) - len(ROUTES):
            routes[route] = {
                "calls": sum(n for n, _ in hits.values()),
                "requested": sum(b for _, b in hits.values()),
                "stacks": hits,
            }
            if jobs:
                used = {int(key.split(".")[1]) for key in counts if key.startswith("js.")}
                used.update(int(n) for key in hits for n in re.findall(r"js(?:_fast)?\.(\d+)", key))
                if not counts.get("jobs") or not any(key.startswith("frame ") for key in hits):
                    raise ValueError("Missing job or frame samples")
                routes[route].update(dispatch=counts, functions={k: functions[k] for k in sorted(used)})
    return {"wasm": digest, "columns": ["calls", "requested"], "routes": routes}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--json", type=Path, required=True)
    parser.add_argument(
        "--jobs", action="store_true", help="Count generator frames and dispatched promise jobs"
    )
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        data = profile(args.dd.resolve(), args.compiler, Path(tmp), args.jobs)
        args.json.write_text(json.dumps(data) + "\n")
