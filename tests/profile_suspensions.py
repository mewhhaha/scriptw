"""Count local and operand frame copies at each generated suspension site in a split Worker."""

import argparse
import json
import re
import tempfile
from pathlib import Path

from bench_split_worker import reference_requests
from profile_cold_arms import assemble
from profile_flight_compiles import prepare
from profile_worker_functions import read_counters
from test_react import FIXTURES, ROUTES, run


def shared_exit(ops, branch):
    # Follow the forward branch through nested blocks and try_tables.
    depth = int(ops[branch].split()[1])
    for i in range(branch + 1, len(ops)):
        if ops[i] == "end":
            if depth == 0:
                return i + 1
            depth -= 1
        elif ops[i].split()[0] in ("block", "loop", "if", "try_table"):
            depth += 1
    raise ValueError("Missing shared suspension exit")


def copies(ops, start):
    # The program-counter store precedes the copies. Record the original
    # local IDs to compare shared and inline sequences across builds.
    i = start
    slots = []
    calls = []
    while ops[i] == "local.get 9":
        i += 1
        if ops[i].startswith("i32.const ") and ops[i + 1] == "i32.add":
            i += 2
        first = i
        while ops[i].startswith("local.get "):
            i += 1
        if ops[i].startswith("call ") and i - first == 8:
            calls.append(int(ops[i].split()[1]))
        elif i - first != 1 or not ops[i].startswith("i64.store offset="):
            raise ValueError(f"Unrecognized frame save {ops[first : i + 1]}")
        slots.extend(int(op.split()[1]) for op in ops[first:i])
        i += 1
    return slots, calls


def instrument(path, labels, sites, restores):
    wat = run("wasm2wat", path).decode()
    globals_ = []

    def counter(name, amount):
        globals_.append(f'(global $hit_{name} (export "hit_{name}") (mut i64) (i64.const 0))')
        return f"\n    global.get $hit_{name} i64.const {amount} i64.add global.set $hit_{name}"

    def visit(match):
        key = f"{path.stem}#{match[1]}"
        label = labels[key]
        body = match[0]
        if not (label["symbol"] or "").startswith("js.") or "local.get 10" not in body:
            return body
        lines = body.splitlines()
        ops = [line.strip() for line in lines]
        # A generator can be abandoned. Count reloads independently,
        # whether they occur in a common prologue or at each continuation.
        end = 0
        for i, op in enumerate(ops):
            if i < end:
                continue
            if op == "local.get 9" and ops[i + 1].startswith("i64.load offset="):
                end = i
                while ops[end] == op and ops[end + 1].startswith("i64.load offset="):
                    if not ops[end + 2].startswith("local.set "):
                        raise ValueError(f"Unexpected frame reload in {key}")
                    end += 3
                name = f"reload_{key}.{i}"
                restores[name] = {**label, "width": (end - i) // 3}
                lines[i] += counter(name, restores[name]["width"])
                continue
            if op != "i32.store" or ops[i - 2 : i] != ["local.get 9", "local.get 10"]:
                continue
            if ops[i - 3] != "local.set 10" or not ops[i - 4].startswith("i32.const "):
                raise ValueError(f"Unexpected suspension in {key}")
            pc = int(ops[i - 4].split()[1])
            start = i + 1
            if ops[start].startswith("br "):
                start = shared_exit(ops, start)
            slots, calls = copies(ops, start)
            name = f"{key}.{pc}"
            if name in sites:
                raise ValueError(f"Duplicate resume PC {name}")
            sites[name] = {**label, "slots": slots, "helpers": calls}
            if start != i + 1:
                sites[name]["exit"] = start
            lines[i] += counter(name, 1)
        return "\n".join(lines)

    wat = re.sub(
        r"^  \(func \(;(\d+);\).*?(?=\n  \(\S|\Z)",
        visit,
        wat,
        flags=re.MULTILINE | re.DOTALL,
    )
    if globals_:
        assemble(path, wat, globals_)


def profile(args, work):
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [
        FIXTURES / "utf8.mjs",
        FIXTURES / "host.mjs",
        dd / "src/dd_url.js",
        dd / "src/dd_web_runtime.js",
    ]
    expected = reference_requests(work, worker, sources, args.pairs, ROUTES)
    files, sizes, labels, _ = prepare(work, "split", args.compiler.resolve(), sources, [])
    dest = work / "split"
    sites = {}
    restores = {}
    for path in dest.rglob("*.wasm"):
        instrument(path, labels, sites, restores)
    chunks = {int(mod) for mod in sizes if mod != "app"}
    rows = read_counters(dest, args.workerd.resolve(), chunks, expected)
    for group, field in [(sites, "hits"), (restores, "loads")]:
        for name, item in group.items():
            item[field] = [
                rows[0].get(name, 0),
                *(sum(row.get(name, 0) for row in rows[i::2]) for i in [1, 2]),
            ]
        if not any(sum(item[field]) for item in group.values()):
            raise ValueError(f"No suspension {field} recorded")
    report = {
        "files": files,
        "routes": ROUTES,
        "pairs": args.pairs,
        "sites": sites,
        "restores": restores,
    }
    args.json.write_text(json.dumps(report) + "\n")
    print("reloads", sum(sum(item["loads"]) for item in restores.values()))
    for field in ("slots", "helpers"):
        totals = [sum(len(s[field]) * s["hits"][i] for s in sites.values()) for i in range(3)]
        print(
            field,
            "static",
            sum(len(s[field]) for s in sites.values()),
            "init, Flight, HTML",
            totals,
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("compiler", "dd", "workerd", "json"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--pairs", type=int, default=160)
    with tempfile.TemporaryDirectory() as tmp:
        profile(parser.parse_args(), Path(tmp))
