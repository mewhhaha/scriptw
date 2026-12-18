"""Test moving the only reference to a child during an experimental minor trace."""

import argparse
import json
from pathlib import Path
import subprocess
import tempfile

from profile_gc_refills import function_span, instrument, live_global
from test_react import FIXTURES, run


def check(compiler, work):
    wasm = work / "move.wasm"
    result = subprocess.run([compiler, "build", "embedded", "--explain", FIXTURES / "gc-handoff.mjs",
                             "-o", wasm], check=True, stderr=subprocess.PIPE, text=True)
    symbols = next(json.loads(line)["symbols"] for line in result.stderr.splitlines() if '"symbols"' in line)
    if symbols.get("gc_resume", -1) < 0:
        raise ValueError("This probe needs the incremental marking patch")
    instrument(wasm, symbols)
    source = wasm.with_suffix(".wat")
    wat = source.read_text()
    active = live_global(wat, symbols)
    pos = wat.index('  (export "memory"')
    wat = wat[:pos] + f'  (export "active" (global {active}))\n' + wat[pos:]
    records = symbols.get("gc_records", -1)
    if records >= 0:
        # Deliberately omit the last slot of the record in a temporary
        # module. Leave every other barrier enabled.
        start, end = function_span(wat, records)
        call = f"call {symbols['gc_barrier']}"
        pos = wat.index(call, start, end)
        source.write_text(wat[:pos] + "i32.const 8 i32.sub " + wat[pos:])
        run("wat2wasm", source, "-o", wasm)
        subprocess.run(["node", FIXTURES / "gc-handoff.cjs", wasm, "short", "Record"], check=True, timeout=30)
    for mode in ("guarded", "disabled"):
        if mode == "disabled":
            # Negative control in the temporary module only. The same
            # transfer must now demonstrate why the barrier is needed.
            start, end = function_span(wat, symbols["gc_barrier"])
            pos = wat.index("\n", start, end)
            wat = wat[:pos] + " return" + wat[pos:]
        source.write_text(wat)
        run("wat2wasm", source, "-o", wasm)
        for suffix in (("", "Array", "Record") if records >= 0 else ("", "Array")):
            subprocess.run(["node", FIXTURES / "gc-handoff.cjs", wasm, mode, suffix], check=True, timeout=30)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        check(args.compiler, Path(tmp))
