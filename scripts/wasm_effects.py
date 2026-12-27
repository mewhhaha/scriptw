"""Audit Scriptw's guarded regions and compute conservative Wasm effect paths."""
import argparse
from collections import defaultdict, deque
import json
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SCALARS = set("""
block loop if else end br br_if drop local.get local.set local.tee i32.const
i64.const f64.const i32.eqz i64.ne i64.lt_u f64.eq f64.lt f64.le f64.gt f64.ge
i32.and i32.or i32.xor i32.shl i32.shr_s i32.shr_u f64.neg f64.add f64.sub
f64.mul f64.div f64.convert_i32_s i64.reinterpret_f64 f64.reinterpret_i64
i32.trunc_sat_f64_s
""".split())
CYCLIC_READ = SCALARS | set("""
i32.load i64.load i64.store f64.load i32.wrap_i64 i32.ne i32.le_u i32.lt_u
i32.add i32.sub i64.shr_s i64.eq call
""".split())


def closure(edges, seeds):
    """Shortest witness for each reachable node, including recursive SCCs."""
    paths = {i: [i] for i in sorted(seeds)}
    queue = deque(paths)
    while queue:
        node = queue.popleft()
        for target in sorted(edges.get(node, ())):
            if target not in paths:
                paths[target] = paths[node] + [target]
                queue.append(target)
    return paths


def disassemble(wasm):
    subprocess.run(["wasm-validate", wasm], check=True)
    listing = subprocess.check_output(["wasm-objdump", "-d", wasm], text=True)
    instructions = {}
    for line in listing.splitlines():
        if match := re.match(r"^([0-9a-f]+) func\[(\d+)\]", line):
            func = int(match[2])
            instructions[func] = []
        elif "|" in line:
            address, _, text = line.partition("|")
            tokens = text.split()
            if tokens and not tokens[0].startswith("local["):
                instructions[func].append((int(address.split(":")[0], 16), *tokens))
    return instructions


