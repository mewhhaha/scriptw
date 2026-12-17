"""Measure the live heap and allocation sizes in temporary split React Worker modules."""

import argparse
import json
import re
import tempfile
from pathlib import Path

from bench_split_worker import build, reference_requests
from profile_render import labels
from profile_worker_functions import body_sizes, function_names, read_counters
from test_react import FIXTURES, ROUTES, SCRIPTW, run

# Stop immediately before sweep, while the mark words are still intact.
# The host reads the heap synchronously and records region bounds and counts.
HOOK = r"""
let stats;
function record(x) {
  if (!stats) return 0n;
  const type = Number(x >> 32n), n = Number(x & 0xffffffffn);
  if (type >= 1 && type <= 3) {
    if (type === 2 && n >= 4096) {
      // Only capture stacks for large array growth. Ignore host frames.
      const frames = Array.from(new Error().stack.matchAll(/\/(\w+)\.wasm:wasm-function\[(\d+)\]/g),
                                m => m[1]+"#"+m[2]);
      stats.growth.push([n, frames]);
    }
    const sizes = stats.sizes[type-1];
    sizes[n] = (sizes[n] || 0) + 1;
  } else if (type === 4) {
    stats.collections.push({base:n});
  } else {
    const c = stats.collections.at(-1);
    if (type === 5) c.end = n;
    if (type === 6) c.floor = n;
    if (type === 7) {
      c.liveEnd = n;
      c.blocks = c.marked = c.liveBytes = c.swept = c.freeBytes = 0;
      const words = new Uint32Array(e.memory.buffer);
      let p = c.base, boundary = p;
      c.entries = c.provisional = c.multi = 0;
      while (p < c.end) {
        const word = words[p/4], size = word & ~7;
        if (!size || p + size > c.end) throw new Error("Invalid GC block");
        // Independently check every region, including interior pointers
        // into blocks larger than one region. The index lives at heap end.
        let count = 0;
        while (boundary < p + size) {
          if (words[c.end/4+c.entries] !== p) throw new Error("Incorrect GC index");
          c.entries++;
          count++;
          boundary += 256;
        }
        if (!count) c.provisional++;
        if (count > 1) c.multi++;
        c.blocks++;
        if (p < n) c.swept++;
        if ((word & 7) === 4) c.freeBytes += size;
        if (words[p/4+1]) { c.marked++; c.liveBytes += size; }
        p += size;
      }
    }
  }
  return 0n;
}
"""


def instrument(path, symbols):
    wat = run("wasm2wat", path).decode()
    err = int(re.search(r'\(import "scriptw" "stderr" \(func \(;(\d+);\)', wat)[1])

    def probe(kind, op):
        return f"{op} i64.extend_i32_u i64.const {kind << 32} i64.or call {err} drop "

    for kind, name in enumerate(("prop_append", "arr_set", "new_arr", "gc_collect"), 1):
        a = wat.index(f"  (func (;{symbols[name]};)")
        z = wat.index("\n  (", a)
        body = wat[a:z]
        if name != "gc_collect":
            # Preserve the allocator's size operand across the host callback.
            target = rf"\bcall {symbols['alloc']}\b"
            prefix = (
                "global.set $size "
                + probe(kind, "global.get $size")
                + "global.get $size "
            )
            body, n = re.subn(target, lambda m, prefix=prefix: prefix + m[0], body)
            if not n:
                raise ValueError(f"No allocations in {name}")
        else:
            # Infer global indices from the actual dispatch and index setup.
            heap = int(re.search(r"i32.const (\d+)\s+global.set \d+\s+else", body)[1])
            floor = re.search(
                r"global.get (\d+)\s+i32.const 0\s+i32.ne\s+global.set", body
            )[1]
            end = re.search(
                r"global.get (\d+)\s+global.get \d+\s+local.tee 11\s+i32.sub", body
            )[1]
            target = "    local.get 11\n    local.set 0"
            if body.count(target) != 1:
                raise ValueError("Unexpected GC sweep")
            prefix = (
                probe(4, "local.get 11")
                + probe(5, f"global.get {end}")
                + probe(6, f"global.get {floor}")
                + probe(7, "local.get 5")
            )
            body = body.replace(target, prefix + target)
        wat = wat[:a] + body + wat[z:]
    out = path.with_suffix(".wat")
    out.write_text(wat[: wat.rindex(")")] + "(global $size (mut i32) (i32.const 0)))\n")
    run("wat2wasm", out, "-o", path)
    return heap


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--workerd", type=Path, required=True)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--json", type=Path, required=True)
    parser.add_argument("--pairs", type=int, default=160)
    args = parser.parse_args()
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [
        FIXTURES / "utf8.mjs",
        FIXTURES / "host.mjs",
        dd / "src/dd_url.js",
        dd / "src/dd_web_runtime.js",
    ]
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        expected = reference_requests(work, worker, sources, args.pairs, ROUTES)
        explain = work / "explain"
        files = build(work, "split", args.compiler.resolve(), sources, explain=explain)
        (runtime,) = [
            r
            for line in explain.read_text().splitlines()
            if (r := json.loads(line))["scope"] == "runtime"
        ]
        dest = work / "split"
        paths = {p.stem: p for p in dest.rglob("*.wasm")}
        names = function_names(
            args.compiler.resolve(), sources, work / "lazy.mjs", runtime["symbols"]
        )
        mapping = labels(runtime, names, body_sizes(paths))
        heap = instrument(dest / "app.wasm", runtime["symbols"])
        host = dest / "host.mjs"
        start = "const ptr = e.scriptw_reserve(bytes.length);"
        src = host.read_text()
        if start not in src or "stderr: x => x >> 32n" not in src:
            raise ValueError("Unexpected Worker fixture")
        host.write_text(
            HOOK
            + src.replace("stderr: x => x >> 32n", "stderr: record").replace(
                start, "stats={growth:[],collections:[],sizes:[{},{},{}]}; " + start
            )
        )
        chunks = {int(p.stem) for p in dest.rglob("*.wasm") if p.stem != "app"}
        rows = read_counters(
            dest,
            args.workerd.resolve(),
            chunks,
            expected,
            snapshot_fields="stats, memory:e.memory.buffer.byteLength",
        )
        for row in rows[1:]:
            stats = row["stats"]
            growth = {}
            for n, stack in stats["growth"]:
                caller = next(
                    (
                        mapping[k]
                        for k in stack
                        if mapping[k].startswith(("js.", "js_fast."))
                    ),
                    "no JS frame",
                )
                growth[caller] = growth.get(caller, 0) + n
            stats["growth"] = growth
        report = {
            "files": files,
            "heap": heap,
            "allocators": ["prop_append", "arr_set", "new_arr"],
            "rows": rows,
        }
        args.json.write_text(json.dumps(report) + "\n")
        print(
            "Collections",
            sum(len(r["stats"]["collections"]) for r in rows[1:]),
            "peak bytes",
            max(r["memory"] for r in rows),
        )


if __name__ == "__main__":
    main()
