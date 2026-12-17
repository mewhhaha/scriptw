"""Count direct property helper calls by Wasm site on checked React renders."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

from test_react import FIXTURES, ROUTES, SCRIPTW, compare, prepare, run


# A probe consumes a site number above the original operands and gives
# the callee those operands back unchanged. The test host's unused stderr
# channel records site and key before any allocation can recycle them.
SIGNATURES = {
    "prop_find_own": "i32 i64",
    "record_slot": "i32 i64",
    "prop_get": "i64 i64",
    "cached_get": "i64 i64 i32",
    "get_receiver": "i64 i64 i64",
}


def instrument(wasm, symbols):
    wat = run("wasm2wat", wasm).decode()
    err = int(re.search(r'\(import "scriptw" "stderr" \(func \(;(\d+);\)', wat)[1])
    names = {fid: name for name, fid in symbols.items() if fid >= 0}
    probes = []
    for name, signature in SIGNATURES.items():
        args = signature.split()
        restore = " ".join(f"local.get {i}" for i in range(len(args)))
        probes.append(
            f"(func ${name} (param {signature} i32) (result {signature}) "
            f"local.get {len(args)} i64.extend_i32_u call {err} drop "
            f"local.get 1 call {err} drop {restore})"
        )

    sites = []
    targets = "|".join(str(symbols[k]) for k in SIGNATURES)
    caller = None

    def replace(match):
        nonlocal caller
        if match[1]:
            caller = int(match[1])
            return match[0]
        target = names[int(match[2])]
        site = len(sites)
        sites.append((names.get(caller, f"func.{caller}"), target))
        return f"i32.const {site} call ${target} {match[0]}"

    wat = re.sub(rf"^  \(func \(;(\d+);\)|\b(?:return_)?call ({targets})\b",
                 replace, wat, flags=re.MULTILINE)
    source = wasm.with_suffix(".wat")
    source.write_text(wat[:wat.rindex(")")] + "\n".join(probes) + ")\n")
    run("wat2wasm", source, "-o", wasm)
    return sites


def profile(dd, cli, work):
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    expected, options, _ = prepare(dd, worker, 4, work)
    wasm = work / "app.wasm"
    result = subprocess.run([cli, "build", "embedded", "--explain", *options, "-o", wasm],
                            check=True, stderr=subprocess.PIPE, text=True)
    symbols = next(json.loads(line)["symbols"] for line in result.stderr.splitlines()
                   if '"symbols"' in line)
    digest = hashlib.sha256(wasm.read_bytes()).hexdigest()
    sites = instrument(wasm, symbols)
    output = run("node", FIXTURES / "profile-properties.cjs", wasm, json.dumps(ROUTES))
    rows = json.loads(output)
    if len(rows) != len(expected):
        raise ValueError("Incomplete render sequence")
    routes = {}
    for i, (text, hits) in enumerate(rows):
        route = ROUTES[i % len(ROUTES)]
        compare(text, expected[i], i, route)
        if i >= len(rows) - len(ROUTES):
            routes[route] = [[site, *sites[site], key, count] for site, key, count in hits]
    return dict(wasm=digest, columns=["site", "caller", "target", "key", "count"], routes=routes)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        data = profile(args.dd.resolve(), args.compiler, Path(tmp))
        args.json.write_text(json.dumps(data, ensure_ascii=True) + "\n")
