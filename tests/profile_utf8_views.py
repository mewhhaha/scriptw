"""Profile nonfatal Wasm UTF-8 input shapes separately from timed Worker runs."""

import argparse
import json
import re
import tempfile
from pathlib import Path

from bench_split_worker import build, reference_requests
from bench_worker_tiers import view_sources
from profile_worker_functions import instrument, read_counters
from test_react import FIXTURES, ROUTES, SCRIPTW, run


def instrument_inputs(path, index):
    # Use the diagnostic host's otherwise discarded stderr stream. A negative
    # i64 carries length and address mod 8. Payload bytes stay inside Wasm.
    wat = run("wasm2wat", path).decode()
    stderr = re.search(r'\(import "scriptw" "stderr" \(func \(;(\d+);\)', wat)
    if not stderr:
        raise ValueError("Missing embedded stderr import")
    start = wat.index(f"  (func (;{index};)")
    at = wat.index("\n", wat.index("(local ", start)) + 1
    end = wat.index("\n  (", at)
    probe = f"""
    local.get 1 local.set 2
    block loop
      local.get 2 i32.eqz br_if 1
      local.get 2 i32.const 1 i32.sub local.tee 2 local.get 0 i32.add i32.load8_u
      i32.const 128 i32.ge_u
      if i32.const 8 local.set 3 br 2 end
      br 0
    end end
    i64.const -1 local.get 1 i64.extend_i32_u i64.const 4 i64.shl
    local.get 0 i32.const 7 i32.and local.get 3 i32.or i64.extend_i32_u i64.or
    i64.xor call {stderr[1]} drop
    i32.const 0 local.set 3
    """
    # The first sizing pass marks malformed input by setting local 6.
    body = wat[at:end]
    if (
        body.count("local.set 6") != 1
        or "i32.const 1\n          local.set 6" not in body
    ):
        raise ValueError("Unexpected decoder layout")
    body = body.replace(
        "local.set 6", "local.set 6 global.get $bad i64.const 1 i64.add global.set $bad"
    )
    out = path.with_suffix(".wat")
    out.write_text(
        wat[:at]
        + probe
        + body
        + wat[end : wat.rindex(")")]
        + '(global $bad (export "hit_invalid") (mut i64) (i64.const 0)))\n'
    )
    run("wat2wasm", out, "-o", path)


def profile(args, work):
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [
        FIXTURES / "utf8.mjs",
        FIXTURES / "host.mjs",
        dd / "src/dd_url.js",
        dd / "src/dd_web_runtime.js",
    ]
    expected = reference_requests(work, worker, sources, args.pairs, ROUTES)
    if args.adapter == "range":
        sources[0] = FIXTURES / "utf8-range.mjs"
    if args.adapter == "view":
        sources = view_sources(work, sources)
    explain = work / "explain"
    files = build(work, "split", args.compiler.resolve(), sources, explain=explain)
    (runtime,) = (
        r
        for line in explain.read_text().splitlines()
        if (r := json.loads(line))["scope"] == "runtime"
    )
    ids = {
        key: runtime["symbols"][key]
        for key in (
            "prop_get",
            "alloc",
            "typed_length",
            "typed_index",
            "new_obj",
            "utf8_decode",
        )
    }
    dest = work / "split"
    paths = {p.stem: p for p in dest.rglob("*.wasm")}
    chunks = {int(m) for m in paths if m != "app"}
    instrument_inputs(paths["app"], ids["utf8_decode"])
    host = dest / "host.mjs"
    src = host.read_text().replace(
        "stderr: x => x >> 32n",
        "stderr: x => { if (x < 0n) shapes.push(Number(~x)); return x >> 32n; }",
    )
    # read_counters installs snapshot() immediately after each request.
    src = src.replace(
        "const status = e.scriptw_call(6);",
        "shapes = []; const status = e.scriptw_call(6);",
    )
    host.write_text("let shapes = [];\n" + src)
    instrument(paths["app"], set(ids.values()), None, [])
    rows = read_counters(
        dest, args.workerd.resolve(), chunks, expected, snapshot_fields="shapes"
    )
    counts = {name: [r.get(f"app#{idx}", 0) for r in rows] for name, idx in ids.items()}
    counts["invalid"] = [r.get("invalid", 0) for r in rows]
    shapes = [r["shapes"] for r in rows]
    if list(map(len, shapes)) != counts["utf8_decode"]:
        raise ValueError("Incomplete decoder profile")
    return {
        "files": files,
        "ids": ids,
        "counts": counts,
        "lengths": [[n >> 4 for n in row] for row in shapes],
        "offsets": [[n % 8 for n in row] for row in shapes],
        "high": [[i for i, n in enumerate(row) if n & 8] for row in shapes],
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--workerd", type=Path, required=True)
    parser.add_argument(
        "--adapter", choices=("original", "view", "range"), default="original"
    )
    parser.add_argument("--pairs", type=int, default=20)
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    if args.pairs < 1:
        parser.error("--pairs must be positive")
    with tempfile.TemporaryDirectory() as tmp:
        args.json.write_text(json.dumps(profile(args, Path(tmp))) + "\n")
