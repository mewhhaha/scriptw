"""Correlate per-response GC work, compilation completions and CPU in a split Worker."""

import argparse
from contextlib import ExitStack, closing
import json
import os
from pathlib import Path
import tempfile

from bench_split_worker import build, reference_requests, response_steps, sha
from bench_worker_tiers import orders
from profile_gc_refills import function_span
from test_react import FIXTURES, ROUTES, run


def instrument(dest, explain):
    symbols = next(json.loads(line)["symbols"] for line in explain.read_text().splitlines() if '"symbols"' in line)
    if symbols.get("gc_resume", -1) < 0:
        raise ValueError("Both builds must use the incremental marking prototype")
    wasm = dest / "app.wasm"
    wat = run("wasm2wat", wasm).decode()
    start, end = function_span(wat, symbols["gc_resume"])
    pos = wat.index("local.get 0", start, end)
    wat = wat[:pos] + "global.get $resumes i32.const 1 i32.add global.set $resumes\n    " + wat[pos:]
    pos = wat.index('  (export "memory"')
    source = dest / "probe.wat"
    source.write_text(wat[:pos] + '(global $resumes (export "resumes") (mut i32) (i32.const 0))\n' + wat[pos:])
    run("wat2wasm", source, "-o", wasm)

    host = dest / "host.mjs"
    js = host.read_text()
    before = "const ptr = e.scriptw_reserve"
    after = 'const headers = {'
    if js.count(before) != 1 or js.count(after) != 1:
        raise ValueError("Unexpected Worker fixture")
    host.write_text(js.replace(before, "const gc = e.scriptw_gc_count(), slices = e.resumes.value;\n    " + before)
                     .replace(after, after + '"x-gc": String(e.scriptw_gc_count() - gc), '
                              '"x-resumes": String(e.resumes.value - slices), '))
    return {"wasm": sha(wasm), "host": sha(host)}


def stream(stack, workerd, dest, chunks, expected, mode):
    output = stack.enter_context(tempfile.TemporaryFile())
    errors = stack.enter_context(tempfile.TemporaryFile())
    pos = 0

    def observe(response):
        nonlocal pos
        # The file is line-buffered. Attribute only complete events observed
        # since the last response, including work between turns.
        size = os.fstat(output.fileno()).st_size
        data = os.pread(output.fileno(), size - pos, pos) if size > pos else b""
        data = data[:data.rfind(b"\n") + 1]
        pos += len(data)
        return [int(response.getheader("x-gc")), int(response.getheader("x-resumes")),
                data.count(b"using Liftoff,"), data.count(b"using TurboFan,")]

    config = "config.capnp"
    if mode != "default":
        flags = ["--trace-wasm-compilation-times"]
        if mode == "baseline":
            flags.append("--liftoff-only")
        text = (dest / config).read_text()
        config = "probe.capnp"
        (dest / config).write_text(text.replace("services =", f"v8Flags = {json.dumps(flags)}, services ="))
    steps = response_steps(workerd, dest, chunks, expected, False, ROUTES, threads=True, interleave=True,
                           stdout=output, stderr=errors, config=config, observe=observe,
                           line_buffered=mode != "default")
    return stack.enter_context(closing(steps)), errors


def measure(args, work):
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [FIXTURES / "utf8.mjs", FIXTURES / "host.mjs", dd / "src/dd_url.js", dd / "src/dd_web_runtime.js"]
    expected = reference_requests(work, worker, sources, args.pairs, ROUTES)
    report = dict(cpus=sorted(os.sched_getaffinity(0)), workerd=sha(args.workerd.resolve()), routes=ROUTES,
                  pairs=args.pairs, trials=args.trials, inputs={p.name: sha(p) for p in [worker, *sources]},
                  columns=["wall_ns", "cpu_ns", "main_ns", "collections", "resumes", "liftoff", "turbofan"],
                  builds={}, samples=[])
    chunks = {}
    for key, compiler in [("previous", args.previous), ("split", args.compiler)]:
        explain = work / (key + ".log")
        files = build(work, key, compiler.resolve(), sources, explain=explain)
        chunks[key] = {int(Path(f).stem) for f in files if f != "app.wasm"}
        report["builds"][key] = dict(files=files, probe=instrument(work / key, explain))
    for i, order in enumerate(orders(["default", "trace", "baseline"], args.trials)):
        trial = {}
        for mode in order:
            with ExitStack() as stack:
                names = list(chunks)[::1 if i % 2 == 0 else -1]
                streams = {k: stream(stack, args.workerd.resolve(), work / k, chunks[k], expected, mode)
                           for k in names}
                rows = {k: [] for k in names}
                for turn in orders(names, args.pairs):
                    for key in turn:
                        rows[key].extend([next(streams[key][0]), next(streams[key][0])])
                for key, (steps, errors) in streams.items():
                    if next(steps, None) is not None:
                        raise AssertionError("Extra response")
                    errors.seek(0)
                    for line in errors.read().decode().splitlines():
                        if "bootstrap compile cache failed its compatibility check" not in line:
                            raise RuntimeError(line)
                    if mode != "default" and (not sum(r[5] for r in rows[key]) or
                                              bool(sum(r[6] for r in rows[key])) != (mode == "trace")):
                        raise AssertionError("Unexpected compilation events")
                    trial[key + "/" + mode] = rows[key]
        report["samples"].append(trial)
        args.json.write_text(json.dumps(report) + "\n")
        print(f"Checked trial {i+1}/{args.trials}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("dd", "workerd", "previous", "compiler", "json"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--pairs", type=int, default=160)
    parser.add_argument("--trials", type=int, default=6)
    args = parser.parse_args()
    if args.trials < 1 or args.pairs < 1:
        parser.error("Use positive trial and pair counts")
    with tempfile.TemporaryDirectory() as tmp:
        measure(args, Path(tmp))
