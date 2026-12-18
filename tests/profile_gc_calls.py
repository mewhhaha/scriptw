"""Count direct calls to allocation and mutation helpers by caller in checked RSC renders."""

import re

from profile_gc_slices import main
from profile_gc_stores import add_counters, store_wrappers


def instrument(wasm, symbols):
    wat, headers, wrappers = store_wrappers(wasm, symbols)
    labels = {v: k for k, v in symbols.items() if isinstance(v, int)}
    targets = {int(w): "check" for w in wrappers}
    for key in ("gc_range", "new_arr", "arr_push", "arr_set", "new_literal", "checked_push",
                "alloc", "new_obj", "str_concat"):
        targets[symbols[key]] = key
    sites = {}
    token = re.compile(r"\bcall (\d+)")
    for header in headers:
        name = labels.get(int(header[1]), "")
        group = "js" if name.startswith(("js.", "js_fast.")) else "runtime"
        end = wat.index("\n  (", header.end())
        for match in token.finditer(wat, header.end(), end):
            target = targets.get(int(match[1]))
            if target:
                sites.setdefault(group + "_" + target, []).append(match.start())
    return add_counters(wasm, wat, sites)


if __name__ == "__main__":
    main(__doc__, instrument)
