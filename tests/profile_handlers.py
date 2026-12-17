"""Profile the two warm handlers on Linux x64. Keep native samples and Wasm counts separate."""
import argparse
from bisect import bisect_right
from collections import Counter
import json
import os
from pathlib import Path
import re
import subprocess as sp
import tempfile

from bench_handler_controls import variants
from bench_peers import NODE, ROOT, cases, digest, split
from profile_allocations import HOST
from wasm_effects import compile_graph


def native_ranges(exe, wasm):
    # DWARF line numbers are Wasm body offsets in wtime-aot. Cross-check
    # every native range against the actual Wasm, without assuming ID order.
    def listing(*cmd):
        return sp.check_output(cmd, text=True, env={**os.environ, "LC_ALL": "C"})

    functions = {int(off, 16): int(fid) for off, fid in re.findall(
        r"^([0-9a-f]+) func\[(\d+)\]", listing("wasm-objdump", "-d", wasm), re.M)}
    lines = {int(pc, 16): int(off) for off, pc in re.findall(
        r"module.wasm\s+(\d+)\s+(0x[0-9a-f]+)", listing("readelf", "--debug-dump=decodedline", exe))}
    frames = sorted((int(start, 16), int(end, 16)) for start, end in re.findall(
        r"FDE .*?pc=([0-9a-f]+)\.\.([0-9a-f]+)", listing("readelf", "--debug-dump=frames", exe)))
    ids = [functions[lines[start]] for start, _ in frames]
    if not ids or sorted(ids) != sorted(functions.values()):
        raise ValueError("Missing or duplicate native function range")
    return [a for a, _ in frames], [b for _, b in frames], ids


def cycles(node, source, recorder, exe, wasm, names, batches):
    expected = split(sp.check_output([node, "-e", NODE + source]), batches)[1]
    starts, ends, ids = native_ranges(exe, wasm)
    samples = {}
    ips = exe.with_suffix(".ips")
    for period in (1000003, 1470019, 2038043):
        output = sp.check_output([recorder, str(period), ips, exe])
        if split(output, batches)[1] != expected:
            raise ValueError("Native result mismatch")
        hits = Counter()
        for line in ips.read_text().splitlines():
            pc = int(line, 16)
            i = bisect_right(starts, pc) - 1
            if i < 0 or pc >= ends[i]:
                hits["outside_wasm"] += 1
            else:
                hits[names.get(ids[i], f"func.{ids[i]}")] += 1
        if not hits:
            raise ValueError("No user-mode samples")
        samples[period] = hits
    return dict(wasm=digest(wasm.read_bytes()), stdout=digest(expected), cycles_by_period=samples)


