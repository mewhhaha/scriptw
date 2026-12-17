"""Profile warm edge handlers on Linux x64. Keep native samples and Wasm counts separate."""
import argparse
from bisect import bisect_right
from collections import Counter, defaultdict
import json
import os
from pathlib import Path
import re
import subprocess as sp
import tempfile

from bench_handler_controls import variants
from bench_peers import NODE, ROOT, cases, digest, split, counters as heap_counts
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


def cycles(expected, recorder, exe, wasm, names, batches):
    starts, ends, ids = native_ranges(exe, wasm)
    samples = {}
    ips = exe.with_suffix(".ips")
    periods = (200003, 294001, 407603) if batches < 10000 else (1000003, 1470019, 2038043)
    for period in periods:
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
    layout = (cli.absolute().parents[2] / "src/rt_layout.goose").read_text()
    builtins = dict(re.findall(r"const BI_(\w+): i64 = (\d+);", layout))
    fields = []

    def increment(key):
        var = f"$counter{len(fields)}"
        fields.append(f'  (global {var} (export "{key}") (mut i32) (i32.const 0))')
        return f"global.get {var} i32.const 1 i32.add global.set {var}"

    dispatch = ["local.get 6 i32.eqz if " + increment("dispatch.js") + " end"]
    # Test one group at a time so adding a builtin needs no profiler change.
    groups = defaultdict(list)
    for key, value in builtins.items():
        groups[int(value) // 32].append((key, value))
    for group, entries in groups.items():
        dispatch.append(f"local.get 6 i32.const 5 i32.shr_u i32.const {group} i32.eq if")
        for key, value in entries:
            dispatch.append(f"local.get 6 i32.const {value} i32.eq if "
                            + increment("dispatch." + key) + " end")
        dispatch.append("end")
    marker = "    i32.load offset=36\n    local.tee 6\n"
    parts = re.split(r"(?=^  \(func \(;\d+;\))", text, flags=re.M)
    for i, part in enumerate(parts):
        match = re.match(r"  \(func \(;(\d+);\)", part)
        if not match:
            continue
        fid = int(match[1])
        if fid == graph.symbols.get("cached_get"):
            # Distinguish a descriptor search from the full generic fallback.
            # A single read can do both, so these edges are not additive.
            for target in ("prop_find_own", "prop_get", "record_slot"):
                if graph.symbols.get(target, -1) < 0:
                    continue
                op = rf"\b(?:return_)?call {graph.symbols[target]}\b"
                if re.search(op, part):
                    hit = increment("cached_get." + target)
                    part = re.sub(op, hit + r" \g<0>", part)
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
    # Keep unclassified calls visible, including early exits.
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
    parser.add_argument("--batches", type=int, help="Defaults to 4096 for all handlers or 240000 for the two controls")
    parser.add_argument("--all-handlers", action="store_true",
                        help="Measure the six original fixtures without the router and middleware variants")
    args = parser.parse_args()
    if args.batches is None:
        args.batches = 4096 if args.all_handlers else 240000
    cpus = os.sched_getaffinity(0)
    if len(cpus) != 1 or args.batches < 1:
        parser.error("pin one CPU with taskset and use a positive batch count")
    tools = dict(line.split("=", 1) for line in (args.cli.parent.parent / "toolchain.env").read_text().splitlines()
                 if "=" in line)
    report = dict(cpu=next(iter(cpus)), batches=args.batches, cases={},
                  compiler=sp.check_output([args.cli, "version"], text=True).strip(),
                  compiler_sha256=digest((args.cli.parent.parent / "scriptw-compiler").read_bytes()),
                  node=sp.check_output([args.node, "-v"], text=True).strip(),
                  backend_sha256=digest(Path(tools["WTIME_AOT_BIN"]).read_bytes()))
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        recorder = work / "record"
        sp.run(["cc", "-O2", Path(__file__).with_name("profile_cycles.c"), "-o", recorder], check=True)
        for name, source, _, count in cases(args.batches):
            if not count or (not args.all_handlers and name not in ("warm-edge-middleware", "warm-edge-router")):
                continue
            js, wasm, exe = work / "app.js", work / "app.wasm", work / "app"
            js.write_text(source)
            graph = compile_graph(args.cli, "wasi", js, wasm)
            names = {fid: key for key, fid in graph.symbols.items()}
            sp.run([tools["WTIME_AOT_BIN"], wasm, "--backend", "x64", "--debug-info", "--jobs", "1",
                    "-o", exe], check=True)
            expected = split(sp.check_output([args.node, "-e", NODE + source]), count)[1]
            row = cycles(expected, recorder, exe, wasm, names, count)
            if args.all_handlers:
                row["heap"] = heap_counts(wasm, args.node, expected, count, graph.symbols)
            row["source_sha256"] = digest(source.encode())
            row["body_bytes"] = {names.get(fid, f"func.{fid}"): n for fid, n in graph.sizes.items()}
            programs = [("original", source)] if args.all_handlers else variants(source, name.endswith("router"))
            row["calls_per_batch"] = {
                key: steady_counts(args.node, args.cli, text, count, work)
                for key, text in programs
            }
            report["cases"][name] = row
            print(name, [sum(h.values()) for h in row["cycles_by_period"].values()])
    args.out.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
