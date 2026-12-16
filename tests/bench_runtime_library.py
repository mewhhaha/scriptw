"""Measure delivery size and offline linking cost for strings, JSON and worker fixtures."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from bench_embedding import Program, lifecycle
from bench_peers import NODE, ROOT, cases, run
from test_runtime_library import HOST
from link_runtime import read


def compare(args, directory, launcher, aot, backend, name, src, expected, target):
    embedded = target == "embedded"
    js = directory / "app.js"
    if embedded:
        src = src.replace("print(JSON.stringify(run()));", "function batch(){return JSON.stringify(run());}")
    js.write_text(src)
    row = {}
    prior = None
    for mode in ("stock", "library", "reuse"):
        wasm = directory / (mode + ".wasm")
        exe = directory / (mode + name + (".so" if embedded else ""))
        if mode == "stock":
            cmd = [args.cli, "build", target, js, "-o", wasm]
        else:
            cmd = [sys.executable, "-B", ROOT / "scripts/link_runtime.py", js, "--target", target,
                   "--cli", args.cli, "--library", directory / "cache", "-o", wasm]
        ms, report, peak = run(launcher, cmd)
        record = row[mode] = dict(build_ms=ms, build_rss=peak, bytes=wasm.stat().st_size)
        if mode == "stock":
            raw = wasm.read_bytes()
            at = 8
            while at < len(raw):
                kind = raw[at]
                size, start = read(raw, at + 1)
                if kind in (10, 11):
                    record[{10: "code_bytes", 11: "data_bytes"}[kind]] = size
                at = start + size
        else:
            details = json.loads(report)
            for field in ("hits", "misses", "cache_bytes", "plan_hit", "plan_bytes", "code_bytes", "data_bytes"):
                record[field] = details[field]
            if prior is not None:
                if prior != wasm.read_bytes():
                    raise ValueError(f"{name} changed with a warm library")
                continue
            prior = wasm.read_bytes()
        flags = ["--cdylib"] if embedded else []
        record["aot_ms"] = run(launcher, [aot, wasm, "--backend", backend, *flags, "-o", exe])[0]
        record["native"] = exe.stat().st_size
        if embedded:
            record["samples"] = lifecycle(Program(exe), expected.decode().rstrip("\n"), 48, 7)
        else:
            if sp.check_output([args.node, "--no-warnings", "-e", HOST, wasm]) != expected:
                raise ValueError(f"{name} portable mismatch")
            record["launch"] = []
            for i in range(4):
                ms, actual, _ = run(launcher, [exe])
                if actual != expected:
                    raise ValueError(f"{name} native mismatch")
                if i:
                    record["launch"].append(ms)
    with tempfile.TemporaryDirectory() as cold:
        cmd[cmd.index("--library") + 1] = cold
        ms, report, peak = run(launcher, cmd)
        if prior != wasm.read_bytes():
            raise ValueError(f"{name} changed with a cold library")
        row["cold"] = dict(build_ms=ms, build_rss=peak, cache_bytes=json.loads(report)["cache_bytes"])
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, default=ROOT / "build/bin/scriptw")
    parser.add_argument("--node", default="node")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if len(os.sched_getaffinity(0)) != 1:
        parser.error("pin one CPU with taskset")
    env = dict(line.split("=", 1) for line in (args.cli.parent.parent / "toolchain.env").read_text().splitlines())
    compiler = args.cli.parent.parent / "scriptw-compiler"
    out = {"sha256": hashlib.sha256(compiler.read_bytes()).hexdigest()}
    with tempfile.TemporaryDirectory() as work:
        directory = Path(work)
        launcher = directory / "timer"
        sp.run(["cc", "-O2", Path(__file__).with_name("bench_launch.c"), "-o", launcher], check=True)
        for name, src, expected, n in cases(5000):
            if n or name.startswith("objects-"):
                continue
            if expected is None:
                expected = sp.check_output([args.node, "-e", NODE + src])
            for target in (("wasi", "embedded") if name.startswith("edge-") else ("wasi",)):
                out[f"{target}-{name}"] = compare(args, directory, launcher, env["WTIME_AOT_BIN"],
                                                  env["AOT_BACKEND"], name, src, expected, target)
                args.out.write_text(json.dumps(out))
                print(name, target, flush=True)


if __name__ == "__main__":
    main()
