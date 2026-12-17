"""Attribute byteLength fallbacks and direct reads to split React Worker call sites."""

import argparse
import json
import re
import tempfile
from collections import Counter
from pathlib import Path

from bench_split_worker import build, reference_requests
from profile_render import labels
from profile_worker_functions import body_sizes, function_names, read_counters
from test_react import FIXTURES, ROUTES, SCRIPTW, run


def instrument(paths, symbols, names):
    sites = {}
    cached = symbols["cached_get"]
    for mod, path in paths.items():
        wat = run("wasm2wat", path).decode()
        indices = set()
        for index in (cached, symbols.get("byte_length_get", -1)):
            if index < 0:
                continue
            if mod == "app":
                indices.add(index)
            elif match := re.search(
                rf'\(import "entry" "f{index}" \(func \(;(\d+);\)', wat
            ):
                indices.add(int(match[1]))
        calls = {f"{op} {i}" for i in indices for op in ("call", "return_call")}
        # Each static access passes a distinct cache address as the final argument.
        previous = ""
        for line in wat.splitlines():
            if line.startswith("  (func (;"):
                caller = names[f"{mod}#{int(line.split(';')[1])}"]
            if line.strip().rstrip(")") in calls:
                # Dynamic JSON slots and the helper's forwarded slot have
                # no immediate address. The latter is mapped at the caller.
                if caller in ("json_prepare", "byte_length_get"):
                    continue
                if not previous.startswith("i32.const "):
                    raise ValueError(f"Unexpected cache slot in {caller}")
                slot = previous.split()[1]
                if slot in sites:
                    raise ValueError(f"Duplicate cache slot {slot}")
                sites[slot] = caller
            previous = line.strip()
        if mod != "app":
            continue
        err = int(re.search(r'\(import "scriptw" "stderr" \(func \(;(\d+);\)', wat)[1])

        def before_call(caller, callee, probe):
            nonlocal wat
            start = wat.index(f"  (func (;{caller};)")
            end = wat.index("\n  (", start)
            target = rf"\bcall {callee}\b"
            body, n = re.subn(target, lambda m: probe + m[0], wat[start:end])
            if n != 1:
                raise ValueError(f"Expected one call from {caller} to {callee}")
            wat = wat[:start] + body + wat[end:]

        # Only send exact byteLength misses to the diagnostic host. The fixture
        # discards stderr, so use two synchronous calls for slot and receiver.
        probe = f"""
        local.get 1 i32.wrap_i64 i32.load i32.const 10 i32.eq if
          local.get 1 i32.wrap_i64 i64.load offset=8 i64.const {int.from_bytes(b"byteLeng", "little")} i64.eq
          local.get 1 i32.wrap_i64 i32.load16_u offset=16 i32.const {int.from_bytes(b"th", "little")} i32.eq i32.and if
            local.get 2 i64.extend_i32_u call {err} drop
            local.get 0 call {err} drop
          end
        end
        """
        before_call(cached, symbols["prop_get"], probe)
        # Confirm actual hits at the typed-length call. Bit 32 is outside
        # the i32 cache address and distinguishes these from misses.
        helper = symbols.get("byte_length_get", -1)
        if helper >= 0:
            hit = f"""
            local.get 2 i64.extend_i32_u i64.const 4294967296 i64.or call {err} drop
            local.get 0 call {err} drop
            """
            before_call(helper, symbols["typed_length"], hit)
        out = path.with_suffix(".wat")
        out.write_text(wat)
        run("wat2wasm", out, "-o", path)
    return sites


# Scriptw linear memory layout from rt_layout.goose. Read the object while
# the host has control, before a collection can reuse its address.
HOOK = """
let stats, slot, kind;
function record(x) {
  if (!stats) return 0n;
  if (slot === undefined) {
    kind = x > 0xffffffffn ? "direct" : "fallback";
    slot = Number(x & 0xffffffffn);
    return 0n;
  }
  const view = new DataView(e.memory.buffer);
  const u32 = p => view.getUint32(p, true);
  let shape = "primitive";
  if (((x >> 48n) & 65535n) === 65530n) {
    const p = Number(x & 0xffffffffn), proto = u32(p+4);
    shape = "kind=" + u32(p) + " own=" + u32(p+12) + " protoOwn=" + (proto ? u32(proto+12) : "-");
    if (u32(p) === 10) { // OK_TARR
      const flags = u32(u32(p+40)+20) & (128 | 256 | 512); // detached, resizable, shared
      shape += " element=" + u32(p+28) + " bufferFlags=" + flags;
    }
  }
  const group = stats[slot] ??= {};
  const label = kind + " " + shape;
  group[label] = (group[label] || 0) + 1;
  slot = undefined;
  return 0n;
}
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--workerd", type=Path, required=True)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    dd = args.dd.resolve()
    compiler = args.compiler.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [
        FIXTURES / "utf8.mjs",
        FIXTURES / "host.mjs",
        dd / "src/dd_url.js",
        dd / "src/dd_web_runtime.js",
    ]
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        expected = reference_requests(work, worker, sources, 20, ROUTES)
        explain = work / "explain"
        files = build(work, "split", compiler, sources, explain=explain)
        (runtime,) = [
            r
            for line in explain.read_text().splitlines()
            if (r := json.loads(line))["scope"] == "runtime"
        ]
        symbols = runtime["symbols"]
        names = function_names(compiler, sources, work / "lazy.mjs", symbols)
        dest = work / "split"
        paths = {f.stem: f for f in dest.rglob("*.wasm")}
        sites = instrument(paths, symbols, labels(runtime, names, body_sizes(paths)))
        host = dest / "host.mjs"
        src = host.read_text()
        start = "const status = e.scriptw_call(6);"
        if start not in src or "stderr: x => x >> 32n" not in src:
            raise ValueError("Unexpected host fixture")
        host.write_text(
            HOOK
            + src.replace("stderr: x => x >> 32n", "stderr: record").replace(
                start, "stats = {}; " + start
            )
        )
        chunks = {int(m) for m in paths if m != "app"}
        rows = read_counters(
            dest, args.workerd.resolve(), chunks, expected, snapshot_fields="stats"
        )[1:]
        samples = [row["stats"] for row in rows]
        callers = {slot: sites[slot] for sample in samples for slot in sample}
        args.json.write_text(
            json.dumps({"files": files, "callers": callers, "samples": samples}) + "\n"
        )
        for i, route in enumerate(ROUTES):
            group = samples[i :: len(ROUTES)]
            counts = Counter()
            for sample in group:
                for slot, shapes in sample.items():
                    for label, n in shapes.items():
                        counts[callers[slot], slot, label] += n
            print(route, "reads per response")
            for (caller, slot, label), count in counts.most_common():
                print(f"{count / len(group):8.1f}  {caller}  slot={slot}  {label}")


if __name__ == "__main__":
    main()
