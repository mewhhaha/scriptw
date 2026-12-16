"""Experimental, offline Scriptw Wasm linker. Use --library for immutable helper reuse."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

from wasm_effects import ROOT, compile_graph


def encode(value):
    out = bytearray()
    while value >= 128:
        out.append(128 | (value & 127))
        value >>= 7
    out.append(value)
    return bytes(out)


def read(data, at):
    value = 0
    for shift in range(0, 70, 7):
        byte = data[at]
        at += 1
        value |= (byte & 127) << shift
        if byte < 128:
            return value, at
    raise ValueError("invalid Scriptw immediate")


def vector(data):
    return encode(len(data)) + data


def chunks(data, at):
    while at < len(data):
        size, start = read(data, at)
        end = start + size
        if end > len(data):
            raise ValueError("truncated section")
        yield start, end
        at = end


def digest(data):
    return hashlib.sha256(data).hexdigest()


class Library:
    """Immutable units. The compiler digest covers value layout, runtime ABI and features."""
    def __init__(self, path, compiler, target):
        self.version = f"wasm3-v1-{target}-{digest(compiler.read_bytes())}"
        self.path = path / self.version
        self.path.mkdir(exist_ok=True, parents=True)
        self.hits = self.misses = 0

    def unit(self, name, payload):
        key = digest(name.encode() + b"\0" + payload)
        path = self.path / key
        if path.exists():
            cached = path.read_bytes()
            if cached != payload:
                raise ValueError(f"invalid library unit {key}")
            self.hits += 1
            return cached, key
        with tempfile.TemporaryDirectory(dir=self.path) as temp:
            stage = Path(temp) / "unit"
            stage.write_bytes(payload)
            try:
                path.hardlink_to(stage)
            except FileExistsError:
                if path.read_bytes() != payload:
                    raise ValueError(f"inconsistent library unit {key}")
        self.misses += 1
        return payload, key


def relocate(raw, start, end, ops, indices, library, symbol, signature):
    # Split the helper into immutable spans and typed relocation sites.
    # Absolute data values stay bound to the current application's layout.
    fields = []
    cursor = start
    spans = []
    for pos, opcode, *args in ops:
        if opcode in ("call", "return_call"):
            value, stop = read(raw, pos + 1)
            binding = encode(indices[value])
        elif library and opcode in ("i32.const", "i64.const", "global.get", "global.set",
                                    "call_indirect", "return_call_indirect"):
            _, stop = read(raw, pos + 1)
            binding = raw[pos + 1:stop]
        else:
            continue
        if not cursor <= pos < stop <= end:
            raise ValueError("bad relocation boundary")
        spans.append(raw[cursor:pos+1])
        fields.append(binding)
        cursor = stop
    spans.append(raw[cursor:end])
    key = None
    if library:
        template = b"".join(map(vector, spans))
        template, key = library.unit(f"{symbol}:{signature}", template)
        spans = [template[a:b] for a, b in chunks(template, 0)]
    body = bytearray(spans[0])
    for field, part in zip(fields, spans[1:], strict=True):
        body.extend(field)
        body.extend(part)
    return bytes(body), key


def relocate_exports(section, indices):
    count, at = read(section, 0)
    out = bytearray(encode(count))
    for _ in range(count):
        size, start = read(section, at)
        kind = section[start+size]
        index, end = read(section, start+size+1)
        out.extend(section[at:start+size+1])
        out.extend(encode(indices[index] if kind == 0 else index))
        at = end
    if at != len(section):
        raise ValueError("unknown export layout")
    return bytes(out)


def link(graph, raw, library):
    if graph.minimal:
        return raw, dict(minimal=True, bytes=len(raw))
    sections = {}
    at = 8
    while at < len(raw):
        kind = raw[at]
        size, start = read(raw, at+1)
        if kind in sections or kind not in (1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 13):
            raise ValueError(f"unexpected Scriptw section {kind}")
        at = start+size
        sections[kind] = (start, raw[start:at])
    if any(op.startswith(("ref.", "table.")) or "call_ref" in op
           for ops in graph.ops.values() for _, op, *_ in ops):
        raise ValueError("unknown dynamic reference")
    # Keep the entire private table, including callbacks and reflection
    # targets. Order remains stable, so stored function slots stay valid.
    live = sorted(set(graph.imports) | set(graph.live))
    indices = {old: new for new, old in enumerate(live)}
    names = {i: k for k, i in graph.symbols.items()}
    funcs = sections[3][1]
    count, at = read(funcs, 0)
    types = []
    for _ in range(count):
        signature, at = read(funcs, at)
        types.append(signature)
    base, code = sections[10]
    n, at = read(code, 0)
    if n != count or len(graph.ops) != count:
        raise ValueError("unexpected function count")
    keep = len(live) - len(graph.imports)
    new_types = bytearray(encode(keep))
    new_code = bytearray(encode(keep))
    units = []
    for i, (start, end) in enumerate(chunks(code, at), len(graph.imports)):
        if i not in indices:
            continue
        symbol = names.get(i, f"function.{i}")
        sig = types[i-len(graph.imports)]
        selected = symbol.startswith(("str_", "json_"))
        body, key = relocate(raw, base+start, base+end, graph.ops[i], indices,
                             library if selected else None, symbol, sig)
        new_types.extend(encode(sig))
        new_code.extend(vector(body))
        units.append(dict(symbol=symbol, original=i, index=indices[i], bytes=len(body), unit=key,
                          retained_by=graph.live.get(i, [i])))
    updates = {3: bytes(new_types), 7: relocate_exports(sections[7][1], indices), 10: bytes(new_code)}
    if 9 in sections:
        elem = sections[9][1]
        if not elem.startswith(b"\x01\x00\x41\x00\x0b"):
            raise ValueError("unexpected table layout")
        n, at = read(elem, 5)
        new_elem = bytearray(elem[:at])
        for _ in range(n):
            index, at = read(elem, at)
            new_elem.extend(encode(indices[index]))
        if at != len(elem):
            raise ValueError("unexpected element payload")
        updates[9] = bytes(new_elem)
    # The current ABI exposes absolute memory addresses. Keep all active
    # segments as initialization roots, even if a constant is only reached
    # through a pointer loaded from another segment.
    data_units = []
    if 11 in sections:
        data = sections[11][1]
        n, at = read(data, 0)
        new_data = bytearray(data[:at])
        for _ in range(n):
            if data[at:at+2] != b"\x00\x41":
                raise ValueError("unexpected data segment")
            address, stop = read(data, at+2)
            if data[stop] != 11:
                raise ValueError("unexpected initializer")
            size, start = read(data, stop+1)
            payload = data[start:start+size]
            # Tiny constants cost more to index than to keep inline.
            key = None
            if len(payload) >= 128:
                payload, key = library.unit("data", payload)
            new_data.extend(data[at:start])
            new_data.extend(payload)
            data_units.append(dict(offset=address, bytes=size, unit=key, retained_by="initialization"))
            at = start+size
        if at != len(data):
            raise ValueError("unexpected data payload")
        updates[11] = bytes(new_data)
    result = raw[:8] + b"".join(bytes([k])+vector(updates.get(k, v)) for k, (_, v) in sections.items())
    return result, dict(before=len(raw), bytes=len(result), code_bytes=len(new_code),
                        data_bytes=len(updates.get(11, b"")), units=units, data=data_units,
                        version=library.version, hits=library.hits, misses=library.misses,
                        cache_bytes=sum(p.stat().st_size for p in library.path.iterdir() if p.is_file()))


def build(cli, source, target, out, library):
    if out.resolve() == source.resolve():
        raise ValueError("output must differ from source")
    with tempfile.TemporaryDirectory() as work:
        temp = Path(work) / "module.wasm"
        graph = compile_graph(cli, target, source, temp)
        graph.report()
        raw = temp.read_bytes()
        if library is None:
            result, report = raw, dict(bytes=len(raw))
        else:
            result, report = link(graph, raw, Library(library, cli.parent.parent/"scriptw-compiler", target))
        temp.write_bytes(result)
        subprocess.run(["wasm-validate", temp], check=True)
        out.write_bytes(result)
        return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("-o", type=Path, required=True)
    parser.add_argument("--cli", type=Path, default=ROOT / "build/bin/scriptw")
    parser.add_argument("--target", choices=("wasi", "embedded"), default="wasi")
    parser.add_argument("--library", type=Path)
    args = parser.parse_args()
    print(json.dumps(build(args.cli, args.source, args.target, args.o, args.library)))
