#!/usr/bin/env python3
"""Attribute a stripped WASI command and an optional wtime x64 executable.

Generate the sidecar with SCRIPTW_WASI_MAP_PATH. Supply both plain and
--debug-info builds of the same Wasm file for native attribution. Only the
ordinary executable contributes bytes to the reported deployment total.
"""
import argparse
import bisect
import csv
import json
import os
from pathlib import Path
import re
import subprocess


def readelf(path, option):
    return subprocess.check_output(
        ["readelf", "-W", option, path], text=True, env=dict(os.environ, LC_ALL="C")
    )


def text_segment(path):
    for line in readelf(path, "-l").splitlines():
        fields = line.split()
        if fields[:1] == ["LOAD"] and "E" in fields[6:-1]:
            return tuple(int(fields[i], 16) for i in (1, 2, 4))
    raise ValueError(f"{path} lacks an executable LOAD segment")


def native_sizes(binary, debug, bodies):
    # wtime encodes the Wasm body offset as a DWARF line. Debug sections
    # move virtual addresses, so use relative ranges within the text segment.
    _, _, text_size = text_segment(binary)
    _, base, debug_size = text_segment(debug)
    if text_size != debug_size:
        raise ValueError("plain and diagnostic text sizes differ")
    starts = sorted(bodies)
    previous = base
    start = None
    for line in readelf(debug, "--debug-dump=decodedline").splitlines():
        entry = re.search(r"\s+(\d+|-)\s+(0x[0-9a-fA-F]+)\b", line)
        if not entry:
            continue
        offset, address = entry.groups()
        address = int(address, 16)
        if offset != "-":
            if start is None:
                start = address
                wasm = int(offset)
            continue
        if start is None or not previous <= start <= address <= base + text_size:
            raise ValueError("invalid or overlapping DWARF code range")
        slot = bisect.bisect_right(starts, wasm) - 1
        if slot < 0 or wasm >= starts[slot] + bodies[starts[slot]]["bytes"]:
            raise ValueError(f"unmatched Wasm body at byte {wasm}")
        body = bodies[starts[slot]]
        body["native"] = body.get("native", 0) + address - start
        previous = address
        start = None
    known = sum(body.get("native", 0) for body in bodies.values())
    if not known or start is not None:
        raise ValueError("missing or incomplete wtime DWARF sequences")
    return dict(total=binary.stat().st_size, functions=known, other_text=text_size - known,
                outside_text=binary.stat().st_size - text_size)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wasm", type=Path)
    parser.add_argument("sidecar", type=Path)
    parser.add_argument("--native", type=Path, nargs=2, metavar=("PLAIN", "DEBUG"))
    args = parser.parse_args()
    sections = {}
    functions = {}
    callers = {}
    signatures = {}
    segments = {}
    with args.sidecar.open(encoding="utf-8") as stream:
        for row in csv.DictReader(stream, delimiter="\t"):
            kind, size = row["kind"], int(row["bytes"])
            sections[kind] = sections.get(kind, 0) + size
            if kind != "function":
                continue
            index = int(row["index"])
            functions[index] = dict(name=row["name"], offset=int(row["offset"]), bytes=size)
            for column, users in [("calls_or_refs", callers), ("data", segments)]:
                for target in sorted(set(json.loads(row[column]))):
                    users.setdefault(target, []).append(index)
            signature = int(row["name"].rsplit("[type ", 1)[1][:-1])
            signatures.setdefault(signature, []).append(index)
    if sum(sections.values()) != args.wasm.stat().st_size:
        raise ValueError("size map and Wasm file disagree")
    for index, body in functions.items():
        body["referenced_by"] = callers.get(index, [])
    result = dict(wasm=sections, functions=functions, signature_users=signatures,
                  data_users=segments)
    if args.native:
        result["native"] = native_sizes(*args.native, {v["offset"]: v for v in functions.values()})
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
