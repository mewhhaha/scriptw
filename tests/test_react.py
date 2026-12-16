"""Run DD's production Vite worker through the public compiler and embedding APIs.

The same serial test host and unmodified DD web API sources run on Node and
Scriptw. Node supplies expected results only. No renderer runs in the host.
"""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import re
import resource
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


def compare(actual, expected, index, path):
    status, content_type, count, body = json.loads(actual)
    flight = path.endswith(".rsc")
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


def child_cpu():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def report(label, samples):
    wall, cpu = map(statistics.median, zip(*samples))
    print(f"{label} median {wall * 1000:.3f} ms wall, {cpu * 1000:.3f} ms CPU")


def codec_argument(parser):
    parser.add_argument("--codec", choices=("wasm", "host"), default="wasm",
                        help="Use compiled UTF-8 or link Python callbacks in the embedded worker")


def prepare(dd, worker, rounds, work, routes=ROUTES, *, codec="wasm"):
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
                     'async function run() { for (const path of ' + json.dumps(routes) +
                     ') print(await render(path)); }\nrun().catch(e=>{throw e});\n')
    reference = work / "expected.mjs"
    reference.write_text('import {render} from "./request.mjs";\n'
                         f'for (let i=0;i<{rounds};i++) for (const path of {json.dumps(routes)}) '
                         'print(await render(path));\n')
    expected = run(*node, reference).decode().rstrip("\n").split("\n")
    if len(expected) != rounds * len(routes):
        raise AssertionError("Incorrect number of reference responses")

    if codec == "wasm":
        flags = ["--preload", FIXTURES / "utf8.mjs", *flags]
    for runner in ("wtime-aot", "node"):
        actual = run(SCRIPTW, "run", "--runner", runner, *flags, entry).decode().rstrip("\n").split("\n")
        if len(actual) != len(routes):
            raise AssertionError((runner, len(actual)))
        for i, response in enumerate(actual):
            compare(response, expected[i], i, routes[i])
        print(f"{runner} WASI passed " + ", ".join(routes))

    if codec == "wasm":
        return expected, [*flags, work / "request.mjs"], Linker()

    # Exercise optional native codecs through the regular typed host registry.
    options = ["--link", FIXTURES / "codec.json", "--preload", FIXTURES / "codec.mjs",
               *flags, work / "request.mjs"]
    linker = Linker()
    linker.define("edge:codec", "encode", lambda value: value.encode("utf-16-le", "surrogatepass")
                  .decode("utf-16-le", "replace").encode())
    linker.define("edge:codec", "decode", lambda data: data.decode(errors="replace"))
    return expected, options, linker


def verify(dd, worker, rounds, work, previous, build_rounds, codec):
    expected, options, linker = prepare(dd, worker, rounds, work, codec=codec)
    tools = [("current", SCRIPTW)]
    if previous:
        tools.insert(0, ("previous", previous.resolve()))
    builds = {}
    # Interleave builds, excluding one warmup pair for repeated measurements.
    warmup = int(build_rounds > 1)
    for i in range(build_rounds + warmup):
        for name, tool in (tools if i % 2 == 0 else reversed(tools)):
            for cmd, ext in [(("build", "embedded"), ".wasm"), (("precompile", "--embedded"), ".so")]:
                output = work / (name + ext)
                cpu = child_cpu()
                start = time.perf_counter()
                run(tool, *cmd, *options, "-o", output)
                wall = time.perf_counter() - start
                if i >= warmup:
                    builds.setdefault(output, []).append((wall, child_cpu() - cpu))
    for output, samples in builds.items():
        report(f"{output.name} {output.stat().st_size} bytes", samples)

    with ExitStack() as stack:
        instances = {name: stack.enter_context(linker.link(work / (name + ".so")).instantiate())
                     for name, _ in tools}
        timings = {(name, path): [] for name in instances for path in ROUTES}
        for i, reference_response in enumerate(expected):
            turn, route = divmod(i, len(ROUTES))
            path = ROUTES[route]
            # Both instances see the same ordered sequence of requests.
            for name in (instances if turn % 2 == 0 else reversed(instances)):
                instance = instances[name]
                cpu = time.process_time()
                start = time.perf_counter()
                response = instance.call("render", path)
                wall = time.perf_counter() - start
                elapsed = time.process_time() - cpu
                compare(response, reference_response, i, path)
                if turn:
                    timings[name, path].append((wall, elapsed))
        for name, instance in instances.items():
            print(f"{name} {len(expected)} embedded responses matched, "
                  f"{instance.memory_bytes} bytes of linear memory")
            for path in ROUTES:
                report(f"{name} {path} warm", timings[name, path])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", required=True, type=Path, help="DD Goose checkout")
    parser.add_argument("--worker", type=Path, help="Built Vite RSC worker.js")
    parser.add_argument("--rounds", default=8, type=int)
    parser.add_argument("--previous", type=Path, help="Also measure a compatible scriptw CLI")
    parser.add_argument("--build-rounds", default=1, type=int)
    codec_argument(parser)
    args = parser.parse_args()
    if args.build_rounds < 1:
        parser.error("Use at least one build round")
    if args.rounds < 2:
        parser.error("Use at least two rounds to measure warm renders")
    bundle = args.worker or args.dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    with tempfile.TemporaryDirectory() as tmp:
        verify(args.dd.resolve(), bundle.resolve(), args.rounds, Path(tmp), args.previous, args.build_rounds, args.codec)
