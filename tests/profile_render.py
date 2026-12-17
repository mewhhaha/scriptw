"""Sample warm split Wasm in workerd. Count calls and allocation bytes separately."""

import argparse
import json
import re
import selectors
import socket
import subprocess
import tempfile
from collections import Counter
from http.client import HTTPConnection
from pathlib import Path

from bench_split_worker import build, reference_requests, sha
from profile_render_counts import measure_counts
from profile_worker_functions import body_sizes, function_names
from test_react import FIXTURES, ROUTES, SCRIPTW, compare, run


def labels(runtime, names, sizes):
    # Chunk definitions have module-local indices. Outlined arms at the
    # tail have separately assigned indices in the entry module.
    symbols = {i: k for k, i in runtime["symbols"].items() if i >= 0}
    result = {}
    for mod, table in sizes.items():
        shift = 0 if mod == "app" else runtime["chunk_first"][mod] - min(table)
        arms = runtime.get("chunk_arms", {}).get(mod, [])
        first = max(table) + 1 - len(arms)
        for i in table:
            index = arms[i - first] if i >= first else i + shift
            key = f"{mod}#{i}"
            symbol = symbols.get(index, key)
            match = re.fullmatch(r"(?:js|js_fast|guard|arm)\.(\d+)(?:\.\d+)?", symbol)
            if match:
                symbol += ":" + names[int(match[1])]
            result[key] = symbol
    return result


def summarize(nodes, symbols):
    # Keep one stack per sampled leaf, including its nearest JS callers.
    # A recursive caller can occur repeatedly on the same stack.
    parents = {child: row["id"] for row in nodes for child in row.get("children", [])}
    keys = {}
    for row in nodes:
        frame = row["callFrame"]
        match = re.fullmatch(r"wasm-function\[(\d+)\]", frame["functionName"])
        if match:
            key = f"{Path(frame['url']).stem}#{match[1]}"
            if key not in symbols:
                raise ValueError(f"Unknown Wasm frame: {key}")
            keys[row["id"]] = key
    stacks = Counter()
    outside = 0
    for row in nodes:
        i = row["id"]
        hits = row.get("hitCount", 0)
        if i not in keys:
            outside += hits
        elif hits:
            stack = []
            while i is not None:
                if i in keys:
                    stack.append(keys[i])
                i = parents.get(i)
            stacks[tuple(stack)] += hits
    if not stacks:
        raise ValueError("No Wasm CPU samples")
    return {
        "outside": outside,
        "stacks": [[hits, *stack] for stack, hits in stacks.most_common()],
    }


def sample(dest, exe, expected, warm, blocks, interval, symbols):
    with socket.socket() as inspector:
        inspector.bind(("127.0.0.1", 0))
        port = inspector.getsockname()[1]
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        sock.listen()
        conn = HTTPConnection(*sock.getsockname(), timeout=30)
        fd = sock.fileno()
        proc = subprocess.Popen(
            [
                exe,
                "serve",
                "config.capnp",
                "-S",
                f"http={fd}",
                "-i",
                f"127.0.0.1:{port}",
            ],
            cwd=dest,
            pass_fds=(fd,),
        )

    def request(path, i):
        conn.request("GET", path)
        resp = conn.getresponse()
        data = [
            resp.status,
            resp.getheader("content-type"),
            resp.getheader("x-memory-count"),
            resp.read().decode(),
        ]
        compare(
            json.dumps(data, ensure_ascii=False, separators=(",", ":")),
            expected[i],
            i,
            path,
        )

    result = []
    try:
        for i, path in enumerate(warm):
            request(path, i)
        i = len(warm)
        client = subprocess.Popen(
            ["node", FIXTURES / "profile-render.cjs", str(port), str(interval)],
            cwd=dest,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        )
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(client.stdout, selectors.EVENT_READ)

                def command(value):
                    if value:
                        print(value, file=client.stdin, flush=True)
                    if not selector.select(30) or client.stdout.readline().strip() != (
                        "ok" if value else "ready"
                    ):
                        raise RuntimeError(f"Profiler failed at {value or 'startup'}")

                command(None)
                for j, paths in enumerate(blocks):
                    command("start")
                    for path in paths:
                        request(path, i)
                        i += 1
                    command("stop")
                    nodes = json.loads((dest / f"cpu-{j}.json").read_text())
                    result.append({"route": paths[0], **summarize(nodes, symbols)})
        finally:
            client.stdin.close()
            try:
                client.wait(timeout=10)
            except subprocess.TimeoutExpired:
                client.kill()
                client.wait()
    finally:
        conn.close()
        proc.terminate()
        proc.wait(timeout=15)
    return result


