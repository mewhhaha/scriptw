"""Experimental, offline Scriptw Wasm linker. Use --library for immutable helper reuse."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

from types import SimpleNamespace
import zlib

from wasm_effects import ROOT, Graph, compile_wasm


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
        version = hashlib.sha256()
        for dependency in (compiler, Path(__file__), Path(__file__).with_name("wasm_effects.py")):
            version.update(hashlib.sha256(dependency.read_bytes()).digest())
        self.version = f"wasm3-v2-{target}-{version.hexdigest()}"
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
        self.publish(path, payload)
        self.misses += 1
        return payload, key

    def publish(self, path, payload):
        with tempfile.TemporaryDirectory(dir=self.path) as temp:
            stage = Path(temp) / "unit"
            stage.write_bytes(payload)
            try:
                path.hardlink_to(stage)
            except FileExistsError:
                if path.read_bytes() != payload:
                    raise ValueError(f"inconsistent library unit {path.name}")


RELOCATIONS = {"i32.const", "i64.const", "global.get", "global.set", "call_indirect", "return_call_indirect"}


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
        elif library and opcode in RELOCATIONS:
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


def plan_module(graph):
    # Keep only link-relevant sites. A plan contains no executable bodies.
    # Absolute positions are valid exclusively for the exact input digest.
    graph.report()
    sites = {}
    helpers = {i for k, i in graph.symbols.items() if k.startswith(("str_", "json_"))}
    for i, body in graph.ops.items():
        fields = []
        for offset, op, *_ in body:
            if op.startswith(("ref.", "table.")) or "call_ref" in op:
                raise ValueError("unknown dynamic reference")
            if op in ("call", "return_call") or (i in helpers and op in RELOCATIONS):
                fields.append((offset, op))
        sites[i] = fields
    return dict(ops=sites, live=graph.live, imports=sorted(graph.imports), symbols=graph.symbols)


def load_plan(path, key):
    package = path.read_bytes()
    if digest(key.encode() + package[64:]).encode() != package[:64]:
        raise ValueError("invalid relocation plan")
    data = json.loads(zlib.decompress(package[64:]))
    for field in ("ops", "live"):
        data[field] = {int(i): v for i, v in data[field].items()}
    return data


def link(graph, raw, library):
    sections = {}
    at = 8
    while at < len(raw):
        kind = raw[at]
        size, start = read(raw, at+1)
        if kind in sections or kind not in (1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13):
            raise ValueError(f"unexpected Scriptw section {kind}")
        at = start+size
        sections[kind] = (start, raw[start:at])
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
    # through a pointer loaded from another segment. The passive segment
    # keeps its index and layout, since records hold offsets into it.
    data_units = []
    if 11 in sections:
        data = sections[11][1]
        n, at = read(data, 0)
        new_data = bytearray(data[:at])
        for _ in range(n):
            if data[at] == 1:
                address = None
                size, start = read(data, at+1)
            else:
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
            data_units.append(dict(offset=address, bytes=size, unit=key,
                                   retained_by="initialization" if address is not None else "memory.init"))
            at = start+size
        if at != len(data):
            raise ValueError("unexpected data payload")
        updates[11] = bytes(new_data)
    result = raw[:8] + b"".join(bytes([k])+vector(updates.get(k, v)) for k, (_, v) in sections.items())
    return result, dict(before=len(raw), bytes=len(result), code_bytes=len(new_code),
                        data_bytes=len(updates.get(11, b"")), units=units, data=data_units,
                        version=library.version, hits=library.hits, misses=library.misses)


def build(cli, source, target, out, library):
    if out.resolve() == source.resolve():
        raise ValueError("output must differ from source")
    with tempfile.TemporaryDirectory() as work:
        temp = Path(work) / "module.wasm"
        records = compile_wasm(cli, target, source, temp)
        raw = temp.read_bytes()
        minimal = any(r["scope"] == "minimal-wasi" for r in records)
        if library is None or minimal:
            subprocess.run(["wasm-validate", temp], check=True)
            out.write_bytes(raw)
            return dict(minimal=minimal, bytes=len(raw))
        cache = Library(library, cli.parent.parent/"scriptw-compiler", target)
        key = digest(raw)
        path = cache.path / (key + ".plan")
        reused = path.exists()
        if reused:
            plan = load_plan(path, key)
            expected = plan.pop("output")
        else:
            plan = plan_module(Graph(temp, records))
        result, report = link(SimpleNamespace(**plan), raw, cache)
        if reused and digest(result) != expected:
            raise ValueError("relocation plan produced different output")
        temp.write_bytes(result)
        subprocess.run(["wasm-validate", temp], check=True)
        if not reused:
            plan["output"] = digest(result)
            payload = zlib.compress(json.dumps(plan, separators=(",", ":")).encode())
            cache.publish(path, digest(key.encode()+payload).encode()+payload)
        report.update(plan_hit=reused, plan_bytes=path.stat().st_size,
                      cache_bytes=sum(p.stat().st_size for p in cache.path.iterdir() if p.is_file()))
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
