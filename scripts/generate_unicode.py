"""Regenerate the RegExp character property tables from ICU 78 (Unicode 17).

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
range_count = api("uset_getRangeCount", integer, pointer)
item = api("uset_getItem", integer, pointer, integer, pointer, pointer, pointer, integer, pointer)


def intervals(key, value=""):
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
    directory.extend(struct.pack("<I", offsets[ranges]))
directory.append(0)


def literal(blob):
    return ''.join(chr(x) if 32 <= x <= 126 and x not in (34, 92) else f'\\x{x:02x}' for x in blob)


out = Path("src/unicode_data.goose")
with out.open("w") as f:
    f.write("// Unicode 17.0 character property ranges, generated by scripts/generate_unicode.py.\n")
    f.write("// Copyright © 2016-2025 Unicode, Inc. Unicode-3.0, see THIRD-PARTY-NOTICES.md.\n")
    for section, blob in (("aliases", directory), ("ranges", data)):
        f.write(f"\nfn unicode_{section}(out: u8[>..]&) {{\n")
        for i in range(0, len(blob), 384):
            f.write('    out.append("' + literal(blob[i:i+384]) + '");\n')
        f.write("}\n")
print(f"{len(properties)} names, {len(offsets)} range lists, {len(directory) + len(data)} bytes")
