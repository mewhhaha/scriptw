"""Regenerate the Unicode character property, casing and normalization tables from ICU 78 (Unicode 17).

Run from the checkout root with python3 scripts/generate_unicode.py.
Only the generated Goose source is needed for normal builds.
"""
import ctypes as c
from pathlib import Path
import struct

icu = c.CDLL("libicuuc.so.78")
integer = c.c_int32
pointer = c.c_void_p
cstring = c.c_char_p


def api(name, result, *args):
    function = getattr(icu, name + "_78")
    function.argtypes = args
    function.restype = result
    return function


version = (c.c_uint8 * 4)()
api("u_getUnicodeVersion", None, pointer)(version)
assert list(version) == [17, 0, 0, 0]
property_enum = api("u_getPropertyEnum", integer, cstring)
property_name = api("u_getPropertyName", cstring, integer, integer)
value_name = api("u_getPropertyValueName", cstring, integer, integer, integer)
max_value = api("u_getIntPropertyMaxValue", integer, integer)
create = api("uset_openEmpty", pointer)
close = api("uset_close", None, pointer)
apply = api("uset_applyPropertyAlias", None, pointer, pointer, integer, pointer, integer, pointer)
item_count = api("uset_getItemCount", integer, pointer)
range_count = api("uset_getRangeCount", integer, pointer)
item = api("uset_getItem", integer, pointer, integer, pointer, pointer, pointer, integer, pointer)


def intervals(key, value="", mask=0):
    handle = create()
    error = integer()
    try:
        apply(handle, key.encode("utf-16-le"), len(key), value.encode("utf-16-le"),
              len(value), c.byref(error))
        if error.value > 0:
            raise ValueError((key, value, error.value))
        ranges = []
        for i in range(range_count(handle)):
            start, end = integer(), integer()
            item(handle, i, c.byref(start), c.byref(end), None, 0, c.byref(error))
            assert error.value <= 0
            ranges.append((start.value, end.value))
        if mask:
            units = (c.c_uint16 * 64)()
            for i in range(range_count(handle), item_count(handle)):
                length = item(handle, i, None, None, units, len(units), c.byref(error))
                assert error.value <= 0 and 1 < length <= len(units)
                node = root
                for scalar in bytes(units)[:length * 2].decode("utf-16-le"):
                    node = node.setdefault(ord(scalar), {})
                node[None] = node.get(None, 0) | mask
        return tuple(ranges)
    finally:
        close(handle)


def names(function, *ids):
    return {name.decode() for n in range(4) if (name := function(*ids, n))}


# ECMAScript accepts only enumerated aliases, never ICU loose matching.
binary = """
ASCII_Hex_Digit Alphabetic Bidi_Control Bidi_Mirrored Case_Ignorable Cased
Changes_When_Casefolded Changes_When_Casemapped Changes_When_Lowercased
Changes_When_NFKC_Casefolded Changes_When_Titlecased Changes_When_Uppercased
Dash Default_Ignorable_Code_Point Deprecated Diacritic Emoji Emoji_Component
Emoji_Modifier Emoji_Modifier_Base Emoji_Presentation Extended_Pictographic
Extender Grapheme_Base Grapheme_Extend Hex_Digit IDS_Binary_Operator
IDS_Trinary_Operator ID_Continue ID_Start Ideographic Join_Control
Logical_Order_Exception Lowercase Math Noncharacter_Code_Point Pattern_Syntax
Pattern_White_Space Quotation_Mark Radical Regional_Indicator Sentence_Terminal
Soft_Dotted Terminal_Punctuation Unified_Ideograph Uppercase Variation_Selector
White_Space XID_Continue XID_Start
""".split()
properties = {"ASCII": ((0, 127),), "Any": ((0, 0x10ffff),), "Assigned": intervals("Assigned")}
for name in binary:
    aliases = names(property_name, property_enum(name.encode()))
    assert name in aliases, (name, aliases)
    ranges = intervals(name)
    for alias in aliases:
        properties[alias] = ranges

binary_aliases = set(properties)
gc = property_enum(b"gc")
for value in range(max_value(gc) + 1):
    for alias in names(value_name, gc, value):
        properties[alias] = intervals("gc", alias)
for category in ("L", "LC", "M", "N", "P", "S", "Z", "C"):
    mask = api("u_getPropertyValueEnum", integer, integer, cstring)(0x2000, category.encode())
    for alias in names(value_name, 0x2000, mask):
        properties[alias] = intervals("gc", alias)
for key in sorted(properties.keys() - binary_aliases):
    for prefix in ("General_Category=", "gc="):
        properties[prefix + key] = properties[key]

sc = property_enum(b"sc")
for value in range(max_value(sc) + 1):
    aliases = names(value_name, sc, value)
    if not aliases:
        continue
    for key, short in (("Script", "sc"), ("Script_Extensions", "scx")):
        ranges = intervals(key, min(aliases))
        if ranges:
            for alias in aliases:
                properties[key + "=" + alias] = ranges
                properties[short + "=" + alias] = ranges


