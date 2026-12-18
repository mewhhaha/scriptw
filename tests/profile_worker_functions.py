"""Join workerd optimization traces with per-response Wasm call counts from a separate run."""
import argparse
from collections import defaultdict
import json
import os
from pathlib import Path
import re
from statistics import median
import tempfile

from bench_split_worker import build, reference_requests, trial
from test_react import FIXTURES, ROUTES, SCRIPTW, run


def body_sizes(paths):
    return {k: {int(i): int(n) for i, n in re.findall(rb"func\[(\d+)\] size=(\d+)",
             run("wasm-objdump", "-x", "-j", "code", path))} for k, path in paths.items()}


def optimization_events(output, sizes):
    # A V8 module pointer is process-local. Resolve it from the entire set of
    # (function index, body size) observations, including baseline compilations.
    modules = defaultdict(list)
    for line_no, line in enumerate(output.splitlines()):
        if not line.startswith("Compiled function "):
            continue
        match = re.match(r"Compiled function (\w+)#(\d+) using (\w+), took (\d+) .*"
                         r"bodysize (\d+) codesize (\d+)", line)
        if not match:
            raise ValueError(f"Unknown compilation record: {line[:160]}")
        ptr, index, tier, us, body, machine = match.groups()
        modules[ptr].append((int(index), int(body), tier, int(us), int(machine), line_no))
    results = []
    for events in modules.values():
        if not any(tier == "TurboFan" for _, _, tier, *_ in events):
            continue
        matches = [key for key, table in sizes.items()
                   if all(table.get(i) == n for i, n, *_ in events)]
        if len(matches) != 1:
            raise ValueError(f"Ambiguous module in trace: {matches}")
        for i, _, tier, us, machine, line_no in events:
            if tier == "TurboFan":
                results.append((line_no, matches[0], i, us, machine))
    if not results:
        raise ValueError("No TurboFan records, check workerd flags and request count")
    return sorted(results)


def trace_rows(output, sizes):
    results = {}
    for _, mod, i, us, machine in optimization_events(output, sizes):
        results.setdefault((mod, i), []).append([us, machine])
    return results


def exit_counters(wat, index, prefix, counter, sites):
    """Count transfers in a single function, using WABT's flat instruction form."""
    start = wat.index("\n", wat.index(f"  (func (;{index};)")) + 1
    end = wat.find("\n  (", start)
    if end == -1:
        end = wat.rindex(")")
    lines = wat[start:end].splitlines()
    blocks = []
    for line_no, line in enumerate(lines, 1):
        words = line.strip().split()
        op = words[0].rstrip(")")
        if op in ("block", "loop", "if", "try_table"):
            blocks.append(line_no)
        elif op == "end":
            blocks.pop()
        if op not in ("if", "else", "return", "throw", "br", "br_if"):
            continue
        key = f"{prefix}.{line_no}"
        site = dict(name=key, op=op, scopes=blocks.copy())
        if op in ("br", "br_if"):
            depth = int(words[1].rstrip(")"))
            site["target"] = blocks[-1-depth] if depth < len(blocks) else 0
        sites.append(site)
        hit = counter(key)
        if op in ("if", "else"):
            lines[line_no-1] = line + "\n" + hit
        elif op == "br_if":
            # Consume and restore the condition, leaving any label arguments below it.
            lines[line_no-1] = f"if (result i32) {hit} i32.const 1 else i32.const 0 end\n" + line
        else:
            lines[line_no-1] = hit + "\n" + line
    return wat[:start] + "\n".join(lines) + wat[end:]