def split_gc_phases(path, collect, symbols):
    """Expose indexing and sweeping separately to the sampling profiler."""
    wat = run("wasm2wat", path).decode()
    start = wat.index(f"  (func (;{collect};)")
    end = wat.index("\n  (", start)
    body = wat[start:end]
    # The embedded collector indexes after clearing caches, traces from
    # roots, then resets the bins before sweeping. Keep its local numbering.
    a = re.search(
        r"^    global.get \d+\n    local.tee 3\n    global.set \d+", body, re.MULTILINE
    ).start()
    b = re.search(r"^    global.get \d+\n    if ", body[a:], re.MULTILINE).start() + a
    i = re.search(
        r"^    i32.const \d+\n    i32.const 0\n    i32.const \d+\n    memory.fill\n    local.get 11",
        body,
        re.MULTILINE,
    ).start()
    j = (
        re.search(
            r"^    i32.const 0\n    global.set \d+\n    block \(result i64",
            body[i:],
            re.MULTILINE,
        ).start()
        + i
    )
    last = max(int(k) for k in re.findall(r"^  \(func \(;(\d+);", wat, re.MULTILINE))
    # Index returns the initial live end. Sweep takes live end and trace base.
    helpers = (
        "(func $gc_index (result i32) (local i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i64)\n"
        + body[a:b]
        + " local.get 5)\n"
    )
    helpers += (
        "(func $gc_sweep (param i32 i32) (local i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i64) local.get 0 local.set 5 local.get 1 local.set 11\n"
        + body[i:j]
        + ")\n"
    )
    symbols[f"app#{last + 1}"] = "gc_index"
    symbols[f"app#{last + 2}"] = "gc_sweep"
    body = (
        body[:a]
        + "    call $gc_index local.set 5\n"
        + body[b:i]
        + "    local.get 5 local.get 11 call $gc_sweep\n"
        + body[j:]
    )
    wat = wat[:start] + body + wat[end:]
    out = path.with_suffix(".wat")
    out.write_text(wat[: wat.rindex(")")] + helpers + ")")
    run("wat2wasm", out, "-o", path)


def profile(args, work):
    dd = args.dd.resolve()
    exe = args.workerd.resolve()
    compiler = args.compiler.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [
        FIXTURES / "utf8.mjs",
        FIXTURES / "host.mjs",
        dd / "src/dd_url.js",
        dd / "src/dd_web_runtime.js",
    ]
    expected = reference_requests(work, worker, sources, args.pairs, ROUTES)
    explain = work / "explain"
    files = build(work, "split", compiler, sources, explain=explain)
    (runtime,) = (
        r
        for line in explain.read_text().splitlines()
        if (r := json.loads(line))["scope"] == "runtime"
    )
    names = function_names(compiler, sources, work / "lazy.mjs", runtime["symbols"])
    dest = work / "split"
    paths = {f.stem: f for f in dest.rglob("*.wasm")}
    symbols = labels(runtime, names, body_sizes(paths))
    if args.gc_phases:
        split_gc_phases(paths["app"], runtime["symbols"]["gc_collect"], symbols)
    runs = []
    warm = list(ROUTES) * args.warmups
    for trial, interval in enumerate(args.intervals):
        blocks = [[ROUTES[(j + trial) % 2]] * args.requests for j in range(4)]
        with tempfile.TemporaryDirectory() as tmp:
            oracle = reference_requests(
                Path(tmp),
                worker,
                sources,
                1,
                warm + [path for block in blocks for path in block],
            )
        runs.append(
            {
                "interval": interval,
                "blocks": sample(dest, exe, oracle, warm, blocks, interval, symbols),
            }
        )
    counts = measure_counts(dest, paths, exe, expected, runtime["symbols"])
    return {
        "files": files,
        "worker": sha(worker),
        "workerd": run(exe, "--version").decode().strip(),
        "warmups": args.warmups,
        "requests": args.requests,
        "symbols": symbols,
        "runs": runs,
        "counts": counts,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--workerd", type=Path, required=True)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument(
        "--gc-phases",
        action="store_true",
        help="Sample GC index and sweep helpers separately in a temporary module",
    )
    parser.add_argument("--warmups", type=int, default=80)
    parser.add_argument("--requests", type=int, default=300)
    parser.add_argument("--intervals", type=int, nargs="+", default=[93, 137, 211])
    parser.add_argument(
        "--pairs", type=int, default=20, help="Pairs in the separate instrumented pass"
    )
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    if min(args.warmups, args.requests, args.pairs, *args.intervals) < 1:
        parser.error("Use positive counts and sampling intervals")
    with tempfile.TemporaryDirectory() as tmp:
        report = profile(args, Path(tmp))
        args.json.write_text(json.dumps(report) + "\n")
