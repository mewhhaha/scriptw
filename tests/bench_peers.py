"""Rotated fresh-process and warm-handler comparison on Linux x64."""
import argparse
import hashlib
from itertools import islice
import json
import os
from pathlib import Path
import platform
import re
import shutil
import statistics
import subprocess as sp
import tempfile

import bench_json
import bench_objects
import bench_strings
from bench_embedding import BASE, ROOT, fixture
from wasm_effects import compile_wasm

ENGINES = ("scriptw", "node", "porffor")
NODE = "globalThis.print=(...args)=>console.log(...args.map(String));\n"
PORF = """function print(a,b) {
    if (b === undefined) console.log(String(a));
    else console.log(String(a) + ' ' + String(b));
}
"""
WASI = """
const {WASI}=require('node:wasi'), w=new WASI({version:'preview1',returnOnExit:true});
const mod=new WebAssembly.Module(require('fs').readFileSync(process.argv[1]));
const i=new WebAssembly.Instance(mod,w.getImportObject());
process.exitCode=w.start(i);
const e=i.exports;
console.error(JSON.stringify([Number(e.calls.value),Number(e.payload.value),Number(e.collections.value),e.memory.buffer.byteLength]));
"""


def digest(data):
    return hashlib.sha256(data).hexdigest()


def cases(batches):
    manifest = json.loads(fixture("portable-manifest.json"))
    for entry in manifest["execution"]:
        filename = entry["file"]
        name = filename[:-3]
        src = fixture(filename).decode().rstrip()
        yield name, src, entry["stdout"].encode(), 0
        # Rotate request order and consume one varying response each time.
        # Serialize the complete last response after stopping the clock.
        prefix = src.removesuffix("print(JSON.stringify(run()));")
        if prefix == src or "function run()" not in prefix or "i % " not in prefix:
            raise ValueError(filename)
        prefix = prefix.replace("function run()", "function run(seed)").replace("i % ", "(i+seed) % ")
        warm = prefix + """
let result, checksum = 0;
for (let j=0; j<50; ++j) result=run(j);
const startTime=Date.now();
for (let j=0; j<COUNT; ++j) {
    result=run(j);
    const r=result.responses[j % result.requests];
    checksum+=r.status+r.body.length;
}
const elapsed=Date.now()-startTime;
print(elapsed);
print(checksum);
print(JSON.stringify(result));
""".replace("COUNT", str(batches))
        yield "warm-" + name, warm, None, batches
    for group, programs in [("objects", bench_objects.programs()),
                            ("json", islice(bench_json.programs(), 18)),
                            ("strings", bench_strings.programs())]:
        for name, src in programs:
            yield group + "-" + name, src, None, 0


def counters(wasm, node, expected, batches, symbols):
    # Optional GC spill helpers can shift the allocator's function index.
    # An argument-window reservation also has the same Wasm signature.
    wat = sp.check_output(["wasm2wat", wasm], text=True)
    for symbol, signature, code in [
        ("gc_collect", "", "global.get $collections i64.const 1 i64.add global.set $collections"),
        ("alloc", " (param i32) (result i32)",
         "global.get $calls i64.const 1 i64.add global.set $calls "
         "global.get $payload local.get 0 i64.extend_i32_u i64.add global.set $payload")
    ]:
        pos = wat.index(f"  (func (;{symbols[symbol]};)")
        end = wat.index("\n", pos)
        if wat[pos:end].split(")", 2)[-1] != signature:
            raise ValueError("unexpected runtime signature")
        if wat.startswith("\n    (local ", end):
            end = wat.index("\n", end+1)
        wat = wat[:end] + "\n    " + code + wat[end:]
    pos = wat.index('  (export "memory"')
    extra = ''.join(f'(global ${k} (export "{k}") (mut i64) (i64.const 0))\n'
                    for k in ("calls", "payload", "collections"))
    path = wasm.with_suffix(".wat")
    path.write_text(wat[:pos] + extra + wat[pos:])
    out = wasm.with_suffix(".count.wasm")
    sp.run(["wat2wasm", path, "-o", out], check=True, timeout=30)
    p = sp.run([node, "--no-warnings", "-e", WASI, out], capture_output=True, check=True, timeout=90)
    if split(p.stdout, batches)[1] != expected:
        raise ValueError("counter run output mismatch")
    return dict(zip(("allocations", "requested_bytes", "collections", "linear_bytes"), json.loads(p.stderr)))


def split(data, batches):
    if batches:
        elapsed, _, result = data.partition(b"\n")
        return int(elapsed)*1000/batches, result
    return None, data


def run(launcher, cmd):
    p = sp.run([launcher, *cmd], capture_output=True, timeout=130)
    if p.returncode:
        raise RuntimeError(p.stderr[:240])
    ns, peak = map(int, p.stderr.splitlines()[-1].split())
    return ns / 1e6, p.stdout, peak