def instrument(path, indices, exits, sites):
    # WABT leaves function and global indices intact when appending globals.
    wat = run("wasm2wat", path).decode()
    defined = set()
    declarations = []

    def counter(key):
        name = f"hit_{key}"
        declarations.append(f'(global ${name} (export "{name}") (mut i64) (i64.const 0))')
        return f"global.get ${name} i64.const 1 i64.add global.set ${name}"

    for i in indices:
        prefix = f"{path.stem}#{i}"
        if prefix == exits:
            wat = exit_counters(wat, i, prefix, counter, sites)

    def insert(match):
        i = int(match[1])
        if i not in indices:
            return match[0]
        defined.add(i)
        return match[0] + "\n    " + counter(f"{path.stem}#{i}")

    wat = re.sub(r"^  \(func \(;(\d+);\)[^\n]*(?:\n    \(local [^\n]*)?", insert, wat, flags=re.M)
    if defined != indices:
        raise ValueError(f"Could not instrument {indices - defined}")
    # Append before the closing module parenthesis, including in chunks
    # that have no globals or exports of their own.
    out = path.with_suffix(".wat")
    out.write_text(wat[:wat.rindex(")")] + "\n".join(declarations) + ")\n")
    run("wat2wasm", out, "-o", path)


def counters(dest, workerd, chunks, expected, paths, targets, exits, sites):
    for name, path in paths.items():
        indices = {i for mod, i in targets if mod == name}
        if indices:
            instrument(path, indices, exits, sites)
    return read_counters(dest, workerd, chunks, expected)


def read_counters(dest, workerd, chunks, expected, *, snapshot_fields=""):
    host = dest / "host.mjs"
    src = host.read_text()
    for before, after in [
        ("new WebAssembly.Instance(chunks.get(id), {entry:e});",
         "track(new WebAssembly.Instance(chunks.get(id), {entry:e}).exports);"),
        ("e._initialize();", "track(e); e._initialize(); snapshot();"),
        ("const status = e.scriptw_call(6);", "const status = e.scriptw_call(6); snapshot();"),
    ]:
        if src.count(before) != 1:
            raise ValueError("Unexpected Worker fixture")
        src = src.replace(before, after)
    hooks = (FIXTURES / "profile-functions.mjs").read_text()
    host.write_text(hooks.replace("const calls = {};", "const calls = {" + snapshot_fields + "};") + src)
    with tempfile.TemporaryFile() as log:
        trial(workerd, dest, chunks, expected, False, ROUTES, stdout=log, stderr=log)
        log.seek(0)
        rows = [json.loads(line.split(b"scriptw-calls ", 1)[1]) for line in log if b"scriptw-calls " in line]
    if len(rows) != len(expected) + 1:
        raise ValueError(f"Missing counter snapshots, got {len(rows)}")
    return rows


def function_names(compiler, sources, entry, symbols):
    # Lowering assigns IDs before codegen partitions the Wasm definitions.
    flags = [item for source in sources for item in ("--preload", source)]
    dump = run(compiler, "dump-ir", *flags, entry)
    names = {int(i): name.decode(errors="replace") for name, i in
             re.findall(rb"^func \$(.*?) \(id=(\d+) arity=", dump, re.M)}
    ids = {int(k[3:]) for k in symbols if k.startswith("js.")}
    if set(names) != ids:
        raise ValueError("IR function IDs do not match the compiled program")
    return names


def source_name(label, names):
    match = re.fullmatch(r"(?:js|js_fast|guard|arm)\.(\d+)(?:\.\d+)?", label or "")
    return names[int(match[1])] if match else None


def function_labels(runtime, sizes):
    symbols = {i: k for k, i in runtime["symbols"].items() if i >= 0}
    parents = {k.split(".")[1] for k in symbols.values() if k.startswith("arm.")}
    related = {i for i, k in symbols.items() if k.startswith("arm.") or
               (k.startswith(("js.", "js_fast.")) and k.split(".")[1] in parents)}
    labels = {}
    definitions = {}
    for mod, table in sizes.items():
        # Private arms follow the regular chunk definitions. Their entry
        # indices are allocated after the full set of JS functions.
        shift = 0 if mod == "app" else runtime["chunk_first"][mod] - min(table)
        arms = runtime.get("chunk_arms", {}).get(mod, [])
        first_arm = max(table) + 1 - len(arms)
        for i in table:
            index = arms[i - first_arm] if i >= first_arm else i + shift
            labels[mod, i] = symbols.get(index)
            # Prefer the implementation to its entry-module stub.
            if index in related and (mod != "app" or index not in definitions):
                definitions[index] = (mod, i)
    return labels, definitions


