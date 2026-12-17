"""Measure V8 module creation, installation, lazy compilation and first renders."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import statistics
import subprocess

DRIVER = Path(__file__).parent / "fixtures/edge/profile-cold.cjs"


def probe(file, *options, trace=False):
    env = os.environ.copy()
    env.pop("TRACE_PHASE", None)
    if trace:
        env["TRACE_PHASE"] = "1"
    output = subprocess.check_output(["node", *options, DRIVER, file], env=env, text=True, timeout=60)
    if not trace:
        return json.loads(output)
    phases = {}
    stack = []
    for line in output.splitlines():
        if line == "@ end":
            stack.pop()
        elif line.startswith("@ "):
            stack.append(line[2:])
        elif match := re.search(r"#(\d+) using Liftoff, took (\d+) .*bodysize (\d+) codesize (\d+)", line):
            phases.setdefault(stack[-1], []).append(list(map(int, match.groups())))
    if not phases.get("cold.Flight") or stack:
        raise ValueError("Unexpected V8 compilation trace")
    return phases


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", type=Path, required=True)
    parser.add_argument("--trials", type=int, default=12)
    parser.add_argument("modules", nargs="+", help="Pairs of name=path/to/app.wasm")
    args = parser.parse_args()
    if args.trials < 1:
        parser.error("--trials must be positive")
    if any("=" not in item for item in args.modules):
        parser.error("Provide each module as name=path/to/app.wasm")
    modules = {name: Path(file) for name, file in (item.split("=", 1) for item in args.modules)}
    if len(modules) != len(args.modules):
        parser.error("Each module needs a unique name")
    report = dict(node=subprocess.check_output(["node", "-v"], text=True).strip(),
                  cpus=sorted(os.sched_getaffinity(0)), builds={})
    for key, file in modules.items():
        files = [file, *sorted(Path(str(file) + ".chunks").glob("*.wasm"))]
        report["builds"][key] = dict(sha256={p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                                             for p in files}, default=[], eager=[], lazy=[], trace={})
    for i in range(args.trials):
        names = list(modules)
        offset = i % len(names)
        for key in names[offset:] + names[:offset]:
            file = modules[key]
            build = report["builds"][key]
            build["default"].append(probe(file))
            for mode in (["lazy", "eager"] if i % 2 else ["eager", "lazy"]):
                flag = "--wasm-lazy-compilation" if mode == "lazy" else "--no-wasm-lazy-compilation"
                build[mode].append(probe(file, "--no-wasm-tier-up", flag))
            if not i:
                build["trace"] = probe(file, "--no-wasm-tier-up", "--trace-wasm-compilation-times", trace=True)
        args.json.write_text(json.dumps(report) + "\n")
        print("Completed", i + 1, flush=True)
    summarize(report)


def summarize(report):
    for name, build in report["builds"].items():
        for mode in ("default", "lazy", "eager"):
            stats = {}
            for row in build[mode]:
                values = {key: pair[1] for key, pair in row.items()}
                # The Flight timer already includes the nested load callbacks.
                values["modules"] = sum(v for k, v in values.items() if k.startswith("module"))
                values["install"] = sum(v for k, v in values.items() if k.startswith("cold.install."))
                values["throughFlight"] = sum(values[k] for k in (
                    "modules", "cold.instance", "cold.initialize", "cold.health", "cold.Flight"))
                for key, value in values.items():
                    stats.setdefault(key, []).append(value)
            print(name, mode, "median process CPU ms", {
                key: round(statistics.median(samples) / 1e6, 3) for key, samples in stats.items()})
        print(name, "Liftoff (functions, Wasm bytes, machine bytes)", {
            phase: (len(rows), sum(r[2] for r in rows), sum(r[3] for r in rows))
            for phase, rows in build["trace"].items()})


if __name__ == "__main__":
    main()
