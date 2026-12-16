"""Measure standalone edge applications on Linux x64 and verify every result."""
import argparse
import json
import os
from pathlib import Path
import platform
import socket
import statistics
import struct
import subprocess
import tempfile
import time

from bench_embedding import ROOT, fixture


def timed(*cmd):
    start = time.perf_counter_ns()
    run = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)
    ms = (time.perf_counter_ns() - start) / 1e6
    if run.returncode:
        raise RuntimeError(f"{cmd} failed with {run.returncode}: {run.stderr[:500]!r}")
    return ms, run.stdout


def warm(exe, expected):
    # Timestamp the two completed writes in the kernel. A delayed Python
    # reader must not charge its own scheduling time to the JS loop.
    timestamp = getattr(socket, "SO_TIMESTAMPNS", 35)  # Linux x64
    reader, writer = socket.socketpair(socket.AF_UNIX, socket.SOCK_DGRAM)
    target = b"BEGIN\nEND\n" + expected
    marks = []
    with reader, writer:
        reader.setsockopt(socket.SOL_SOCKET, timestamp, 1)
        reader.settimeout(15)
        with subprocess.Popen([exe], stdout=writer) as child:
            pos = 0
            try:
                while pos < len(target):
                    data, info, flags, _ = reader.recvmsg(65536, 256)
                    if flags or not data or not target.startswith(data, pos):
                        raise ValueError(f"{exe} produced unexpected warm output at byte {pos}")
                    for end in (6, 10):
                        if pos < end <= pos + len(data):
                            stamp, = [v for level, k, v in info
                                      if level == socket.SOL_SOCKET and k == timestamp]
                            sec, ns = struct.unpack("ll", stamp)
                            marks.append(sec * 1_000_000_000 + ns)
                    pos += len(data)
                if child.wait(timeout=5) or marks[1] <= marks[0]:
                    raise RuntimeError(f"{exe} failed or emitted invalid markers")
                reader.setblocking(False)
                try:
                    reader.recv(1)
                except BlockingIOError:
                    return (marks[1] - marks[0]) / 500_000  # µs per batch
                raise ValueError(f"{exe} produced extra output")
            finally:
                if child.poll() is None:
                    child.kill()


def precompile(cli, source, exe, aot, rust):
    if cli != rust:
        return timed(cli, "precompile", source, "-o", exe)[0]
    wasm = exe.with_suffix(".tmp.wasm")
    start = time.perf_counter_ns()
    timed(cli, "build", "wasi", source, "-o", wasm)
    timed(aot, wasm, "--backend", "x64", "-o", exe)
    return (time.perf_counter_ns() - start) / 1e6


def benchmark(folder, apps, variants, args, aot):
    results = {}
    for app_index, app in enumerate(apps):
        name = app["file"]
        source = folder / name
        source.write_bytes(fixture(name))
        expected = app["stdout"].encode()
        hot = folder / "warm.js"
        tail = b"print(JSON.stringify(run()));"
        js = source.read_bytes().rstrip()
        if not js.endswith(tail):
            raise ValueError(f"unrecognized entry point in {name}")
        hot.write_bytes(js[:-len(tail)] + b"""let batchResult;
for(let i=0;i<50;i++)batchResult=run();
print('BEGIN');
for(let i=0;i<500;i++)batchResult=run();
print('END');
print(JSON.stringify(batchResult));""")
        rows = results[name] = {}
        for label, cli in variants:
            precompile(cli, hot, folder / (label + ".hot"), aot, args.rust)
            rows[label] = {"cli_ms": [], "native_ms": [], "fresh_ms": [], "warm_us": []}
        for j in range(args.rounds + 1):
            for i in range(len(variants)):
                label, cli = variants[(i + j + app_index) % len(variants)]
                row = rows[label]
                mod = folder / (label + ".wasm")
                exe = folder / (label + ".exe")
                mod.unlink(missing_ok=True)
                ms, _ = timed(cli, "build", "wasi", source, "-o", mod)
                if j:
                    row["cli_ms"].append(ms)
                if cli != args.rust:
                    raw = folder / "direct.wasm"
                    raw.unlink(missing_ok=True)
                    compiler = cli.parent.parent / "scriptw-compiler"
                    ms, _ = timed(compiler, "--allow-files", folder, "--", "build", "wasi", source, "-o", raw)
                    if raw.read_bytes() != mod.read_bytes():
                        raise ValueError(f"{name} CLI and compiler output differ")
                    if j:
                        row.setdefault("direct_ms", []).append(ms)
                if j <= args.native_rounds:
                    exe.unlink(missing_ok=True)
                    ms = precompile(cli, source, exe, aot, args.rust)
                    if j:
                        row["native_ms"].append(ms)
                for key, path in (("wasm_bytes", mod), ("native_bytes", exe)):
                    size = path.stat().st_size
                    if row.setdefault(key, size) != size:
                        raise ValueError(f"{name} changed {key} across builds")
                for _ in range(2):
                    ms, out = timed(exe)
                    if out != expected:
                        raise ValueError(f"{name} stdout differs from manifest")
                    if j:
                        row["fresh_ms"].append(ms)
                us = warm(folder / (label + ".hot"), expected)
                if j:
                    row["warm_us"].append(us)
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous", type=Path, help="another Goose build/bin/scriptw")
    parser.add_argument("--rust", type=Path, help="archived Rust CLI executable")
    parser.add_argument("--rounds", type=int, default=9)
    parser.add_argument("--native-rounds", type=int, default=7)
    args = parser.parse_args()
    if not 1 <= args.native_rounds <= args.rounds:
        parser.error("require 1 <= native-rounds <= rounds")
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        parser.error("the timing protocol requires Linux x86-64")
    variants = []
    if args.rust:
        args.rust = args.rust.absolute()
        variants.append(("rust", args.rust))
    if args.previous:
        variants.append(("previous", args.previous.absolute()))
    variants.append(("current", ROOT / "build/bin/scriptw"))
    env = dict(line.split("=", 1) for line in (ROOT / "build/toolchain.env").read_text().splitlines())
    aot = os.environ["WTIME_AOT_BIN"] = env["WTIME_AOT_BIN"]
    apps = json.loads(fixture("portable-manifest.json"))["execution"]
    with tempfile.TemporaryDirectory(dir=ROOT / "build") as tmp:
        results = benchmark(Path(tmp), apps, variants, args, aot)
    summary = {}
    for label, _ in variants:
        rows = [app[label] for app in results.values()]
        summary[label] = {
            k: statistics.geometric_mean(statistics.median(r[k]) if isinstance(r[k], list)
                                         else r[k] for r in rows) for k in rows[0]
        }
    print(json.dumps({"summary": summary, "samples": results}, indent=2))


if __name__ == "__main__":
    main()
