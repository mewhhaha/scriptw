"""Count dynamic store wrapper calls by Wasm function on checked RSC renders."""

import re

from profile_gc_refills import live_global
from profile_gc_slices import main
from test_react import run


def store_wrappers(wasm, symbols):
    wat = run("wasm2wat", wasm).decode()
    live = live_global(wat, symbols)
    guard = rf"global.get {live}\n    if[^\n]*\n(?:      [^\n]*\n){{2,5}}      call {symbols['gc_barrier']}\b"
    headers = list(re.finditer(r"^  \(func \(;(\d+);\)", wat, re.M))
    wrappers = []
    for header in headers:
        end = wat.index("\n  (", header.end())
        if re.search(guard, wat[header.end():end]):
            wrappers.append(header[1])
    if len(wrappers) != 11:
        raise ValueError(f"Expected 11 store wrappers, found {len(wrappers)}")
    return wat, headers, wrappers


def add_counters(wasm, wat, sites):
    chunks = []
    prev = 0
    edits = sorted((pos, i) for i, positions in enumerate(sites.values()) for pos in positions)
    for pos, i in edits:
        chunks.append(wat[prev:pos])
        chunks.append(f"global.get $s{i} i32.const 1 i32.add global.set $s{i} ")
        prev = pos
    pos = wat.index('  (export "memory"')
    chunks.append(wat[prev:pos])
    for i, name in enumerate(sites):
        chunks.append(f'  (global $s{i} (export "probe_{name}") (mut i32) (i32.const 0))\n')
    chunks.append(wat[pos:])
    source = wasm.with_suffix(".wat")
    source.write_text("".join(chunks))
    run("wat2wasm", source, "-o", wasm)
    return list(sites)


def instrument(wasm, symbols):
    wat, headers, wrappers = store_wrappers(wasm, symbols)
    labels = {v: k for k, v in symbols.items() if isinstance(v, int)}
    calls = re.compile(r"\bcall (" + "|".join(wrappers) + r")\b")
    sites = {}
    for header in headers:
        end = wat.index("\n  (", header.end())
        fid = int(header[1])
        name = f"f{fid}_" + labels.get(fid, "")
        for match in calls.finditer(wat, header.end(), end):
            sites.setdefault(name, []).append(match.start())
    return add_counters(wasm, wat, sites)


if __name__ == "__main__":
    main(__doc__, instrument)