def compare(args, directory, name, src, oracle, batches):
    launcher = directory / "launch"
    js = directory / "app.js"
    node = directory / "input.cjs"
    peer = directory / "input.js"
    wasm = js.with_suffix(".wasm")
    js.write_text(src)
    node.write_text(NODE+src)
    peer.write_text(PORF+src)
    commands = {"node": [args.node, node]}
    ref = split(run(launcher, commands["node"])[1], batches)[1]
    if oracle is not None and oracle != ref:
        raise ValueError("Node differs from pinned manifest for " + name)
    engines = ENGINES if not args.baseline_cli else ("node", "baseline", "scriptw", "porffor")
    row = dict(name=name, batches=batches, source=digest(js.read_bytes()), stdout=digest(ref),
               engines={k:dict(samples=[], wall_ms=[], rss_kib=[]) for k in engines})
    for key in engines:
        if key == "node":
            continue
        stats = row["engines"][key]
        dest = directory / key
        dest.unlink(missing_ok=True)
        cli = args.baseline_cli if key == "baseline" else args.cli
        cmd = ([args.porf, "native", "-j1", "-O3", peer, "-o", dest] if key == "porffor" else
               [cli, "precompile", js, "-o", dest])
        try:
            stats["build_ms"], _, stats["build_rss_kib"] = run(launcher, cmd)
            stats.update(native_bytes=dest.stat().st_size, sha256=digest(dest.read_bytes()))
            commands[key] = [dest]
        except (RuntimeError, FileNotFoundError) as error:
            stats["unsupported"] = str(error)[:250]
    if "scriptw" in commands:
        if args.counters:
            info = compile_wasm(args.cli, "wasi", js, wasm)
        else:
            run(launcher, [args.cli, "build", "wasi", "-o", wasm, js])
        row.update(wasm_bytes=wasm.stat().st_size, wasm_sha256=digest(wasm.read_bytes()))
        if args.counters:
            try:
                runtime, = [rec for rec in info if rec["scope"] == "runtime"]
                row.update(counters(wasm, args.node, ref, batches, runtime["symbols"]))
            except (ValueError, sp.SubprocessError) as error:
                row["counter_error"] = str(error)[:250]
    rounds = args.rounds or (9 if batches else 15 if name.startswith("edge-") else 7)
    for i in range(-2, rounds):
        cycle, k = divmod(i, len(engines))
        order = engines[k:]+engines[:k]
        for engine in reversed(order) if cycle % 2 else order:
            if engine not in commands:
                continue
            stats = row["engines"][engine]
            try:
                ms, stdout, rss = run(launcher, commands[engine])
                elapsed, result = split(stdout, batches)
                if result != ref:
                    stats["mismatch"] = digest(result)
                    del commands[engine]
                    continue
                if i >= 0:
                    stats["samples"].append(ms if not batches else elapsed)
                    stats["wall_ms"].append(ms)
                    stats["rss_kib"].append(rss)
            except (RuntimeError, ValueError) as error:
                stats["unsupported"] = str(error)[:250]
                del commands[engine]
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=ROOT/"build/bin/scriptw")
    parser.add_argument("--baseline-cli", type=Path, help="rotate a second Scriptw build through the same trials")
    parser.add_argument("--node", required=True, type=Path)
    parser.add_argument("--porf", required=True, type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--filter", default=".")
    parser.add_argument("--rounds", type=int)
    parser.add_argument("--batches", type=int, default=5000)
    parser.add_argument("--counters", action="store_true")
    args = parser.parse_args()
    os.environ["NODE_DISABLE_COMPILE_CACHE"]="1"
    os.environ.pop("NODE_OPTIONS", None)
    if len(os.sched_getaffinity(0)) != 1:
        parser.error("pin one CPU with taskset")
    tools = {}
    for key, path in [("node",args.node),("porffor",args.porf),("clang",Path(shutil.which("clang")))]:
        tools[key] = dict(version=sp.check_output([path, "--version"], text=True).splitlines()[0],
                          sha256=digest(path.read_bytes()))
    tools["scriptw"] = dict(sha256=digest((args.cli.parent.parent/"scriptw-compiler").read_bytes()))
    if args.baseline_cli:
        tools["baseline"] = dict(sha256=digest((args.baseline_cli.parent.parent/"scriptw-compiler").read_bytes()))
    toolchain = dict(line.split("=", 1) for line in (args.cli.parent.parent/"toolchain.env").read_text().splitlines() if "=" in line)
    tools["wtime-aot"] = dict(sha256=digest(Path(toolchain["WTIME_AOT_BIN"]).read_bytes()),backend=toolchain["AOT_BACKEND"])
    data = dict(cpu=next(iter(os.sched_getaffinity(0))), kernel=platform.release(),
                machine=re.search(r"model name\s+: (.+)",Path("/proc/cpuinfo").read_text())[1],
                fixture=BASE, revision=sp.check_output(["git","rev-parse","HEAD"],text=True).strip(),
                tools=tools, cases=[])
    with tempfile.TemporaryDirectory() as work:
        sp.run(["cc", "-O2", Path(__file__).with_name("bench_launch.c"), "-o", Path(work)/"launch"], check=True)
        for name, src, expected, batches in cases(args.batches):
            if re.search(args.filter, name):
                row = compare(args, Path(work), name, src, expected, batches)
                data["cases"].append(row)
                args.out.write_text(json.dumps(data, separators=(",",":"))+"\n")
                print(name, *(round(statistics.median(v["samples"]),3) if v["samples"] else
                              v.get("unsupported","mismatch") for v in row["engines"].values()),flush=True)


if __name__ == "__main__":
    main()
