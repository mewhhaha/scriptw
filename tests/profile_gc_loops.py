"""Measure entry and guarded store counts for the innermost Wasm loops in RSC."""

import re

from profile_gc_slices import main
from profile_gc_stores import add_counters, store_wrappers


def instrument(wasm, symbols):
    wat, headers, wrappers = store_wrappers(wasm, symbols)
    wrappers = set(wrappers)
    labels = {v: k for k, v in symbols.items() if isinstance(v, int)}
    sites = {}
    # Flat wasm2wat indents a loop and its matching end equally. Charge
    # each call to the innermost loop only, including inside nested ifs.
    token = re.compile(r"^( +)(loop|end|call|call_indirect|return_call|return_call_indirect|try_table)\b(?: (\d+))?", re.M)
    outside = []
    for header in headers:
        end = wat.index("\n  (", header.end())
        fid = int(header[1])
        stack = []
        loops = []
        for match in token.finditer(wat, header.end(), end):
            spaces, op, arg = match.groups()
            pos = match.start(2)
            if op == "loop":
                loop = dict(start=pos, depth=len(spaces), stores=[], calls=False, nested=False)
                if stack:
                    stack[-1]["nested"] = True
                loops.append(loop)
                stack.append(loop)
            elif op == "end":
                if stack and stack[-1]["depth"] == len(spaces):
                    stack.pop()
            elif op == "call" and arg in wrappers:
                (stack[-1]["stores"] if stack else outside).append(pos)
            elif stack:
                stack[-1]["calls"] = True
        for index, loop in enumerate(loops):
            if not loop["stores"]:
                continue
            kind = "nested" if loop["nested"] else "calls" if loop["calls"] else "leaf"
            name = f"f{fid}_{labels.get(fid, '')}_{index}_{kind}"
            sites[name + "_entries"] = [loop["start"]]
            sites[name + "_stores"] = loop["stores"]
    sites["outside"] = outside
    return add_counters(wasm, wat, sites)


if __name__ == "__main__":
    main(__doc__, instrument)
