"""Measure repeated loop checkpoints on a split React Worker, separately from timing."""
import argparse
import json
from pathlib import Path
import re
import tempfile

from bench_split_worker import build, reference_requests
from profile_worker_functions import body_sizes, function_names, read_counters
from test_react import FIXTURES, ROUTES, SCRIPTW, run


def checkpoints(lines):
    # WABT's flat format, for ordinary bodies emitted by w_gc_checkpoint_slots.
    # Match the budget guard before counting the receiver and the JS locals.
    ops = [line.strip().split(" ;;")[0].strip() for line in lines]
    for guard, op in enumerate(ops):
        if op != "if" or ops[guard-3:guard] != ["i64.const 2097152", "i64.ge_s", "i32.and"]:
            continue
        end = ops.index("end", guard + 1)
        loads = [s for s in ops[guard+3:end] if s.startswith("local.get ")]
        if (not ops[guard+1].startswith("local.get ") or not ops[guard+2].startswith("global.set ")
                or not loads or loads[0] != "local.get 1" or not ops[end-5].startswith("call ")):
            raise ValueError("Unexpected GC checkpoint layout")
        yield guard, len(loads) - 1


def instrument(path, table, runtime, names, records, force):
    mod = path.stem
    shift = 0 if mod == "app" else runtime["chunk_first"][mod] - min(table)
    first_arm = max(table) + 1 - len(runtime.get("chunk_arms", {}).get(mod, []))
    symbols = {i: k for k, i in runtime["symbols"].items() if i >= 0}
    resumable = set(runtime["resumable"])
    declarations = []

    def counter(key):
        declarations.append(f'(global $hit_{key} (export "hit_{key}") (mut i64) (i64.const 0))')
        return f"global.get $hit_{key} i64.const 1 i64.add global.set $hit_{key}"

    def replace(match):
        i = int(match[1])
        symbol = symbols.get(i + shift, "")
        if i >= first_arm or i + shift in resumable or not symbol.startswith(("js.", "js_fast.")):
            return match[0]
        lines = match[0].splitlines()
        sites = list(checkpoints(lines))
        if len(sites) < 2:
            return match[0]
        key = f"{mod}#{i}"
        records[key] = dict(symbol=symbol, source=names[int(symbol.split(".")[1])],
                            size=table[i], roots=[n for _, n in sites])
        entry = int(lines[1].strip().startswith("(local "))
        lines[entry] += "\n" + counter(key)
        for n, (guard, _) in enumerate(sites):
            # Leave the checkpoint condition on the stack while counting.
            lines[guard-1] += "\n" + counter(f"{key}.checks.{n}")
            if force:
                flag = f"$once_{key}_{n}"
                declarations.append(f"(global {flag} (mut i32) (i32.const 1))")
                lines[guard-1] += f"\nglobal.get {flag} i32.or i32.const 0 global.set {flag}"
            lines[guard] += "\n" + counter(f"{key}.gc.{n}")
        return "\n".join(lines)

    wat = run("wasm2wat", path).decode()
    wat = re.sub(r"^  \(func \(;(\d+);\).*?(?=\n  \(|\)\s*\Z)", replace, wat, flags=re.M | re.S)
    if declarations:
        out = path.with_suffix(".wat")
        out.write_text(wat[:wat.rindex(")")] + "\n".join(declarations) + ")\n")
        run("wat2wasm", out, "-o", path)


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
    records = {}
    for mod, table in body_sizes(paths).items():
        instrument(paths[mod], table, runtime, names, records, args.force_once)
    if not records:
        raise ValueError("No repeated checkpoints found, check the Wasm guard layout")
    chunks = {int(k) for k in paths if k != "app"}
    rows = read_counters(dest, args.workerd.resolve(), chunks, expected)
    print("module#id   bytes  loops  roots   entries     checks    GC  JS name")
    for key, r in sorted(records.items(), key=lambda item: -sum(item[1]["roots"])):
        r["calls"] = [row.get(key, 0) for row in rows]
        for field in ("checks", "gc"):
            r[field] = [sum(row.get(f"{key}.{field}.{n}", 0) for row in rows) for n in range(len(r["roots"]))]
        for checks, taken in zip(r["checks"], r["gc"], strict=True):
            if taken > checks or (args.force_once and checks and not taken):
                raise ValueError(f"Inconsistent checkpoint counters for {key}")
        print(f"{key:10} {r['size']:6} {len(r['roots']):6} {sum(r['roots']):6} "
              f"{sum(r['calls']):9} {sum(r['checks']):10} {sum(r['gc']):5}  {r['source']}")
    if not any(sum(r["checks"]) for r in records.values()):
        raise ValueError("No checkpoint executions observed on this route")
    return dict(files=files, pairs=args.pairs, force_once=args.force_once, functions=records)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", required=True, type=Path)
    parser.add_argument("--workerd", required=True, type=Path)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--pairs", type=int, default=20)
    parser.add_argument("--force-once", action="store_true", help="Take each reached GC guard on first visit")
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    if args.pairs < 1:
        parser.error("Use a positive pair count")
    with tempfile.TemporaryDirectory() as tmp:
        args.json.write_text(json.dumps(profile(args, Path(tmp))) + "\n")
