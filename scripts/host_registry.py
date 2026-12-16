"""Validate and encode --link declarations for the Scriptw compiler."""
import json
from pathlib import Path
import re
import sys


def host_registry(path: str) -> str:
    """Encode the closed set of module exports admitted by the embedder."""
    def unique(items):
        result = {}
        for key, value in items:
            if key in result:
                raise ValueError(f"duplicate declaration {key!r}")
            result[key] = value
        return result

    modules = json.loads(Path(path).read_text(encoding="utf-8"), object_pairs_hook=unique)
    if not isinstance(modules, dict) or not modules:
        raise ValueError("expected at least one host module")
    codes = {"number": "n", "string": "s", "bytes": "b"}
    rows = []
    for spec, exports in sorted(modules.items()):
        if not re.fullmatch(r"[a-zA-Z][a-zA-Z0-9:._/-]*", spec) or spec in {
                "scriptw", "scriptw:utf8", "scriptw_host", "scriptw_runtime", "scriptw_foreign", "wasi_snapshot_preview1"}:
            raise ValueError(f"invalid or reserved host module {spec!r}")
        if not isinstance(exports, dict) or not exports:
            raise ValueError(f"expected exports for {spec!r}")
        for name, desc in sorted(exports.items()):
            if not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]*", name) or not isinstance(desc, str):
                raise ValueError(f"invalid declaration for {name!r}")
            if re.fullmatch(r"shared:[1-9][0-9]{0,8}", desc):
                sig = "#" + desc[7:]
            else:
                params, _, result = desc.partition("->")
                prefix = "!" if params.startswith("async ") else ""
                params = params.removeprefix("async ").strip()
                types = [t.strip() for t in params.split(",")] if params else []
                result = result.strip()
                if any(t not in codes for t in types) or result not in (*codes, "void"):
                    raise ValueError(f"invalid signature for {name!r}")
                sig = prefix + "".join(codes[t] for t in types) + ">" + codes.get(result, "v")
            rows.append(f"{spec}\t{name}\t{sig}\n")
    registry = "".join(rows)
    if len(registry) > 65536:
        raise ValueError("host registry exceeds 64 KiB")
    return registry


if __name__ == "__main__":
    try:
        sys.stdout.write(host_registry(sys.argv[1]))
    except (ValueError, OSError) as exc:
        sys.exit(f"scriptw: {exc}")
