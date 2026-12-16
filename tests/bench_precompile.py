"""Measure standalone precompile from source through publication on Linux."""
from itertools import islice
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import time

import bench_json
import bench_strings

CLI = Path(__file__).resolve().parents[1] / "build/bin/scriptw"


def build(src, out, cache=None):
    cmd = [CLI, "precompile", src, "-o", out]
    if cache:
        cmd.extend(["--cache", cache])
    start = time.perf_counter_ns()
    subprocess.run(cmd, check=True, timeout=60)
    return (time.perf_counter_ns() - start) / 1e6


def measure(programs, root, rounds=5):
    sources = []
    for name, text in programs:
        src = root / (name + ".js")
        src.write_text(text)
        sources.append(src)
    direct, cached = root / "direct", root / "cached"
    samples = []
    for i in range(rounds):
        cache = root / f"cache{i}"
        times = [[], []]
        for j, src in enumerate(sources[i:] + sources[:i]):
            for k in ((0, 1) if (i+j) % 2 == 0 else (1, 0)):
                times[k].append(build(src, cached if k else direct, cache if k else None))
            if direct.read_bytes() != cached.read_bytes():
                raise ValueError(f"{src.name} executable mismatch")
            if i == 0:
                expected = subprocess.check_output(
                    ["node", "-e", "globalThis.print=console.log;" + src.read_text()], timeout=30)
                if subprocess.check_output([cached], timeout=30) != expected:
                    raise ValueError(f"{src.name} stdout mismatch")
        size = sum(path.stat().st_size for path in cache.rglob("*") if path.is_file())
        warm = build(sources[i], cached, cache)
        samples.append([times[0][0], times[1][0], sum(times[0]), sum(times[1]), warm, size])
    print(len(sources), "programs, medians (ms except bytes)", flush=True)
    for name, values in zip(("first direct", "first cached", "batch direct", "batch cached",
                             "same source", "cache bytes"), zip(*samples)):
        print(name, round(median(values), 2), flush=True)


if __name__ == "__main__":
    for group in (islice(bench_json.programs(), 18), bench_strings.programs()):
        with tempfile.TemporaryDirectory() as work:
            measure(group, Path(work))
