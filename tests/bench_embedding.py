"""Compare fresh and reused worker handles on archived Scriptw edge fixtures."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
from scriptw_embed import Program

BASE = "f5d970a78308067d6fc65f0e919be162d8bf5026"
FIXTURES = "crates/scriptw-cli/tests/fixtures/edge_rendering"


def fixture(name):
    return subprocess.check_output(["git", "show", f"{BASE}:{FIXTURES}/{name}"], cwd=ROOT)


def measure(program, expected, workers, batches, repeats):
    with program.instantiate() as app:
        snapshot = app.snapshot()

    def fresh(arg):
        with program.instantiate(snapshot) as app:
            return app.call("batch", arg)

    inputs = [""] * batches
    samples = [[], []]
    for i in range(repeats):
        for reuse in [i % 2, 1 - i % 2]:
            start = time.process_time_ns()
            if reuse:
                outputs = program.map(snapshot, "batch", inputs, workers=workers)
            else:
                with ThreadPoolExecutor(max_workers=workers) as pool:
                    outputs = list(pool.map(fresh, inputs))
            samples[reuse].append((time.process_time_ns() - start) / 1000 / batches)
            if outputs != [expected] * batches:
                raise ValueError("unexpected batch response")
    return [statistics.median(s) for s in samples]


def lifecycle(program, expected, batches, repeats):
    samples = []
    for _ in range(repeats):
        start = time.process_time_ns()
        with program.instantiate() as app:
            ready = time.process_time_ns()
            result = app.call("batch", "")
            first = time.process_time_ns()
            outputs = [app.call("batch", "") for _ in range(batches)]
            end = time.process_time_ns()
        if result != expected or outputs != [expected] * batches:
            raise ValueError("unexpected worker response")
        samples.append(dict(init_us=(ready-start)/1000, first_us=(first-ready)/1000,
                            repeated_us=(end-first)/1000/batches))
    return samples


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--batches", type=int, default=48)
    parser.add_argument("--repeats", type=int, default=5)
    parser.add_argument("--lifecycle", type=Path, help="write separate instance and request samples")
    parser.add_argument("--cli", type=Path, default=ROOT / "build/bin/scriptw")
    args = parser.parse_args()
    if min(args.workers, args.batches, args.repeats) < 1:
        parser.error("all counts must be positive")

    samples = {}
    manifest = json.loads(fixture("portable-manifest.json"))
    print("workload,requests_per_batch,fresh_cpu_us_per_batch,reused_cpu_us_per_batch")
    with tempfile.TemporaryDirectory(dir=ROOT / "build") as temp:
        for entry in manifest["execution"]:
            name = entry["file"]
            library = Path(temp) / (name + ".so")
            src = fixture(name).rstrip()
            last = b"print(JSON.stringify(run()));"
            if not src.endswith(last):
                raise ValueError(f"unrecognized fixture entry point in {name}")
            src = src[:-len(last)] + b"function batch(){ return JSON.stringify(run()) }"
            subprocess.run([args.cli, "precompile", "--embedded", "-o",
                            library, "-"], input=src, check=True)
            program = Program(library)
            if args.lifecycle:
                samples[name] = lifecycle(program, entry["stdout"].rstrip("\n"), args.batches, args.repeats)
                args.lifecycle.write_text(json.dumps(samples) + "\n")
            result = measure(program, entry["stdout"].rstrip("\n"),
                             args.workers, args.batches, args.repeats)
            print(f"{name},{entry['operations']},{result[0]:.2f},{result[1]:.2f}", flush=True)


if __name__ == "__main__":
    main()
