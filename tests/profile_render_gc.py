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
  if (type === 40) { stats.collections.at(-1).headerReads = n; return 0n; }
  if (stats.allocations && (type <= 3 || type >= 8)) allocation(type,n);
  if (type >= 8) return 0n;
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
      if (stats.allocations) firstTrace(c, words);
      let p = c.base, boundary = p;
      c.entries = c.provisional = c.multi = 0;
      while (p < c.end) {
        const word = words[p/4], size = word & ~7;
        if (!size || p + size > c.end) throw new Error("Invalid GC block");
        // Independently check every region, including interior pointers
        // into blocks larger than one region. The index lives at heap end.
        let count = 0;
        while (boundary < p + size) {
          const entry = words[c.end/4+c.entries];
          const mask = taggedIndex && c.entries % 16 === 0 ? 1 : 0;
          if (((entry & ~mask) >>> 0) !== p)
            throw new Error("Incorrect GC index");
          if (entry & 1) c.pinned = (c.pinned || 0) + 1;
          c.entries++;
          count++;
          boundary += 256;
        }
        if (!count) c.provisional++;
        if (count > 1) c.multi++;
        // The tagged index protects block starts and resumes at the
        // whole block intersecting the next pinned boundary.
        const group = (p-c.base) >>> 12;
        if (taggedIndex && (words[p/4+1] || size > 512) && !(words[c.end/4+16*group] & 1))
          throw new Error("Unprotected block header");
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


# Tags 1–3 are the existing histograms, 4–7 describe the GC region.
SITES = {
    0: "other",
    1: "prop_append",
    2: "arr_set",
    3: "new_arr",
    8: "new_obj",
    9: "str_concat",
    10: "str_alloc",
    11: "new_literal",
    12: "json_grow",
    13: "rx_compile",
    14: "utf8_decode",
}


def trace_allocator(body, raw, probe):
    # Host events 32/33/34 carry request size, recycled header or fresh header.
    # Local 2 holds the header at both exits. Distinguish the raw bump
    # path from bin reuse before either path publishes the pointer.
    prefix = "    local.get 0\n    i32.const -16"
    bump = f"call {raw}\n      local.set 2"
    exits = r"local\.get 2\s+i32\.const 8\s+i32\.add(?=\s+return|\)$)"
    if body.count(prefix) != 1 or body.count(bump) != 1:
        raise ValueError("Unexpected allocation paths")
    body = body.replace(
        prefix, probe(32, "local.get 0") + "i32.const 0 global.set $fresh " + prefix
    )
    body = body.replace(bump, bump + " i32.const 1 global.set $fresh")
    event = (
        "global.get $fresh if "
        + probe(34, "local.get 2")
        + "else "
        + probe(33, "local.get 2")
        + "end "
    )
    body, hits = re.subn(exits, lambda m: event + m[0], body)
    if hits != 2:
        raise ValueError("Unexpected allocator exits")
    return body


def instrument(path, symbols, lifetimes=False):
    wat = run("wasm2wat", path).decode()
    err = int(re.search(r'\(import "scriptw" "stderr" \(func \(;(\d+);\)', wat)[1])

    def probe(kind, op):
        return f"{op} i64.extend_i32_u i64.const {kind << 32} i64.or call {err} drop "

    sites = {k: v for k, v in SITES.items() if k and (k <= 3 or lifetimes)}
    sites[4] = "gc_collect"
    if lifetimes:
        sites[32] = "alloc"
    for kind, name in sites.items():
        a = wat.index(f"  (func (;{symbols[name]};)")
        z = wat.index("\n  (", a)
        body = wat[a:z]
        if name == "alloc":
            body = trace_allocator(body, symbols["alloc_raw"], probe)
        elif name != "gc_collect":
            # Preserve the allocator's size operand across the host callback.
            target = rf"\bcall {symbols['alloc']}\b"
            prefix = (
                "global.set $size "
                + probe(kind, "global.get $size")
                + "global.get $size "
            )
            if lifetimes and name == "prop_append":
                prefix = probe(38, "local.get 0 i32.load") + prefix
            if lifetimes and name == "rx_compile":
                # Record the pattern and flags before conversion to regex units.
                start = re.match(r"[^\n]*\n    \(local [^\n]*\n", body).end()
                body = (
                    body[:start]
                    + probe(36, "local.get 1")
                    + probe(37, "local.get 0")
                    + body[start:]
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
            # Count physical header probes separately from the logical
            # number of blocks below the live end (including skipped runs).
            before, sweep = body.split(target)
            probe_header = "global.get $reads i32.const 1 i32.add global.set $reads "
            sweep, hits = re.subn(
                r"i64\.load(?=\s+local\.(?:tee|set) 12\b)",
                probe_header + "i64.load",
                sweep,
            )
            if hits != 2:
                raise ValueError("Unexpected GC header reads")
            sweep, hits = re.subn(
                rf"global.set {end}\b",
                lambda m: m[0] + " " + probe(40, "global.get $reads"),
                sweep,
            )
            if hits != 1:
                raise ValueError("Missing GC sweep end")
            body = before + prefix + "i32.const 0 global.set $reads " + target + sweep
        wat = wat[:a] + body + wat[z:]
    if lifetimes:
        # w_heap_rewind discards temporary allocations before collection.
        # The adjacent weak UTF-16 cursor check identifies these writes.
        a = wat.index(f"  (func (;{symbols['alloc_raw']};)")
        raw = wat[a : wat.index("\n  (", a)]
        ptr = re.search(r"global.get (\d+)\s+local.tee 1", raw)[1]
        rewind = rf"global.set {ptr}(?=\s+global.get \d+\s+global.get {ptr}\s+i32.ge_u)"
        wat, hits = re.subn(
            rewind, lambda m: m[0] + " " + probe(35, f"global.get {ptr}"), wat
        )
        if not hits:
            raise ValueError("Missing heap rewind probes")
    out = path.with_suffix(".wat")
    extra = "(global $fresh (mut i32) (i32.const 0))" if lifetimes else ""
    out.write_text(
        wat[: wat.rindex(")")]
        + extra
        + "(global $reads (mut i32) (i32.const 0))(global $size (mut i32) (i32.const 0)))\n"
    )
    run("wat2wasm", out, "-o", path)
    return heap


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--workerd", type=Path, required=True)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--json", type=Path, required=True)
    parser.add_argument(
        "--untagged-index",
        action="store_true",
        help="Check plain index pointers when profiling builds before region sweeping",
    )
    parser.add_argument(
        "--lifetimes",
        action="store_true",
        help="Track reuse, first-collection survival and sampled JS callers",
    )
    parser.add_argument("--pairs", type=int, default=160)
    args = parser.parse_args()
    if args.pairs < 1:
        parser.error("Use a positive pair count")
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
        heap = instrument(dest / "app.wasm", runtime["symbols"], args.lifetimes)
        host = dest / "host.mjs"
        start = "const ptr = e.scriptw_reserve(bytes.length);"
        src = host.read_text()
        if start not in src or "stderr: x => x >> 32n" not in src:
            raise ValueError("Unexpected Worker fixture")
        hook = f"const taggedIndex = {json.dumps(not args.untagged_index)};\n" + HOOK
        reset = "stats={growth:[],collections:[],sizes:[{},{},{}]}; "
        if args.lifetimes:
            reset = "stats={growth:[],collections:[],sizes:[{},{},{}],allocations:{},samples:[]}; "
            hook = (FIXTURES / "profile-lifetimes.mjs").read_text() + hook + reset
        host.write_text(
            hook
            + src.replace("stderr: x => x >> 32n", "stderr: record").replace(
                start, reset + start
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
        for row in rows[0 if args.lifetimes else 1 :]:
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
        if args.lifetimes:
            report["routes"] = ROUTES
            report["sites"] = SITES
            report["sample"] = {"interval": 64, "all_at_least": 4096}
            for row in rows:
                # Store sampled count/bytes, then exact large count/bytes.
                callers = {}
                for site, n, stack in row["stats"].pop("samples"):
                    caller = next(
                        (
                            mapping[k]
                            for k in stack
                            if mapping[k].startswith(("js.", "js_fast.", "arm."))
                        ),
                        "no JS frame",
                    )
                    bucket = callers.setdefault(site, {}).setdefault(
                        caller, [0, 0, 0, 0]
                    )
                    i = 2 if n >= 4096 else 0
                    bucket[i] += 1
                    bucket[i + 1] += n
                row["stats"]["callers"] = callers
        args.json.write_text(json.dumps(report) + "\n")
        print(
            "Collections",
            sum(len(r["stats"]["collections"]) for r in rows[1:]),
            "peak bytes",
            max(r["memory"] for r in rows),
        )


if __name__ == "__main__":
    main()