class Graph:
    """The compiler emits one closed table, no Wasm start section or dynamic linking."""

    def __init__(self, wasm, records):
        self.ops = disassemble(wasm)
        meta = subprocess.check_output(["wasm-objdump", "-x", wasm], text=True)
        self.exports = {int(i): name for i, name in re.findall(r'func\[(\d+)\].* -> "(.*)"', meta)}
        self.imports = {int(i): name for i, name in re.findall(r'func\[(\d+)\].* <- (.*)', meta)}
        self.table = set(map(int, re.findall(r'elem\[\d+\] = ref.func:(\d+)', meta)))
        self.sizes = {int(i): int(n) for i, n in re.findall(r'func\[(\d+)\] size=(\d+)', meta)}
        self.symbols = {}
        self.regions = []
        self.edges = defaultdict(set)
        self.seeds = defaultdict(set)
        self.minimal = False
        for record in records:
            if record["scope"] == "runtime":
                self.symbols = {k: v for k, v in record["symbols"].items() if v >= 0}
                self.seeds["suspend"].update(record["resumable"])
            elif record["scope"] == "minimal-wasi":
                self.minimal = True
            elif record["scope"] != "tmp_arena":  # An optimizer note without a code range.
                self.regions.append(record)
        if not self.exports or (not self.minimal and "alloc" not in self.symbols):
            raise ValueError("missing Scriptw roots or allocator metadata")
        if "Start:" in meta or set(self.ops) != set(self.sizes):
            raise ValueError("unexpected module layout")
        self.seeds["host"].update(self.imports)
        for i, name in self.imports.items():
            if not name.startswith("wasi_snapshot_preview1."):
                self.seeds["reenter"].add(i)
                self.seeds["unknown"].add(i)
        for name, effect in (("alloc", "allocate"), ("alloc_raw", "allocate"),
                             ("gc_collect", "collect"), ("await", "suspend"), ("call", "reenter")):
            if name in self.symbols:
                self.seeds[effect].add(self.symbols[name])
        for i, ops in self.ops.items():
            for _, op, *args in ops:
                if op in ("call", "return_call"):
                    self.edges[i].add(int(args[0]))
                elif op in ("call_indirect", "return_call_indirect"):
                    self.edges[i].update(self.table)
                    self.seeds["reenter"].add(i)
                    self.seeds["unknown"].add(i)
                elif "call" in op or op.startswith(("table.", "ref.")):
                    self.seeds["unknown"].add(i)
                elif op.startswith(("throw", "rethrow")):
                    self.seeds["throw"].add(i)
                elif op == "memory.grow":
                    self.seeds["allocate"].add(i)
                elif ".store" in op or op in ("global.set", "memory.copy", "memory.fill", "memory.init"):
                    self.seeds["may_retain"].add(i)
        if any(t not in self.ops and t not in self.imports for s in self.edges.values() for t in s):
            raise ValueError("unresolved call")
        self.roots = set(self.exports) | self.table
        self.live = closure(self.edges, self.roots)

    def verify_region(self, record):
        ops = self.ops[record["function"]]
        start = ops[0][0] + record["offset"]
        stop = start + record["bytes"]
        instructions = [row for row in ops if start <= row[0] < stop]
        region = [row[1] for row in instructions]
        allowed = SCALARS
        if record["scope"] == "cyclic-read":
            allowed = CYCLIC_READ
            calls = {int(row[2]) for row in instructions if row[1] == "call"}
            if not calls <= {self.symbols.get(k) for k in ("prop_scan", "record_slot")}:
                raise ValueError(f"unexpected cyclic read helper {record}")
            reachable = closure(self.edges, calls)
            for effect, seeds in self.seeds.items():
                if effect != "may_retain" and seeds.intersection(reachable):
                    raise ValueError(f"cyclic read helper may {effect} {record}")
        boundaries = {row[0] for row in ops}
        if (start not in boundaries or stop not in boundaries or not region or
                region[0] != "block" or region[-1] != "end" or "loop" not in region or
                not set(region) <= allowed):
            raise ValueError(f"unverified code range {record}")

    def report(self):
        for region in self.regions:
            if region["bytes"]:
                self.verify_region(region)
        reverse = defaultdict(set)
        for src, targets in self.edges.items():
            for dest in targets:
                reverse[dest].add(src)
        paths = {effect: closure(reverse, seeds) for effect, seeds in self.seeds.items()}
        symbols = {i: name for name, i in self.symbols.items()}
        symbols.update(self.imports)
        symbols.update(self.exports)
        functions = {}
        for i in sorted(set(self.ops) | set(self.imports)):
            effects = {k: v[i][::-1] for k, v in paths.items() if i in v}
            functions[i] = dict(symbol=symbols.get(i), bytes=self.sizes.get(i, 0), effects=effects,
                                retained_by=self.live.get(i), calls=sorted(self.edges[i]))
        blockers = {effect: min((witness[i][::-1] for i in self.roots if i in witness), key=len)
                    for effect, witness in paths.items() if self.roots.intersection(witness)}
        if any(name != "_start" for name in self.exports.values()):
            blockers["host_escape"] = sorted(i for i, n in self.exports.items() if n != "_start")
        return dict(scope="artifact", regions=self.regions, functions=functions, blockers=blockers,
                    allocation_bound=0 if self.minimal and not {"unknown", "allocate", "collect"} & blockers.keys()
                    else None)


def compile_wasm(cli, target, source, output):
    result = subprocess.run([cli, "build", target, "--explain", source, "-o", output],
                            stderr=subprocess.PIPE, text=True)
    if result.returncode:
        raise ValueError(result.stderr)
    return [json.loads(line) for line in result.stderr.splitlines()]


def compile_graph(cli, target, source, output):
    return Graph(output, compile_wasm(cli, target, source, output))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("--cli", type=Path, default=ROOT / "build/bin/scriptw")
    parser.add_argument("--target", choices=("wasi", "embedded"), default="wasi")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        graph = compile_graph(args.cli, args.target, args.source, Path(work) / "app.wasm")
        print(json.dumps(graph.report()))