# Intern identical suffixes. Each node stores a terminal property mask
# followed by sorted (scalar, child offset) pairs for binary search.
root = {}
masks = {}
for i, key in enumerate(("Basic_Emoji", "Emoji_Keycap_Sequence", "RGI_Emoji_Modifier_Sequence",
                         "RGI_Emoji_Flag_Sequence", "RGI_Emoji_Tag_Sequence",
                         "RGI_Emoji_ZWJ_Sequence", "RGI_Emoji")):
    masks[key] = 1 << i
    properties[key] = intervals(key, mask=masks[key])

nodes = {}
sequences = bytearray()


def intern(node):
    edges = [(key, intern(node[key])) for key in sorted(node.keys() - {None})]
    record = struct.pack("<BH", node.get(None, 0), len(edges))
    record += b"".join(struct.pack("<IH", scalar, child) for scalar, child in edges)
    if record not in nodes:
        nodes[record] = len(sequences)
        sequences.extend(record)
    return nodes[record]


start = intern(root)
sequences = struct.pack("<H", start) + sequences


def encode(number):
    while number >= 128:
        yield (number & 127) | 128
        number >>= 7
    yield number


# Shared lists of sorted ranges encoded as alternating gap and length.
offsets = {}
data = bytearray()
directory = bytearray()
for name, ranges in sorted(properties.items()):
    if ranges not in offsets:
        offsets[ranges] = len(data)
        data.extend(struct.pack("<H", len(ranges)))
        base = 0
        for lo, hi in ranges:
            data.extend(encode(lo - base))
            data.extend(encode(hi - lo))
            base = hi + 1
    directory.append(len(name))
    directory.extend(name.encode("ascii"))
    assert offsets[ranges] < 1 << 24
    directory.extend(struct.pack("<I", offsets[ranges] | masks.get(name, 0) << 24))
directory.append(0)


def literal(blob):
    return ''.join(chr(x) if 32 <= x <= 126 and x not in (34, 92) else f'\\x{x:02x}' for x in blob)


out = Path("src/unicode_data.goose")
with out.open("w") as f:
    f.write("// Unicode 17.0 character property ranges, generated by scripts/generate_unicode.py.\n")
    f.write("// Copyright © 2016-2025 Unicode, Inc. Unicode-3.0, see THIRD-PARTY-NOTICES.md.\n")
    for section, blob in (("aliases", directory), ("ranges", data), ("sequences", sequences)):
        f.write(f"\nfn unicode_{section}(out: u8[>..]&) {{\n")
        for i in range(0, len(blob), 384):
            f.write('    out.append("' + literal(blob[i:i+384]) + '");\n')
        f.write("}\n")
print(f"{len(properties)} names, {len(offsets)} range lists, {len(directory) + len(data) + len(sequences)} bytes")

# Compiler-only tables for validating literal and escaped identifiers.
# Fixed-width scalar pairs allow binary search without arena allocation.
with out.open("a") as f:
    for key in ("ID_Start", "ID_Continue"):
        blob = b"".join(struct.pack("<II", *pair) for pair in properties[key])
        f.write(f'\nfn unicode_{key.lower()}() -> const u8[:] {{\n')
        f.write('    return "' + literal(blob) + '";\n}\n')

# ECMAScript canonicalization differs between Unicode and legacy regexps.
# Enumerate each equivalence class as a cycle so range tests also work
# for classes with more than two members (e.g. K, k, Kelvin sign).
fold = api("u_foldCase", integer, integer, integer)
upper = api("u_strToUpper", integer, pointer, integer, pointer, integer, cstring, pointer)


def case_cycles(unicode):
    classes = {}
    out = (c.c_uint16 * 8)()
    error = integer()
    for cp in range(0x110000 if unicode else 0x10000):
        if unicode:
            mapped = fold(cp, 0)
        else:
            length = upper(out, len(out), c.byref(c.c_uint16(cp)), 1, b"", c.byref(error))
            assert error.value <= 0
            if length != 1 or (cp >= 128 and out[0] < 128):
                continue
            mapped = out[0]
        if cp != mapped:
            classes.setdefault(mapped, [mapped]).append(cp)
    edges = {}
    for points in classes.values():
        for src, dst in zip(points, points[1:] + points[:1]):
            assert src not in edges
            edges[src] = dst
    records = bytearray()
    last = -1
    for cp, mapped in sorted(edges.items()):
        if cp <= last:
            continue
        last = cp
        if mapped == cp + 1 and edges.get(mapped) == cp:
            while edges.get(last) == last + 1 and edges.get(last + 1) == last:
                last += 2
            last -= 1
            delta = -2147483648
        else:
            delta = mapped - cp
            while edges.get(last + 1) == last + 1 + delta:
                last += 1
        records.extend(struct.pack("<IIi", cp, last, delta))
    return records