def profile(args, work):
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [FIXTURES / "utf8.mjs", FIXTURES / "host.mjs", dd / "src/dd_url.js",
               dd / "src/dd_web_runtime.js"]
    expected = reference_requests(work, worker, sources, args.pairs, ROUTES)
    explain = work / "explain"
    compiler = args.compiler.resolve()
    files = build(work, "split", compiler, sources, explain=explain)
    runtime, = [r for line in explain.read_text().splitlines()
                if (r := json.loads(line))["scope"] == "runtime"]
    names = function_names(compiler, sources, work / "lazy.mjs", runtime["symbols"])
    dest = work / "split"
    paths = {f.stem: f for f in dest.rglob("*.wasm")}
    chunks = {int(k) for k in paths if k != "app"}
    sizes = body_sizes(paths)
    config = (dest / "config.capnp").read_text()
    (dest / "trace.capnp").write_text(config.replace(
        "services =", 'v8Flags = ["--trace-wasm-compilation-times"], services ='))
    traces = []
    workerd = args.workerd.resolve()
    for _ in range(args.trials):
        with tempfile.TemporaryFile() as log:
            trial(workerd, dest, chunks, expected[:2*args.early], False, ROUTES,
                  config="trace.capnp", stdout=log)
            log.seek(0)
            traces.append(trace_rows(log.read().decode(), sizes))
    optimized = set().union(*traces)
    # Keep zero-hit arms in the profile. A successful split can also
    # leave the original function below the optimization threshold.
    labels, definitions = function_labels(runtime, sizes)
    targets = optimized.union(definitions.values())
    sites = []
    if args.exits:
        mod, _, i = args.exits.partition("#")
        if not i.isdecimal() or str(int(i)) != i or int(i) not in sizes.get(mod, {}):
            raise ValueError(f"Unknown function {args.exits}")
        targets.add((mod, int(i)))
    rows = counters(dest, workerd, chunks, expected, paths, targets, args.exits, sites)
    for site in sites:
        site["calls"] = [r.get(site["name"], 0) for r in rows]
    functions = []
    unoptimized = []
    for mod, i in sorted(targets):
        name = f"{mod}#{i}"
        symbol = labels[mod, i]
        source = source_name(symbol, names)
        calls = [r.get(name, 0) for r in rows]
        events = [t.get((mod, i), []) for t in traces]
        times = [sum(us for us, _ in trial) for trial in events]
        group = functions if (mod, i) in optimized else unoptimized
        group.append(dict(name=name, symbol=symbol, source=source, bytes=sizes[mod][i],
                          events=events, median_us=median(times), calls=calls))
    functions.sort(key=lambda f: -f["median_us"])
    print("module#id  symbol                   median us   bytes    init   early  later Flight   later HTML  JS name")
    for f in functions[:20]:
        calls = f["calls"]
        later = calls[1+2*args.early:]
        print(f"{f['name']:10} {f['symbol'] or '-':24} {f['median_us']:9g} {f['bytes']:7} "
              f"{calls[0]:7} {sum(calls[1:1+2*args.early]):7} {sum(later[::2]):13} {sum(later[1::2]):12}  {f['source'] or ''}")
    return dict(files=files, compiler=run(compiler, "version").decode().strip(),
                workerd=run(workerd, "--version").decode().strip(), cpus=sorted(os.sched_getaffinity(0)),
                pairs=args.pairs, early=args.early, trials=args.trials, functions=functions,
                unoptimized=unoptimized, exits=sites)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", required=True, type=Path)
    parser.add_argument("--workerd", required=True, type=Path)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--early", type=int, default=5, help="Pairs per compilation trace")
    parser.add_argument("--pairs", type=int, default=60, help="Pairs in the counter run")
    parser.add_argument("--exits", help="Count if/else entries, br, br_if, return and throw sites in MODULE#INDEX")
    parser.add_argument("--trials", type=int, default=5)
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    if not 0 < args.early < args.pairs or args.trials < 1:
        parser.error("Use positive counts and leave at least one pair after the early window")
    with tempfile.TemporaryDirectory() as tmp:
        args.json.write_text(json.dumps(profile(args, Path(tmp))) + "\n")
