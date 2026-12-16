"""Count allocator requests by direct Wasm call site on the warm handler fixtures."""
import argparse
import json
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile

from bench_peers import ROOT, NODE, cases, split
sys.path.insert(0, str(ROOT / "scripts"))
from wasm_effects import compile_graph

HOST = """
const {WASI}=require('node:wasi'), w=new WASI({version:'preview1',returnOnExit:true});
const mod=new WebAssembly.Module(require('fs').readFileSync(process.argv[1]));
const i=new WebAssembly.Instance(mod,w.getImportObject());
process.exitCode=w.start(i);
console.error(JSON.stringify(Object.fromEntries(Object.entries(i.exports)
  .filter(([k,v])=>v instanceof WebAssembly.Global).map(([k,v])=>[k,v.value>>>0]))));
"""


SAMPLE = """
const {WASI}=require('node:wasi'), w=new WASI({version:'preview1',returnOnExit:true});
const mod=new WebAssembly.Module(require('fs').readFileSync(process.argv[1]));
const i=new WebAssembly.Instance(mod,w.getImportObject());
const session = new (require('node:inspector').Session)();
session.connect();
const post = require('node:util').promisify(session.post.bind(session));
(async () => {
    await post("Profiler.enable");
    await post("Profiler.setSamplingInterval", {interval:200});
    await post("Profiler.start");
    process.exitCode=w.start(i);
    const {profile} = await post("Profiler.stop");
    const hits={};
    for (const n of profile.nodes) {
        if (!n.hitCount) continue;
        const key=n.callFrame.functionName;
        hits[key]=(hits[key]||0)+n.hitCount;
    }
    console.error(JSON.stringify(hits));
    session.disconnect();
})();
"""


def samples(cli, node, source, work):
    js = work / "sample.js"
    js.write_text(source)
    wasm = js.with_suffix(".wasm")
    expected = split(sp.check_output([node, "-e", NODE + source]), 1)[1]
    graph = compile_graph(cli, "wasi", js, wasm)
    symbols = {i: k for k, i in graph.symbols.items()}
    run = sp.run([node, "--no-warnings", "-e", SAMPLE, wasm], capture_output=True, check=True)
    if split(run.stdout, 1)[1] != expected:
        raise ValueError("sample result mismatch")
    hits = {}
    for key, count in json.loads(run.stderr).items():
        if match := re.fullmatch(r"wasm-function\[(\d+)\]", key):
            key = symbols.get(int(match[1]), key)
        hits[key] = hits.get(key, 0) + count
    return hits


def measure(cli, node, source, work):
    js = work / "app.js"
    js.write_text(source)
    wasm = js.with_suffix(".wasm")
    expected = split(sp.check_output([node, "-e", NODE + source]), 1)[1]
    graph = compile_graph(cli, "wasi", js, wasm)
    symbols = {i: k for k, i in graph.symbols.items()}
    call = graph.symbols["alloc"]
    gc = graph.symbols["gc_collect"]
    wat = sp.check_output(["wasm2wat", wasm], text=True)
    lines = []
    sites = {}
    globals_ = ["gc"]
    for line in wat.splitlines():
        if match := re.match(r"  \(func \(;(\d+);\)", line):
            func = int(match[1])
            site = 0
        if line.strip() in (f"call {call}", f"return_call {call}"):
            key = f"{symbols.get(func, func)}.{site}"
            site += 1
            index = len(sites)
            sizes = f"size{index}"
            count = f"count{index}"
            globals_.extend((sizes, count))
            sites[key] = count, sizes
            lines.append(f"    global.set $payload global.get ${count} i32.const 1 i32.add global.set ${count}"
                         f" global.get ${sizes} global.get $payload i32.add global.set ${sizes} global.get $payload")
        if line.strip() in (f"call {gc}", f"return_call {gc}"):
            lines.append("    global.get $gc i32.const 1 i32.add global.set $gc")
        if line.startswith('  (export "memory"'):
            lines.append("  (global $payload (mut i32) (i32.const 0))")
            for key in globals_:
                lines.append(f'  (global ${key} (export "{key}") (mut i32) (i32.const 0))')
        lines.append(line)
    instrumented = js.with_suffix(".wat")
    instrumented.write_text("\n".join(lines))
    sp.run(["wat2wasm", instrumented, "-o", wasm], check=True)
    p = sp.run([node, "--no-warnings", "-e", HOST, wasm], capture_output=True, check=True)
    if split(p.stdout, 1)[1] != expected:
        raise ValueError("portable result mismatch")
    stats = json.loads(p.stderr)
    return {k: (stats[n], stats[b]) for k, (n, b) in sites.items()}, stats["gc"]


def profile(cli, node, batches, sample):
    out = {}
    with tempfile.TemporaryDirectory() as work:
        for name, src, _, n in cases(batches):
            if not n:
                continue
            # One complete request cycle keeps the final serialized response identical.
            short = src.replace(f"j<{batches};", f"j<{batches % 8 + 8};")
            delta = batches - (batches % 8 + 8)
            base, start = measure(cli, node, short, Path(work))
            full, end = measure(cli, node, src, Path(work))
            counts = {k: [(a-b)/delta for a, b in zip(row, base[k])]
                      for k, row in full.items() if row != base[k]}
            out[name] = dict(sites=counts, collections=end-start, batches=delta)
            if sample:
                out[name]["portable_samples"] = samples(cli, node, src, Path(work))
            print(name, *map(sum, zip(*counts.values())), sorted(counts.items(), key=lambda p:-p[1][0])[:6])
    return out


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=ROOT / "build/bin/scriptw")
    parser.add_argument("--node", default="node")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--samples", action="store_true")
    parser.add_argument("--batches", type=int, default=1008)
    args = parser.parse_args()
    if args.batches < 16:
        parser.error("at least 16 batches required")
    args.out.write_text(json.dumps(profile(args.cli, args.node, args.batches, args.samples)))
