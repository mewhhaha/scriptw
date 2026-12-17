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
// Compare the complete owner maps by address. Equal pointers alone
// cannot prove that the headers between boundaries are unchanged.
let lastIndex, lookups = 0, source;
const kinds = [null, "caller", "spills", "globals", "old", "heap", "ephemerons"];
// Replay accepted offsets while the heap still has exactly the layout
// used by the marker. Never infer pointer provenance from alignment.
const offsets = [], sources = [];
function pointerActivity(c, words, entries) {
  const totals = {};
  const recent = new Set(), cache = new Uint32Array(64);
  let last = -1, prev = -1;
  for (let i=0; i<offsets.length; i++) {
    const off = offsets[i], ptr = c.base + off;
    if (!sources[i] || off >= c.end - c.base) throw new Error("Invalid mark lookup");
    const t = totals[sources[i]] ??= {calls:0, reads:0, starts:0, startReads:0,
      headers:0, same:0, sameReads:0, exact:0, repeats:0, hits64:0, hitReads64:0};
    t.calls++;
    let p = entries[Math.floor(off/slotBytes)], reads = 1;
    while (p + (words[p/4] & ~7) <= ptr) {
      p += words[p/4] & ~7;
      reads++;
    }
    t.reads += reads;
    if (ptr === p) t.headers++;
    if (ptr === p+8) { t.starts++; t.startReads += reads; }
    if (ptr === prev) t.exact++;
    if (p === last) { t.same++; t.sameReads += reads; }
    if (recent.has(p)) t.repeats++;
    const slot = ((ptr >>> 3) ^ (ptr >>> 9)) & 63;
    if (cache[slot] === ptr) { t.hits64++; t.hitReads64 += reads; }
    cache[slot] = ptr;
    recent.add(p);
    last = p;
    prev = ptr;
  }
  offsets.length = sources.length = 0;
  return totals;
}
const groupSlots = 4096 / slotBytes;
const touched = new Set();
function indexActivity(c, words, entries) {
  const delta = lastIndex ? (c.base - lastIndex.base) / slotBytes : NaN;
  const aligned = Number.isInteger(delta);
  const a = c.index = {lookups, touched:touched.size, reused:0, same:0,
    eager:Math.ceil(c.entries / step), filled:0,
    comparable:0, groups:0, stableGroups:0, stableBlocks:0};
  let stable = true, start = c.base;
  for (let i = 0; i < entries.length; i++) {
    const p = entries[i];
    if (i % step && touched.has(i)) a.filled++;
    const old = aligned ? lastIndex.entries[i+delta] : undefined;
    if (old !== undefined) a.comparable++;
    if (p === old) {
      a.same++;
      if (touched.has(i)) a.reused++;
    } else stable = false;
    if ((i+1) % groupSlots === 0 && start + 4096 <= c.end) {
      a.groups++;
      if (stable) {
        a.stableGroups++;
        // Count block starts, excluding the previous group's crossing block.
        for (let h = entries[i+1-groupSlots]; h < start+4096; h += words[h/4] & ~7)
          if (h >= start) a.stableBlocks++;
      }
      stable = true;
      start += 4096;
    }
  }
  c.pointers = pointerActivity(c, words, entries);
  lastIndex = {base:c.base, entries};
  touched.clear();
  lookups = 0;
}
function record(x) {
  if (!stats) return 0n;
  const type = Number(x >> 32n), n = Number(x & 0xffffffffn);
  if (type === 43) { stats.collections.at(-1).index.headerReads = n; return 0n; }
  if (type === 44) { source = kinds[n]; return 0n; }
  if (type === 42) {
    offsets.push(n);
    sources.push(source);
    lookups++;
    touched.add(Math.floor(n/slotBytes));
    return 0n;
  }
  if (type === 41) {
    const c = stats.collections.at(-1);
    c.pinStores = n;
    if (n < (c.pinned || 0)) throw new Error("Missing GC flag stores");
    return 0n;
  }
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
      const owners = trackIndex ? new Uint32Array(Math.ceil((c.end-c.base)/slotBytes)) : null;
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
          const mask = taggedIndex && c.entries % groupSlots === 0 ? 1 : 0;
          if (owners) owners[c.entries] = p;
          const expected = c.entries % step && !touched.has(c.entries) ? 0 : p;
          if (((entry & ~mask) >>> 0) !== expected)
            throw new Error("Incorrect GC index");
          if (entry & 1) c.pinned = (c.pinned || 0) + 1;
          c.entries++;
          count++;
          boundary += slotBytes;
        }
        if (!count) c.provisional++;
        if (count > 1) c.multi++;
        // The tagged index protects block starts and resumes at the
        // whole block intersecting the next pinned boundary.
        const group = (p-c.base) >>> 12;
        if (taggedIndex && (words[p/4+1] || size > 512) && !(words[c.end/4+groupSlots*group] & 1))
          throw new Error("Unprotected block header");
        c.blocks++;
        if (p < n) c.swept++;
        if ((word & 7) === 4) c.freeBytes += size;
        if (words[p/4+1]) { c.marked++; c.liveBytes += size; }
        p += size;
      }
      if (trackIndex) indexActivity(c, words, owners);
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


