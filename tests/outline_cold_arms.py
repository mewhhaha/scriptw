"""Experimental post-pass for measured Scriptw chunks. Never used by the compiler."""

import json
import re

from bench_split_worker import sha
from profile_cold_arms import arms, assemble, functions
from profile_worker_functions import body_sizes
from test_react import run


def extract(lines, start, end, name):
    # WABT prints the result type on 'if', including for its else arm.
    header = lines[start]
    if header.strip() == "else":
        header = next(l for l in reversed(lines[:start]) if l.startswith(" " * header.index("else") + "if "))
    if "(param" in header or "(type" in header:
        return
    results = re.findall(r"\(result (\w+)\)", header)
    if "(result" in header and len(results) != 1:
        return
    body = lines[start + 1 : end]
    # Leave an unconditional final branch in the caller. WABT will also
    # check that no values are required on the stack at that point.
    tail = []
    if body[-1].strip().startswith("br "):
        tail.append(body.pop())
    depth = 0
    for line in body:
        op, *args = line.split()
        if op in ("if", "block", "loop"):
            depth += 1
        elif op == "end":
            depth -= 1
        elif op in ("br", "br_if"):
            if int(args[0]) >= depth:
                return
        elif op.startswith(("br_", "return", "try", "catch", "rethrow")):
            return
    if depth:
        raise ValueError("Unbalanced arm")
    types = " ".join(re.findall(r"\((?:param|local) ([^)]+)\)", "\n".join(lines[:2]))).split()
    code = "\n".join(body)
    touched = sorted({int(i) for i in re.findall(r"local\.\w+ (\d+)", code)})
    changed = sorted({int(i) for i in re.findall(r"local\.(?:set|tee) (\d+)", code)})
    slots = {i: j for j, i in enumerate(touched)}
    code = re.sub(r"(local\.\w+ )(\d+)", lambda m: m[1] + str(slots[int(m[2])]), code)
    params = [types[i] for i in touched]
    outputs = [types[i] for i in changed]
    restore = [f"local.set {i}" for i in reversed(changed)]
    save = [f"local.get {slots[i]}" for i in changed]
    # If a call throws Scriptw's i64 JS exception, restore the caller's
    # updated locals before propagating it to any enclosing catch/finally.
    if changed:
        outputs = ["i64", "i32", *outputs]
        restore += ["if (param i64)", "throw 0", "else", "drop", "end"]
        code = "\n".join(
            [
                "block (result i64)",
                "try_table (catch 0 0)",
                code,
                "i64.const 0",
                "i32.const 0",
                *save,
                "return",
                "end",
                "unreachable",
                "end",
                "local.set $error",
                *(f"{t}.const 0" for t in results),
                "local.get $error",
                "i32.const 1",
                *save,
            ]
        )
    signature = f"(param {' '.join(params)}) (result {' '.join(results + outputs)})"
    error = "(local $error i64)" if changed else ""
    helper = f"(func ${name} {signature} {error}\n{code})"
    caller = "\n".join([*(f"local.get {i}" for i in touched), f"call ${name}", *restore, *tail])
    return helper, caller


def outline(dest, files, profile, minimum):
    data = json.loads(profile.read_text())
    mod = str(data["chunk"])
    path = dest / "app.wasm.chunks" / f"{mod}.wasm"
    if sha(path) != data["sha256"] or run("wasm2wat", "--version").decode().strip() != data["wabt"]:
        raise ValueError("Regenerate the arm profile for this chunk and WABT version")
    wat = run("wasm2wat", path).decode()
    if not re.search(r"\(tag \(;0;\) \(type \d+\) \(param i64\)\)", wat):
        raise ValueError("Expected Scriptw JS exception tag")
    before = body_sizes({mod: path})[mod]
    helpers, sites = [], {}
    for fid, body in functions(wat, data["targets"]).items():
        lines = body.splitlines()
        last = 0
        for start, end in sorted(arms(lines)):
            key = f"{fid}.{start}"
            site = data["sites"].get(key)
            if start < last or end - start - 1 < minimum or not site or any(site["hits"]):
                continue
            if end != site["end"]:
                raise ValueError(f"Stale site {key}")
            result = extract(lines, start, end, "cold_" + key)
            if result is None:
                continue
            helper, caller = result
            sites[key] = max(before) + 1 + len(helpers)
            helpers.append(helper)
            lines[start + 1 : end] = [caller] + [""] * (end - start - 2)
            last = end
        wat = wat.replace(body, "\n".join(lines))
    if not helpers:
        raise ValueError("No matching cold arms")
    assemble(path, wat, helpers)
    after = body_sizes({mod: path})[mod]
    files[path.name] = {"bytes": path.stat().st_size, "sha256": sha(path)}
    return {
        "chunk": mod,
        "minimum": minimum,
        "sites": sites,
        "changed": {i: [before[i], after[i]] for i in before if before[i] != after[i]},
    }
