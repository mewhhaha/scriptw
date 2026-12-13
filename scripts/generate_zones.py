"""Pack the Scriptw IANA 2026a catalogue and TZif rules into the Wasm data segment."""
import argparse
from collections import Counter
import hashlib
import io
from pathlib import Path
import struct
import subprocess
import tarfile
import tempfile
from zoneinfo._common import load_data
from zoneinfo._zoneinfo import _parse_tz_str


def source(directory, name, digest):
    if directory:
        data = (directory / name).read_bytes()
    else:
        data = subprocess.check_output([
            "git", "show", "999ae6f23:crates/scriptw-intl/data/iana-tzdb-2026a/" + name])
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"Unexpected digest for {name}")
    return data


# After the final explicit TZif record the POSIX rules repeat with the
# Gregorian calendar. Use one full cycle, sharing identical tails across zones.
START = 4102444800  # 2100-01-01 UTC
CYCLE = 146097 * 86400


def transitions(path):
    with path.open('rb') as f:
        types, instants, offsets, dst, _, tail = load_data(f)
    initial = next(off for off, summer in zip(offsets, dst) if not summer)
    events = [(t, offsets[i]) for t, i in zip(instants, types)]
    if tail:
        rule = _parse_tz_str(tail.decode())
        if hasattr(rule, "transitions"):
            last = instants[-1] if instants else -2**63
            std = int(rule.std.utcoff.total_seconds())
            summer = int(rule.dst.utcoff.total_seconds())
            for year in range(1900, 2501):
                begin, end = rule.transitions(year)
                for t, off in ((begin - std, summer), (end - summer, std)):
                    if last < t < START + CYCLE:
                        events.append((t, off))
    assert not instants or instants[-1] < START
    current = initial
    past, future = [], []
    for t, off in sorted(events):
        if off != current:
            assert -2**43 <= t < 2**43 and abs(off) < 2**19
            (past if t < START else future).append((t << 20) | (off & 0xfffff))
            current = off
    assert not future or current == ((past[-1] & 0xfffff) ^ 0x80000) - 0x80000
    return initial, tuple(past), tuple(future)


def generate(directory):
    catalogue = source(directory, "catalogue.tsv", "bd10c0094e5542508260bb02480f202203cc106252b692e8260070c5cec8436a")
    tzdata = source(directory, "tzdata2026a.tar.gz", "77b541725937bb53bd92bd484c0b43bec8545e2d3431ee01f04ef8f2203ba2b7")
    names = {line.split()[0]: line.split()[1] for line in catalogue.splitlines()}
    codes = {name: 1440 + i for i, name in enumerate(sorted(names, key=lambda x: (x != b'UTC', x)))}
    blob = bytearray(len(names) * 32)
    tables = {}
    deltas = Counter()

    def table(records):
        if records not in tables:
            tables[records] = []
            deltas.update(y - x for x, y in zip(records, records[1:]))
        return tables[records]

    with tempfile.TemporaryDirectory() as td:
        root = Path(td)
        files = "africa antarctica asia australasia europe northamerica southamerica etcetera factory backward".split()
        with tarfile.open(fileobj=io.BytesIO(tzdata)) as archive:
            for file in files:
                (root / file).write_bytes(archive.extractfile(file).read())
            countries = {line.split()[2] for line in archive.extractfile("zone.tab")
                         if line.strip() and not line.startswith(b"#")}
        # Links without an independent country entry follow their target.
        # Older catalogues also retained former entries from backzone.
        for line in (root / "backward").read_bytes().splitlines():
            if line.startswith(b"Link"):
                _, target, link, *_ = line.split()
                if link not in countries and names[link] == link and link != b"UTC":
                    names[link] = names[target]
        subprocess.run(["zic", "-b", "fat", "-d", "zones", *files], cwd=root, check=True)
        for name, code in codes.items():
            initial, past, future = transitions(root / "zones" / name.decode())
            pos = len(blob)
            blob.extend(name)
            slot = (code - 1440) * 32
            struct.pack_into('<8i', blob, slot, pos, len(name), codes[names[name]],
                             initial, 0, len(past), 0, len(future))
            table(past).append(slot + 16)
            table(future).append(slot + 24)
    # A byte indexes the most frequent changes in the packed record.
    # 255 escapes to an absolute record. Each stream has a cache word.
    dictionary = {delta: i for i, (delta, _) in enumerate(deltas.most_common(255))}
    blob.extend(bytes(-len(blob) % 8))
    dict_pos = len(blob)
    blob.extend(struct.pack(f'<{len(dictionary)}q', *dictionary))
    for records, slots in tables.items():
        for slot in slots:
            struct.pack_into('<I', blob, slot, len(blob))
        blob.extend(bytes(4))
        for i, record in enumerate(records):
            token = dictionary.get(record - records[i-1], 255) if i else 255
            blob.append(token)
            if token == 255:
                blob.extend(struct.pack('<q', record))
    print(len(names), "identifiers,", len(blob), "bytes")
    with Path("src/zone_data.goose").open("w") as f:
        f.write("// IANA 2026a, public domain. Generated by scripts/generate_zones.py.\n")
        f.write(f"const ZONE_COUNT: i64 = {len(names)};\n")
        f.write(f"const ZONE_DICTIONARY: i64 = {dict_pos};\n")
        f.write(f"const ZONE_UTC_RANK: i64 = {sorted(names).index(b'UTC')};\n")
        f.write("fn zone_data(out: u8[>..]&) {\n")
        for i in range(0, len(blob), 384):
            literal = ''.join(chr(x) if 32 <= x <= 126 and x not in (34, 92) else f'\\x{x:02x}' for x in blob[i:i+384])
            f.write('    out.append("' + literal + '");\n')
        f.write("}\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input-dir", type=Path, help="directory with catalogue.tsv and tzdata2026a.tar.gz")
    generate(parser.parse_args().input_dir)