def trace_mark_sources(body, mark, probe):
    # Both the old prefix and traced objects use gc_scan_words. The
    # worklist pop separates their call sites in the generated collector.
    pop = re.search(r"global\.get \d+\s+local\.tee 0\s+i32\.const 1\s+i32\.eq\b", body)
    if not pop:
        raise ValueError("Missing GC worklist pop")

    def origin(match):
        prev = body[max(0, match.start() - 100) : match.start()].rstrip()
        if prev.endswith("local.get 0"):
            kind = 1
        elif prev.endswith("i32.load"):
            kind = 2
        elif re.search(r"global\.get \d+(?:\s+i32\.wrap_i64)?$", prev):
            kind = 3
        elif prev.endswith("local.get 4"):
            kind = 4 if match.start() < pop.start() else 5
        elif prev.endswith("i32.load offset=8"):
            kind = 6
        else:
            raise ValueError("Unknown GC mark source")
        return probe(44, f"i32.const {kind}") + match[0]

    return re.sub(rf"\bcall {mark}\b", origin, body)


def instrument(path, symbols, lifetimes=False, index=False, tagged=True):
    wat = run("wasm2wat", path).decode()
    err = int(re.search(r'\(import "scriptw" "stderr" \(func \(;(\d+);\)', wat)[1])

    def probe(kind, op):
        return f"{op} i64.extend_i32_u i64.const {kind << 32} i64.or call {err} drop "

    sites = {k: v for k, v in SITES.items() if k and (k <= 3 or lifetimes)}
    slot_bytes = 256
    if index:
        # Local 2 is a checked byte offset just before the index lookup.
        a = wat.index(f"  (func (;{symbols['gc_mark']};)")
        z = wat.index("\n  (", a)
        body = wat[a:z]
        lookup = re.search(r"local\.get 2\s+i32\.const ([89])\s+i32\.shr_u", body)
        if not lookup:
            raise ValueError("Unexpected GC index lookup")
        slot_bytes = 1 << int(lookup[1])
        body = (
            body[: lookup.start()] + probe(42, "local.get 2") + body[lookup.start() :]
        )
        # Count both the owner search on lazy misses and the ordinary
        # scan from the indexed boundary to the pointer candidate.
        body, hits = re.subn(
            r"local\.get 1\s+i32\.load(?=\n)",
            lambda m: "global.get $scans i32.const 1 i32.add global.set $scans " + m[0],
            body,
        )
        if hits not in (1, 2):
            raise ValueError(f"Unexpected mark header reads ({hits})")
        wat = wat[:a] + body + wat[z:]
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
            # Count stores at the two index sites and the mark worklist site,
            # inside any guards. No host calls in the per-block loop.
            if tagged:
                before, hits = re.subn(
                    r"i32\.const 1\s+i32\.or\s+i32\.store\b(?! offset)",
                    lambda m: (
                        m[0] + " global.get $pins i32.const 1 i32.add global.set $pins"
                    ),
                    before,
                )
                if hits != 3:
                    raise ValueError(f"Unexpected region pin sites ({hits})")
                prefix += (
                    probe(41, "global.get $pins") + "i32.const 0 global.set $pins "
                )
            if index:
                before = trace_mark_sources(before, symbols["gc_mark"], probe)
                prefix += (
                    probe(43, "global.get $scans") + "i32.const 0 global.set $scans "
                )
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
        + "(global $scans (mut i32) (i32.const 0))"
        + "(global $pins (mut i32) (i32.const 0))"
        + "(global $reads (mut i32) (i32.const 0))(global $size (mut i32) (i32.const 0)))\n"
    )
    run("wat2wasm", out, "-o", path)
    return heap, slot_bytes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--workerd", type=Path, required=True)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--json", type=Path, required=True)
    parser.add_argument(
        "--index",
        action="store_true",
        help="Profile pointer sources, repeats and consecutive GC indexes",
    )
    parser.add_argument(
        "--index-step",
        type=int,
        choices=[1, 2, 4, 8, 16],
        default=1,
        help="Number of 256-byte slots per eager anchor for lazy index experiments",
    )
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
    if args.index_step > 1 and not args.index:
        parser.error("--index-step requires --index")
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
        heap, slot_bytes = instrument(
            dest / "app.wasm",
            runtime["symbols"],
            args.lifetimes,
            args.index,
            not args.untagged_index,
        )
        host = dest / "host.mjs"
        start = "const ptr = e.scriptw_reserve(bytes.length);"
        src = host.read_text()
        if start not in src or "stderr: x => x >> 32n" not in src:
            raise ValueError("Unexpected Worker fixture")
        hook = (
            f"const taggedIndex = {json.dumps(not args.untagged_index)}, trackIndex = {json.dumps(args.index)}, step = {args.index_step}, slotBytes = {slot_bytes};\n"
            + HOOK
        )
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
            "indexSlotBytes": slot_bytes,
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
