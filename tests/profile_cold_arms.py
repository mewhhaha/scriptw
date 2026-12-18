"""Measure if/else arm entries in an exact split Wasm chunk, outside timed trials."""

import argparse
import json
import re
import tempfile
from pathlib import Path

from bench_split_worker import build, reference_requests, sha
from profile_worker_functions import read_counters
from test_react import FIXTURES, ROUTES, run


def functions(wat, targets):
    bodies = {}
    for match in re.finditer(r"^  \(func \(;(\d+);\).*?(?=\n  \(\S|\Z)", wat, re.MULTILINE | re.DOTALL):
        fid = int(match[1])
        if fid in targets:
            bodies[fid] = match[0]
    if set(bodies) != set(targets):
        raise ValueError(f"Unknown indices {set(targets) - set(bodies)}")
    return bodies


def arms(lines):
    opened = {}
    for i, line in enumerate(lines):
        op = line.strip().split()[0].rstrip(")")
        depth = len(line) - len(line.lstrip())
        if op in ("else", "end") and depth in opened:
            start = opened.pop(depth)
            yield start, i
        if op in ("if", "else"):
            opened[depth] = i


def assemble(path, wat, additions):
    out = path.with_suffix(".wat")
    out.write_text(wat[: wat.rindex(")")] + "\n".join(additions) + ")\n")
    run("wat2wasm", out, "-o", path)


def probe(args, work):
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [FIXTURES / "utf8.mjs", FIXTURES / "host.mjs", dd / "src/dd_url.js", dd / "src/dd_web_runtime.js"]
    expected = reference_requests(work, worker, sources, args.pairs, ROUTES)
    files = build(work, "split", args.compiler.resolve(), sources)
    dest = work / "split"
    chunks = {int(Path(k).stem) for k in files if k != "app.wasm"}
    path = dest / "app.wasm.chunks" / f"{args.chunk}.wasm"
    wat = run("wasm2wat", path).decode()
    data = {
        "chunk": args.chunk,
        "sha256": sha(path),
        "wabt": run("wasm2wat", "--version").decode().strip(),
        "pairs": args.pairs,
        "routes": ROUTES,
        "targets": args.targets,
        "sites": {},
    }
    declarations = []
    for fid, body in functions(wat, args.targets).items():
        lines = body.splitlines()
        for start, end in arms(lines):
            if end - start - 1 < args.minimum:
                continue
            key = f"{fid}.{start}"
            data["sites"][key] = {"end": end}
            name = "hit_" + key
            declarations.append(f'(global ${name} (export "{name}") (mut i64) (i64.const 0))')
            lines[start] += f"\n    global.get ${name} i64.const 1 i64.add global.set ${name}"
        wat = wat.replace(body, "\n".join(lines))
    assemble(path, wat, declarations)
    rows = read_counters(dest, args.workerd.resolve(), chunks, expected)
    for key, site in data["sites"].items():
        site["hits"] = [
            rows[0].get(key, 0),
            *(sum(r.get(key, 0) for r in rows[i :: len(ROUTES)]) for i in range(1, len(ROUTES) + 1)),
        ]
    args.json.write_text(json.dumps(data) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("dd", "workerd", "compiler", "json"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--chunk", required=True, type=int)
    parser.add_argument("--targets", nargs="+", required=True, type=int)
    parser.add_argument("--pairs", type=int, default=160)
    parser.add_argument("--minimum", type=int, default=24)
    with tempfile.TemporaryDirectory() as tmp:
        probe(parser.parse_args(), Path(tmp))
