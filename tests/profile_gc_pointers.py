"""Count actual mark lookups and block reads in temporary caller benchmark modules."""

import argparse
import json
import re
import subprocess
import tempfile
from pathlib import Path

from bench_gc_pointers import programs

WASI = """
const wasi = new (require("node:wasi").WASI)({version:"preview1", returnOnExit:true});
const moduleBytes = require("node:fs").readFileSync(process.argv[1]);
const instance = new WebAssembly.Instance(new WebAssembly.Module(moduleBytes), wasi.getImportObject());
process.exitCode = wasi.start(instance);
const e = instance.exports;
console.error(JSON.stringify({lookups:e.lookups.value, headerReads:e.reads.value,
  collections:e.collections.value, memory:e.memory.buffer.byteLength}));
"""


def instrument(wat, symbols):
    def inc(name):
        return f" global.get ${name} i32.const 1 i32.add global.set ${name} "

    for name in ("gc_mark", "gc_collect"):
        start = wat.index(f"  (func (;{symbols[name]};)")
        end = wat.index("\n  (", start)
        body = wat[start:end]
        if name == "gc_mark":
            # The range check precedes the 256-byte index calculation.
            key = "    local.get 2\n    i32.const 8\n    i32.shr_u"
            counter = "lookups"
            body, hits = re.subn(
                r"local\.get 1\s+i32\.load(?=\n)",
                lambda m: inc("reads") + m[0],
                body,
            )
            if hits != 1:
                raise ValueError("Unexpected owner search loop")
        else:
            key = "    local.get 11\n    local.set 0"
            counter = "collections"
        if body.count(key) != 1:
            raise ValueError(f"Unexpected {name} layout")
        wat = wat[:start] + body.replace(key, inc(counter) + key) + wat[end:]
    counters = "".join(
        f'(global ${k} (export "{k}") (mut i32) (i32.const 0))'
        for k in ("lookups", "reads", "collections")
    )
    return wat[: wat.rindex(")")] + counters + ")"


def profile(folder, compiler, source):
    wasm, wat = folder / "app.wasm", folder / "app.wat"
    build = subprocess.run(
        [compiler, "build", "wasi", "--explain", "-o", wasm, "-"],
        input=source,
        text=True,
        capture_output=True,
        check=True,
        timeout=60,
    )
    (runtime,) = (
        row
        for row in map(json.loads, build.stderr.splitlines())
        if row["scope"] == "runtime"
    )
    text = subprocess.check_output(["wasm2wat", wasm], text=True)
    wat.write_text(instrument(text, runtime["symbols"]))
    subprocess.run(["wat2wasm", wat, "-o", wasm], check=True)
    run = subprocess.run(
        ["node", "--no-warnings", "-e", WASI, wasm],
        capture_output=True,
        check=True,
        timeout=60,
    )
    expected = subprocess.check_output(
        ["node", "-e", "const print=console.log;" + source], timeout=30
    )
    counters = json.loads(run.stderr)
    if run.stdout != expected or not counters["collections"]:
        raise ValueError("Wrong result or missing collections")
    return counters


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=Path("build/bin/scriptw"))
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        data = {
            name: profile(Path(tmp), args.compiler, source)
            for name, source in programs()
        }
    args.json.write_text(json.dumps(data, indent=2) + "\n")


if __name__ == "__main__":
    main()