def counters(node, cli, source, work):
    # Count function entries after local declarations. At generic dispatch,
    # also count the resolved builtin ID after proxy/bound/realm forwarding.
    js, wasm = work / "count.js", work / "count.wasm"
    js.write_text(source)
    graph = compile_graph(cli, "wasi", js, wasm)
    names = {fid: key for key, fid in graph.symbols.items()}
    text = sp.check_output(["wasm2wat", wasm], text=True)
    layout = (ROOT / "src/rt_layout.goose").read_text()
    builtins = dict(re.findall(r"const BI_(\w+): i64 = (\d+);", layout))
    fields = []

    def increment(key):
        var = f"$counter{len(fields)}"
        fields.append(f'  (global {var} (export "{key}") (mut i32) (i32.const 0))')
        return f"global.get {var} i32.const 1 i32.add global.set {var}"

    dispatch = ["local.get 6 i32.eqz if " + increment("dispatch.js") + " end"]
    for key in ("ARR_PUSH", "ARR_VALUES", "STR_SPLIT", "STR_ENDS_WITH", "STR_SLICE",
                "OBJ_HAS_OWN", "MATH_FLOOR", "MAP_GET", "MAP_SET", "STR_CTOR", "JSON_STRINGIFY"):
        dispatch.append(f"local.get 6 i32.const {builtins[key]} i32.eq if "
                        + increment("dispatch." + key) + " end")
    marker = "    i32.load offset=36\n    local.tee 6\n"
    parts = re.split(r"(?=^  \(func \(;\d+;\))", text, flags=re.M)
    for i, part in enumerate(parts):
        match = re.match(r"  \(func \(;(\d+);\)", part)
        if not match:
            continue
        fid = int(match[1])
        if fid == graph.symbols["call"]:
            if part.count(marker) != 1:
                raise ValueError("Generic dispatch layout changed")
            part = part.replace(marker, marker + "    " + " ".join(dispatch) + "\n")
        if fid in names:
            pos = re.search(r"^    (?!\(local )\S", part, re.M)
            if pos is None:
                raise ValueError(f"No function body for {names[fid]}")
            part = part[:pos.start()] + "    " + increment(names[fid]) + "\n" + part[pos.start():]
        parts[i] = part
    wat = work / "count.wat"
    wat.write_text("".join(parts).rstrip()[:-1] + "\n" + "\n".join(fields) + ")\n")
    sp.run(["wat2wasm", wat, "-o", wasm], check=True)
    expected = split(sp.check_output([node, "-e", NODE + source]), 1)[1]
    result = sp.run([node, "--no-warnings", "-e", HOST, wasm], capture_output=True, check=True)
    if split(result.stdout, 1)[1] != expected:
        raise ValueError("Counter result mismatch")
    values = json.loads(result.stderr)
    # Keep dispatches outside the selected builtin families visible.
    values["dispatch.other"] = values["call"] - sum(
        v for key, v in values.items() if key.startswith("dispatch."))
    return values


def steady_counts(node, cli, source, batches, work):
    marker = f"j<{batches};"
    if source.count(marker) != 1 or source.count("print(elapsed);") != 1:
        raise ValueError("Unexpected benchmark loop")
    # An eight-batch run can print 0 ms, which takes a different decimal
    # formatting path. Keep the timer line identical in the counter builds.
    source = source.replace("print(elapsed);", "print(1);")
    low, high = (counters(node, cli, source.replace(marker, f"j<{n};"), work) for n in (8, 1008))
    return {k: (v - low[k]) / 1000 for k, v in high.items() if v != low[k]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=ROOT / "build/bin/scriptw")
    parser.add_argument("--node", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--batches", type=int, default=240000)
    args = parser.parse_args()
    cpus = os.sched_getaffinity(0)
    if len(cpus) != 1 or args.batches < 1:
        parser.error("pin one CPU with taskset and use a positive batch count")
    tools = dict(line.split("=", 1) for line in (args.cli.parent.parent / "toolchain.env").read_text().splitlines()
                 if "=" in line)
    report = dict(cpu=next(iter(cpus)), batches=args.batches, cases={})
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        recorder = work / "record"
        sp.run(["cc", "-O2", Path(__file__).with_name("profile_cycles.c"), "-o", recorder], check=True)
        for name, source, _, count in cases(args.batches):
            if name not in ("warm-edge-middleware", "warm-edge-router"):
                continue
            js, wasm, exe = work / "app.js", work / "app.wasm", work / "app"
            js.write_text(source)
            graph = compile_graph(args.cli, "wasi", js, wasm)
            names = {fid: key for key, fid in graph.symbols.items()}
            sp.run([tools["WTIME_AOT_BIN"], wasm, "--backend", "x64", "--debug-info", "--jobs", "1",
                    "-o", exe], check=True)
            row = cycles(args.node, source, recorder, exe, wasm, names, count)
            row["calls_per_batch"] = {
                key: steady_counts(args.node, args.cli, text, count, work)
                for key, text in variants(source, name.endswith("router"))
            }
            report["cases"][name] = row
            print(name, [sum(h.values()) for h in row["cycles_by_period"].values()])
    args.out.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
