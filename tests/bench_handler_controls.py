"""Diagnostic controls for the archived warm handlers. These depend on the fixture inputs."""
import argparse
import json
import os
from pathlib import Path
import resource
import statistics
import subprocess as sp
import tempfile

from bench_peers import ROOT, NODE, cases, digest, run, split


def variants(source, router, request_path=False):
    yield "original", source
    # The fixture has eight cyclic input orders. Reusing these objects is
    # valid only because the two handlers leave the request records untouched.
    start = source.index("  const routes = [" if router else "  const inputs = [")
    end = source.index("  return summarize(requests, handle);", start)
    cached = ("function prepare(seed) {\n" + source[start:end] + "  return requests;\n}\n"
              "const pool = []; for (let i=0; i<8; i++) pool.push(prepare(i));\n"
              + source[:start] + "  const requests = pool[seed % 8];\n" + source[end:])
    yield "prebuilt_requests", cached
    if request_path:
        # These fixtures always produce 64 requests. Interleaving their
        # handlers with the initializers is a diagnostic only. Arbitrary JS
        # can observe the changed order and exception timing.
        close = " });\n  }\n  return summarize(requests, handle);"
        if source.count(close) != 1 or source.count("requests.push({") != 1:
            raise ValueError("Unexpected request producer")
        fused = source.replace("const requests = [];", "const responses = [];")
        fused = fused.replace("requests.push({", "responses.push(handle({")
        yield "fused", fused.replace(close, " }));\n  }\n  return {requests:64,responses};")
        return
    if router:
        body = '"茶 & <cake> " + i'
        yield "index_text", ('const digits=[]; for (let i=0;i<64;i++) digits.push(String(i));\n'
                             + source.replace(body, '"茶 & <cake> " + digits[i]'))
        yield "prebuilt_bodies", ('const bodies=[]; for (let i=0;i<64;i++) bodies.push(' + body + ');\n'
                                  + source.replace(body, 'bodies[i]'))
        # No root route occurs in these eight inputs.
        yield "omit_length", source.replace('path.length > 1 && ', '')
        p0 = cached.index("  let path = request.path")
        p1 = cached.index('  if (path === "/health")')
        normalized = cached.replace("    requests.push({ method: route[0]",
                                    cached[p0:p1].replace('request.path', 'route[1]')
                                    + '    requests.push({ normalized: path, method: route[0]')
        normalized = normalized.replace(cached[p0:p1], '  let path = request.normalized;\n')
        yield "normalized", normalized
        parts = normalized.replace("normalized: path,", 'normalized: path, parts: path.split("/"),')
        yield "prebuilt_paths", parts.replace('const segments = path.split("/");', 'const segments = request.parts;')
    else:
        minute = "Math.floor(now / 60000)"
        init = "  const buckets = new Map();"
        yield "minute_text", source.replace(minute, "minuteText").replace(
            init, f"  const minuteText = String({minute});\n" + init)
        keys = source.replace('user + ":" + ' + minute, 'user === "ada" ? firstKey : secondKey')
        keys = keys.replace(init, f'  const suffix = ":" + {minute};\n'
                            '  const firstKey = "ada" + suffix, secondKey = "zoë" + suffix;\n' + init)
        yield "prebuilt_keys", keys
        # The fixture admits exactly two users, so a pair of counters
        # suffices to measure the marginal cost of the Map in this control.
        yield "scalar_counters", (keys.replace(init, "let first = 0, second = 0;")
                                  .replace("buckets.get(key) || 0", "key === firstKey ? first : second")
                                  .replace("buckets.set(key, used + 1);", "if (key === firstKey) first++; else second++;"))


def commands(args, work, name, source):
    js = work / (name + ".js")
    js.write_text(source)
    cjs = js.with_suffix(".cjs")
    cjs.write_text(NODE + source)
    exe = work / name
    sp.run([args.cli, "precompile", js, "-o", exe], check=True)
    jobs = {"scriptw": [exe], "node": [args.node, cjs]}
    if args.baseline_cli:
        baseline = work / (name + "-baseline")
        sp.run([args.baseline_cli, "precompile", js, "-o", baseline], check=True)
        jobs["baseline"] = [baseline]
    return jobs


def child_seconds():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def measure(args, work, name, source):
    row = {"times": {}}
    jobs = {}
    oracle = None
    inputs = ([("original", source)] if args.baseline_cli else
              variants(source, name.endswith("router"), args.request_path))
    for key, text in inputs:
        check = text[:text.index("let result, checksum")] + "for(let i=0;i<8;i++) print(JSON.stringify(run(i)));"
        validation = commands(args, work, "validate", check)
        if oracle is None:
            oracle = sp.check_output(validation["node"])
        for cmd in validation.values():
            if sp.check_output(cmd) != oracle:
                raise ValueError(f"{name} {key} changed a full response")
        jobs[key] = commands(args, work, key, text)
        if args.native_cpu:
            del jobs[key]["node"]
        row["times"][key] = {engine: [] for engine in jobs[key]}

    expected = split(sp.check_output([args.node, work / "original.cjs"]), args.batches)[1]
    row["all_seeds_sha256"] = digest(oracle)
    row["timed_sha256"] = digest(expected)
    names = list(jobs)
    for i in range(-2, args.rounds):
        cycle, offset = divmod(i, len(names))
        order = names[offset:] + names[:offset]
        if cycle % 2:
            order.reverse()
        for key in order:
            engines = list(jobs[key])
            if i % 2:
                engines.reverse()
            for engine in engines:
                if args.native_cpu:
                    before = child_seconds()
                    stdout = sp.check_output(jobs[key][engine], timeout=120)
                    cpu_us = (child_seconds() - before) * 1e6 / (args.batches + 50)
                else:
                    _, stdout, _ = run(work / "launch", jobs[key][engine])
                elapsed, result = split(stdout, args.batches)
                if result != expected:
                    raise ValueError(f"{name} {key} {engine} timed output mismatch")
                if i >= 0:
                    row["times"][key][engine].append(cpu_us if args.native_cpu else elapsed)
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=ROOT / "build/bin/scriptw")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--baseline-cli", type=Path,
                      help="compare two compilers on all six original handlers without source edits")
    mode.add_argument("--request-path", action="store_true",
                      help="compare the original, prebuilt and interleaved request loops")
    parser.add_argument("--node", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=17)
    parser.add_argument("--batches", type=int, default=3000)
    parser.add_argument("--native-cpu", action="store_true",
                        help="measure Scriptw process CPU per batch including startup, warmup and output")
    args = parser.parse_args()
    cpus = os.sched_getaffinity(0)
    if len(cpus) != 1 or min(args.rounds, args.batches) < 1:
        parser.error("pin one CPU with taskset and use positive rounds and batches")
    os.environ["NODE_DISABLE_COMPILE_CACHE"] = "1"
    os.environ.pop("NODE_OPTIONS", None)
    report = dict(cpu=next(iter(cpus)), batches=args.batches, rounds=args.rounds,
                  metric="native_cpu_us" if args.native_cpu else "warm_us", cases={})
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        if not args.native_cpu:
            sp.run(["cc", "-O2", Path(__file__).with_name("bench_launch.c"), "-o", work / "launch"], check=True)
        for name, src, _, _ in cases(args.batches):
            if (name.startswith("warm-edge-") if args.baseline_cli else
                    name in ("warm-edge-router", "warm-edge-middleware")):
                row = measure(args, work, name, src)
                report["cases"][name] = row
                for key, times in row["times"].items():
                    print(name, key, {k: statistics.median(v) for k, v in times.items()})
                args.out.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
