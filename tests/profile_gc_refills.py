"""Count allocation misses, sweep assists and marking barriers on checked renders."""

import re

from profile_gc_slices import main
from test_react import run


def function_span(wat, index):
    start = wat.index(f"  (func (;{index};)")
    return start, wat.index("\n  (", start)


def live_global(wat, symbols):
    start, end = function_span(wat, symbols["gc_resume"])
    return re.search(r"global.get (\d+)\n    local.set 5", wat[start:end])[1]


def instrument(wasm, symbols):
    wat = run("wasm2wat", wasm).decode()
    names = []

    def edit(name, transform):
        nonlocal wat
        start, end = function_span(wat, symbols[name] if isinstance(name, str) else name)
        wat = wat[:start] + transform(wat[start:end]) + wat[end:]

    def increment(key, value="i32.const 1"):
        names.append(key)
        return f"global.get ${key} {value} i32.add global.set ${key} "

    def at_entry(body, code):
        pos = re.match(r"[^\n]+(?:\n    \(local [^\n]*)?", body).end()
        return body[:pos] + "\n    " + code + body[pos:]

    cursor = None
    if symbols.get("gc_slice", -1) >= 0:
        def slices(body):
            nonlocal cursor
            cursor = re.search(r"global.set (\d+)\)$", body)[1]
            return at_entry(body, increment("slices") + "local.get 0 i32.const -1 i32.eq if "
                            + increment("drains") + "end ")
        edit("gc_slice", slices)

    if symbols.get("gc_resume", -1) >= 0:
        stderr = re.search(r'\(import "scriptw" "stderr" \(func \(;(\d+);\)', wat)[1]

        def resume(body):
            return at_entry(body, increment("resumes") + "local.get 0 i32.const -1 i32.eq if "
                            + increment("forced") + "end ")

        def barrier(body):
            # Compare queue heads around the original load and mark. Keep
            # the saved head below the candidate on the operand stack.
            target = f"local.get 0\n      i32.load\n      call {symbols['gc_mark']}"
            code = (increment("overwritten_words") + f"global.get {work} {target} "
                    + f"global.get {work} i32.ne if " + increment("shaded")
                    + f"global.get {work} i64.extend_i32_u call {stderr} drop end ")
            body, n = re.subn(rf"\b{target}\b", code, body)
            if n != 1:
                raise ValueError("Unexpected deletion barrier")
            return at_entry(body, increment("barriers"))

        start, end = function_span(wat, symbols["gc_mark"])
        work = re.search(r"global.set (\d+)\)$", wat[start:end])[1]
        edit("gc_resume", resume)
        edit("gc_barrier", barrier)

        def collect(body):
            # The yield saves the live end from local 5 before returning.
            target = "local.get 5\n      global.set " + live
            if body.count(target) != 1:
                raise ValueError("Unexpected minor collection yield")
            return body.replace(target, increment("starts") + target)

        live = live_global(wat, symbols)
        edit("gc_collect", collect)
        if symbols.get("gc_inline", -1) >= 0:
            # Typed branches take the original store operands as parameters.
            guard = rf"(global.get {live}\n +if \(param i32 (?:i32 i32|i32|i64|f32|f64)\))"
            wat, n = re.subn(guard, increment("stores") + r"\1", wat)
            if not n:
                raise ValueError("Missing inline guards")
        elif symbols.get("gc_stores", -1) >= 0:
            # The first eleven slots are plain stores and the second eleven
            # preserve overwritten words. Check every dispatch in the probe.
            edit("gc_select", lambda body: at_entry(body, increment("selections")))
            count = increment("stores")
            for index in range(22):
                mismatch = f"global.get {live} " + ("i32.eqz " if index >= 11 else "")
                check = count + mismatch + "if unreachable end "
                edit(symbols["gc_stores"] + index, lambda body: at_entry(body, check))
        else:
            # Each of the scalar and bulk store wrappers has the same guard.
            guard = rf"(global.get {live}\n    if[^\n]*\n(?:      [^\n]*\n){{2,5}}      call {symbols['gc_barrier']}\b)"
            wat, n = re.subn(guard, increment("stores") + r"\1", wat)
            if n != 11:
                raise ValueError(f"Expected 11 guarded store helpers, found {n}")
            if symbols.get("gc_loops", -1) >= 0 or symbols.get("gc_single", -1) >= 0:
                # Count the decision before the loop, never on a backedge.
                guard = rf"(global.get {live}\n +if[^\n]*\n +loop\b)"
                count = (increment("loop_entries") + f"global.get {live} if "
                         + increment("active_entries") + "end ")
                wat, n = re.subn(guard, count + r"\1", wat)
                if not n:
                    raise ValueError("Missing versioned loops")
            if symbols.get("gc_loops", -1) >= 0:
                check = increment("active_stores") + f"global.get {live} i32.eqz if unreachable end "
                for index in range(11):
                    edit(symbols["gc_loops"] + index, lambda body: at_entry(body, check))
            if symbols.get("gc_slots", -1) >= 0:
                # Count the decision even when a zero slot bypasses the scan.
                guard = rf"(global.get {live}\s+if[^\n]*\n +local.get \d+\s+i64.load\s+i64.eqz\s+i32.eqz)"
                count = (increment("slot_checks") + f"global.get {live} if "
                         + increment("active_slots") + "end ")
                wat, n = re.subn(guard, count + r"\1", wat)
                if not n:
                    raise ValueError("Missing dense slot checks")
            if symbols.get("gc_range", -1) >= 0:
                count = (increment("ranges") + increment("range_bytes", "local.get 1")
                         + f"global.get {live} if " + increment("active_ranges") + "end ")
                edit("gc_range", lambda body: at_entry(body, count))
            if symbols.get("gc_records", -1) >= 0:
                count = (increment("records") + increment("record_slots", "local.get 0 i32.load offset=12")
                         + f"global.get {live} if " + increment("active_records") + "end ")
                edit("gc_records", lambda body: at_entry(body, count))

    def allocate(body):
        target = f"call {symbols['alloc_raw']}"
        code = increment("bump_calls") + increment("bump_bytes", "local.get 0")
        if cursor:
            code += (f"global.get {cursor} if " + increment("pending_calls")
                     + increment("pending_bytes", "local.get 0") + "end ")
            assist = f"call {symbols['gc_slice']}"
            if re.search(rf"\b{assist}\b", body):
                body = re.sub(rf"\b{assist}\b", increment("assists") + assist, body)
        body, n = re.subn(rf"\b{target}\b", code + target, body)
        if n != 1:
            raise ValueError("Unexpected bump allocation path")
        return body

    edit("alloc", allocate)
    declarations = "".join(f'  (global ${k} (export "probe_{k}") (mut i32) (i32.const 0))\n'
                           for k in names)
    pos = wat.index('  (export "memory"')
    source = wasm.with_suffix(".wat")
    source.write_text(wat[:pos] + declarations + wat[pos:])
    run("wat2wasm", source, "-o", wasm)
    return names


if __name__ == "__main__":
    main(__doc__, instrument)
