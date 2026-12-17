"""Measure the cost and payback of Wasm tiering in the split React Router Worker."""
import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import platform
import re
import tempfile

from bench_split_worker import build, reference_requests, sha, trial
from test_react import FIXTURES, ROOT, ROUTES, SCRIPTW, run


def session(workerd, dest, chunks, expected, flags, health, *, trace=False, threads=False):
    # Leave the default config untouched. Some flags invalidate workerd's
    # bootstrap cache, so retain that fact separately from Wasm tier counts.
    config = "config.capnp"
    if flags or trace:
        original = (dest / config).read_text()
        config = "control.capnp"
        options = flags + (["--trace-wasm-compilation-times"] if trace else [])
        if original.count("services =") != 1:
            raise ValueError("Expected one workerd services list")
        (dest / config).write_text(original.replace(
            "services =", f"v8Flags = {json.dumps(options)}, services ="))
    with tempfile.TemporaryFile() as output, tempfile.TemporaryFile() as errors:
        try:
            rows = trial(workerd, dest, chunks, expected, health, ROUTES, config=config,
                         threads=threads, stdout=output, stderr=errors)
        finally:
            errors.seek(0)
            messages = errors.read().decode().splitlines()
            for line in messages:
                if "bootstrap compile cache failed its compatibility check" not in line:
                    raise RuntimeError(line)
        if not trace:
            return rows, bool(messages)
        output.seek(0)
        data = output.read()
    counts = {tier: len(re.findall(rb"using " + tier.encode() + rb",", data))
              for tier in ("Liftoff", "TurboFan")}
    if not counts["Liftoff"] or ("--liftoff-only" in flags and counts["TurboFan"]):
        raise ValueError(f"Unexpected V8 trace for {flags}: {counts}")
    return counts


def measure(args, work):
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [FIXTURES / "utf8.mjs", FIXTURES / "host.mjs", dd / "src/dd_url.js",
               dd / "src/dd_web_runtime.js"]
    expected = reference_requests(work, worker, sources, args.pairs, ROUTES)
    workerd = args.workerd.resolve()
    modes = {"default": [], "liftoff": ["--liftoff-only"]}
    for budget in args.budget:
        modes[str(budget)] = [f"--wasm-tiering-budget={budget}"]
    trace_pairs = min(5, args.pairs)
    report = dict(started=datetime.now(timezone.utc).isoformat(), system=platform.platform(),
                  revision=run("git", "-C", ROOT, "rev-parse", "HEAD").decode().strip()
                  if (ROOT / ".git").exists() else None,
                  cpus=sorted(os.sched_getaffinity(0)), node=run("node", "-v").decode().strip(),
                  workerd=run(workerd, "--version").decode().strip(), workerd_sha256=sha(workerd),
                  inputs={s.name: sha(s) for s in [worker, *sources, FIXTURES / "request.mjs",
                          FIXTURES / "lazy.mjs", FIXTURES / "workerd.mjs"]},
                  routes=ROUTES, health=args.health, pairs=args.pairs, trials=args.trials,
                  columns_ns=["wall", "cpu"] + (["main"] if args.threads else []),
                  modes=modes, builds={},
                  trace_pairs=trace_pairs, trace={}, bootstrap_miss={}, samples=[])
    compilers = {"split": args.compiler}
    if args.previous:
        compilers["previous"] = args.previous
    cases = {}
    for key, compiler in compilers.items():
        compiler = compiler.resolve()
        files = build(work, key, compiler, sources)
        report["builds"][key] = dict(version=run(compiler, "version").decode().strip(), files=files)
        chunks = {int(Path(f).stem) for f in files if f != "app.wasm"}
        for mode, flags in modes.items():
            name = f"{key}/{mode}"
            cases[name] = (work / key, chunks, flags)
            report["trace"][name] = session(workerd, work / key, chunks, expected[:2*trace_pairs],
                                             flags, args.health, trace=True)
    names = list(cases)
    for i in range(args.trials):
        # Rotate all cases through every position. Reverse after a full cycle.
        shift = i % len(names)
        order = names[shift:] + names[:shift]
        if (i // len(names)) % 2:
            order.reverse()
        sample = {}
        for name in order:
            dest, chunks, flags = cases[name]
            sample[name], miss = session(workerd, dest, chunks, expected, flags, args.health,
                                         threads=args.threads)
            if report["bootstrap_miss"].setdefault(name, miss) != miss:
                raise RuntimeError(f"Inconsistent workerd bootstrap behavior for {name}")
        report["samples"].append(sample)
        args.json.write_text(json.dumps(report) + "\n")
        print(f"Checked trial {i+1}/{args.trials}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", required=True, type=Path)
    parser.add_argument("--workerd", required=True, type=Path)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--previous", type=Path, help="Second split compiler for matched trials")
    parser.add_argument("--budget", type=int, action="append", default=[],
                        help="Additional V8 Wasm tiering budget to test (repeatable)")
    parser.add_argument("--health", action="store_true", help="Request /healthz before Flight")
    parser.add_argument("--no-threads", dest="threads", action="store_false",
                        help="Omit per-request /proc reads to check timing sensitivity")
    parser.add_argument("--pairs", type=int, default=60, help="Flight/HTML pairs per process")
    parser.add_argument("--trials", type=int, default=12)
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    if min(args.trials, args.pairs) < 1 or any(not 0 < b < 2**31 for b in args.budget):
        parser.error("Use positive counts and signed 32-bit positive budgets")
    with tempfile.TemporaryDirectory() as tmp:
        measure(args, Path(tmp))


if __name__ == "__main__":
    main()
