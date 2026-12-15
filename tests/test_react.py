"""Run DD's production Vite worker through the public compiler and embedding APIs.

The same serial test host and unmodified DD web API sources run on Node and
Scriptw. Node supplies expected results only. No renderer runs in the host.
"""
import argparse
import json
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
SCRIPTW = ROOT / "build/bin/scriptw"
FIXTURES = ROOT / "tests/fixtures/edge"
sys.path.insert(0, str(ROOT / "scripts"))
from scriptw_embed import Linker

ROUTES = ("/projects/runtime.rsc", "/projects/runtime")


def run(*cmd):
    return subprocess.run(cmd, check=True, stdout=subprocess.PIPE, timeout=120).stdout


def compare(actual, expected, index):
    status, content_type, count, body = json.loads(actual)
    flight = index % 2 == 0
    mime = "text/x-component" if flight else "text/html"
    if status != 200 or not content_type.startswith(mime) or int(count) != index + 1:
        raise AssertionError((status, content_type, count))
    if "Runtime valley print" not in body or (not flight and "self.__FLIGHT_DATA" not in body):
        raise AssertionError("Missing server-rendered product or hydration payload")
    # The loader prints its elapsed time both in markup and in the Flight model.
    def normalized(response):
        return re.sub(r"\b\d+ ms\b", "<elapsed>", response)

    if normalized(actual) != normalized(expected):
        a, b = normalized(actual), normalized(expected)
        offset = next((i for i in range(min(len(a), len(b))) if a[i] != b[i]), min(len(a), len(b)))
        raise AssertionError(f"Response {index} differs at {offset}: {a[offset:offset+100]!r} vs {b[offset:offset+100]!r}")


def verify(dd, worker, rounds, work):
    shutil.copyfile(worker, work / "worker.mjs")
    shutil.copyfile(FIXTURES / "request.mjs", work / "request.mjs")
    host = [FIXTURES / "host.mjs", dd / "src/dd_url.js", dd / "src/dd_web_runtime.js"]
    # Preserve module semantics in Node even when the DD checkout uses CJS.
    node = ["node"]
    bootstrap = work / "reference.mjs"
    bootstrap.write_text("delete globalThis.crypto; globalThis.print = console.log;\n")
    node.extend(["--import", bootstrap])
    flags = []
    for path in host:
        target = work / (path.stem + ".mjs")
        shutil.copyfile(path, target)
        node.extend(["--import", target])
        flags.extend(["--preload", path])

    entry = work / "run.mjs"
    entry.write_text('import {render} from "./request.mjs";\n'
                     'async function run() { for (const path of ' + json.dumps(ROUTES) +
                     ') print(await render(path)); }\nrun().catch(e=>{throw e});\n')
    reference = work / "expected.mjs"
    reference.write_text('import {render} from "./request.mjs";\n'
                         f'for (let i=0;i<{rounds};i++) for (const path of {json.dumps(ROUTES)}) '
                         'print(await render(path));\n')
    expected = run(*node, reference).decode().rstrip("\n").split("\n")
    if len(expected) != rounds * len(ROUTES):
        raise AssertionError("Incorrect number of reference responses")

    for runner in ("wtime-aot", "node"):
        actual = run(SCRIPTW, "run", "--runner", runner, *flags, entry).decode().rstrip("\n").split("\n")
        if len(actual) != len(ROUTES):
            raise AssertionError((runner, len(actual)))
        for i, response in enumerate(actual):
            compare(response, expected[i], i)
        print(f"{runner} WASI passed both routes")

    # Exercise optional native codecs through the regular typed host registry.
    options = ["--link", FIXTURES / "codec.json", "--preload", FIXTURES / "codec.mjs",
               *flags, work / "request.mjs"]
    wasm = work / "app.wasm"
    library = work / "app.so"
    for cmd, output in [(("build", "embedded"), wasm), (("precompile", "--embedded"), library)]:
        start = time.perf_counter()
        run(SCRIPTW, *cmd, *options, "-o", output)
        print(f"{output.name} {output.stat().st_size} bytes, {(time.perf_counter()-start)*1000:.1f} ms")
    linker = Linker()
    linker.define("edge:codec", "encode", lambda value: value.encode("utf-16-le", "surrogatepass")
                  .decode("utf-16-le", "replace").encode())
    linker.define("edge:codec", "decode", lambda data: data.decode(errors="replace"))
    timings = {path: [] for path in ROUTES}
    with linker.link(library).instantiate() as instance:
        for i, reference_response in enumerate(expected):
            path = ROUTES[i % len(ROUTES)]
            start = time.perf_counter_ns()
            response = instance.call("render", path)
            elapsed = (time.perf_counter_ns() - start) / 1e6
            compare(response, reference_response, i)
            if i >= len(ROUTES):
                timings[path].append(elapsed)
        print(f"{len(expected)} embedded responses matched, {instance.memory_bytes} bytes of linear memory")
    for path, samples in timings.items():
        print(f"{path} warm median {statistics.median(samples):.3f} ms")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", required=True, type=Path, help="DD Goose checkout")
    parser.add_argument("--worker", type=Path, help="Built Vite RSC worker.js")
    parser.add_argument("--rounds", default=8, type=int)
    args = parser.parse_args()
    if args.rounds < 2:
        parser.error("Use at least two rounds to measure warm renders")
    bundle = args.worker or args.dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    with tempfile.TemporaryDirectory() as tmp:
        verify(args.dd.resolve(), bundle.resolve(), args.rounds, Path(tmp))
