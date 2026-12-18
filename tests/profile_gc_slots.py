"""Measure prior writes to array backing slots, including zero-valued writes."""

import re

from profile_gc_refills import function_span, live_global
from profile_gc_slices import main
from profile_gc_stores import store_wrappers
from test_react import run


def instrument(wasm, symbols):
    wat, _, wrappers = store_wrappers(wasm, symbols)
    live = live_global(wat, symbols)
    names = []
    # Diagnostic-only shadow bytes track writes since each allocation.
    # A previously stored +0 is indistinguishable from fresh bytes by value.
    helpers = ["""(memory $written 1024)
  (func $fresh (param i32 i32) (result i32)
    local.get 0 i32.const 0 local.get 1 i32.const 8 i32.sub memory.fill $written local.get 0)
  (func $bulk (param i32 i32 i32) (result i32 i32 i32)
    local.get 0 i32.const 1 local.get 2 memory.fill $written
    local.get 0 local.get 1 local.get 2)"""]

    def counter(name):
        names.append(name)
        return f"global.get ${name} i32.const 1 i32.add global.set ${name}"

    def slot(path):
        helpers.append(f"""(func ${path} (param i32) (result i32)
    local.get 0 i64.load $written i64.eqz
    if
      {counter(path + '_first')}
      local.get 0 i64.load i64.eqz i32.eqz if {counter(path + '_first_nonzero')} end
    else
      {counter(path + '_reuse')}
      local.get 0 i64.load i64.eqz if {counter(path + '_reuse_zero')} end
      global.get {live} if {counter(path + '_reuse_active')} end
    end
    global.get {live} if {counter(path + '_active')} end
    local.get 0)""")

    def edit(key, transform):
        nonlocal wat
        start, end = function_span(wat, symbols[key])
        wat = wat[:start] + transform(wat[start:end]) + wat[end:]

    def alloc(body):
        if body.count("return") != 1 or not body.endswith("i32.add)"):
            raise ValueError("Unexpected allocator exits")
        reset = "local.get 0 call $fresh"
        return body[:-1].replace("return", reset + " return") + " " + reset + ")"

    edit("alloc", alloc)
    for path in ("checked_push", "arr_set"):
        slot(path)
        # Peek at the effective address before pushing the stored value.
        def observe(body):
            pattern = rf"(local.get 2\s+i32.const 0\s+call {wrappers[1]}\b)"
            result, count = re.subn(pattern, rf"call ${path} \1", body)
            if count != 1:
                raise ValueError(f"Expected one {path} store, found {count}")
            return result
        edit(path, observe)

    emitted = set()

    def track(match):
        if match[1] is None:
            return "call $bulk " + match[0]
        ty = match[1]
        width = int(match[2] or ty[1:]) // 8
        name = f"write_{ty}_{width}"
        if name not in emitted:
            helpers.append(f"""(func ${name} (param i32 {ty} i32) (result i32 {ty})
    local.get 0 local.get 2 i32.add i32.const 1 i32.const {width} memory.fill $written
    local.get 0 local.get 1)""")
            emitted.add(name)
        return f"i32.const {match[3] or 0} call ${name} " + match[0]

    pattern = r"\b([if](?:32|64))\.store(8|16|32)?\b(?: offset=(\d+))?|\bmemory\.(?:copy|fill)\b"
    pos = wat.index('  (export "memory"')
    code = re.sub(pattern, track, wat[:pos])
    helpers.extend(f'(global ${k} (export "probe_{k}") (mut i32) (i32.const 0))' for k in names)
    source = wasm.with_suffix(".wat")
    source.write_text(code + "\n".join(helpers) + "\n" + wat[pos:])
    run("wat2wasm", source, "-o", wasm)
    return names


if __name__ == "__main__":
    main(__doc__, instrument)