with out.open("a") as f:
    for mode in ("unicode", "legacy"):
        blob = case_cycles(mode == "unicode")
        print(f"{mode} folding table: {len(blob)} bytes")
        f.write(f'\nfn unicode_fold_{mode}(out: u8[>..]&) {{\n')
        for i in range(0, len(blob), 384):
            f.write('    out.append("' + literal(blob[i:i+384]) + '");\n')
        f.write("}\n")

# String casing uses full mappings, including expansions. Pack a range
# as (first << 10 | last-first, value) for a single binary search.
def packed_ranges(entries):
    data = bytearray()
    last = -1
    for cp, value in sorted(entries.items()):
        if cp <= last:
            continue
        last = cp
        while last - cp < 1023 and entries.get(last + 1) == value:
            last += 1
        data.extend(struct.pack("<Ii", cp << 10 | (last - cp), value))
    return struct.pack("<I", len(data) // 8) + data


def write_table(f, name, data):
    print(f"{name}: {len(data)} bytes")
    f.write(f'\nfn unicode_{name}(out: u8[>..]&) {{\n')
    for i in range(0, len(data), 384):
        f.write('    out.append("' + literal(data[i:i+384]) + '");\n')
    f.write("}\n")


def characters(prop):
    for lo, hi in properties[prop]:
        yield from range(lo, hi + 1)


def full_mapping(convert, cp):
    src = chr(cp).encode("utf-16-le")
    buf = (c.c_uint16 * 8)()
    error = integer()
    n = convert(buf, len(buf), src, len(src) // 2, b"", c.byref(error))
    assert error.value <= 0
    return bytes(buf)[:2*n].decode("utf-16-le")


lower = api("u_strToLower", integer, pointer, integer, pointer, integer, cstring, pointer)
combining = api("u_getCombiningClass", c.c_uint8, integer)
context = {}
for bit, key in enumerate(("Cased", "Case_Ignorable", "Soft_Dotted")):
    for cp in characters(key):
        context[cp] = context.get(cp, 0) | 1 << bit
for cp in range(0x110000):
    ccc = combining(cp)
    if ccc:
        context[cp] = context.get(cp, 0) | (ccc << 8)

with out.open("a") as f:
    write_table(f, "context", packed_ranges(context))
    expansions = bytearray()
    for label, func in (("Lower", lower), ("Upper", upper)):
        mappings = {}
        for cp in characters("Changes_When_" + label + "cased"):
            text = full_mapping(func, cp)
            if len(text) == 1:
                mappings[cp] = ord(text) - cp
            else:
                assert len(text) in (2, 3)
                mappings[cp] = 0x110000 + len(expansions)
                expansions += struct.pack("<I", len(text))
                for char in text:
                    expansions += struct.pack("<I", ord(char))
        write_table(f, label.lower(), packed_ranges(mappings))
    write_table(f, "expansions", expansions)

# Fully decomposed mappings exclude Hangul syllables, which have a simple
# arithmetic representation. Keep the compatibility table as a delta.
error = integer()
nfc = api('unorm2_getNFCInstance', pointer, pointer)(c.byref(error))
nfkc = api('unorm2_getNFKCInstance', pointer, pointer)(c.byref(error))
assert error.value <= 0
decompose = api('unorm2_getDecomposition', integer, pointer, integer, pointer, integer, pointer)
raw = api('unorm2_getRawDecomposition', integer, pointer, integer, pointer, integer, pointer)
compose = api('unorm2_composePair', integer, pointer, integer, integer)


def decomposition(normalizer, cp, func=decompose):
    buf = (c.c_uint16 * 64)()
    n = func(normalizer, cp, buf, len(buf), c.byref(error))
    assert error.value <= 0
    if n < 0:
        return None
    return tuple(map(ord, bytes(buf)[:2*n].decode("utf-16-le")))


sequences = bytearray()
offsets = {}


def mapping(points):
    if len(points) == 1:
        return points[0] + 1
    if points not in offsets:
        offsets[points] = 0x110001 + len(sequences)
        sequences.extend(struct.pack(f"<{1+len(points)}I", len(points), *points))
    return offsets[points]


canonical, compatibility, pairs = {}, {}, {}
for cp in (x for lo, hi in intervals("NFKD_Quick_Check", "No") for x in range(lo, hi + 1)):
    if 0xac00 <= cp <= 0xd7a3:
        continue
    base = decomposition(nfc, cp)
    compat = decomposition(nfkc, cp)
    if base:
        canonical[cp] = mapping(base)
        parts = decomposition(nfc, cp, raw)
        if len(parts) == 2 and compose(nfc, *parts) == cp:
            pairs[parts] = cp
    if compat != base:
        compatibility[cp] = mapping(compat)
with out.open("a") as f:
    write_table(f, "canonical", packed_ranges(canonical))
    write_table(f, "compatibility", packed_ranges(compatibility))
    write_table(f, "decompositions", sequences)
    write_table(f, "pairs", struct.pack("<I", len(pairs)) + b"".join(
        struct.pack("<III", a, b, cp) for (a, b), cp in sorted(pairs.items())))
