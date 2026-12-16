"""Generate Temporal month boundaries from the local ICU 78 data."""
import base64
import datetime
import ctypes as c
from pathlib import Path
import struct

icu = c.CDLL("libicui18n.so.78")
integer = c.c_int32
pointer = c.c_void_p
def api(name, result, *args):
    f = getattr(icu, "ucal_" + name + "_78")
    f.argtypes = args
    f.restype = result
    return f

create = api("open", pointer, pointer, integer, c.c_char_p, integer, pointer)
destroy = api("close", None, pointer)
set_time = api("setMillis", None, pointer, c.c_double, pointer)
field = api("get", integer, pointer, integer, pointer)
limit = api("getLimit", integer, pointer, integer, integer, pointer)
YEAR, MONTH, DAY, EXTENDED_YEAR, LEAP_MONTH, ORDINAL_MONTH = 1, 2, 5, 19, 22, 23
ACTUAL_MAXIMUM = 5

class Calendar:
    def __init__(self, name):
        self.err = integer()
        self.status = c.byref(self.err)
        self.id = create("UTC".encode("utf-16le"), 3, ("en@calendar=" + name).encode(), 0, self.status)
        if not self.id or self.err.value > 0:
            raise RuntimeError(self.err.value)
    def get(self, day):
        set_time(self.id, day * 86400000, self.status)
        result = [field(self.id, k, self.status) for k in (EXTENDED_YEAR, ORDINAL_MONTH, MONTH, LEAP_MONTH, DAY)]
        result.append(limit(self.id, DAY, ACTUAL_MAXIMUM, self.status))
        if self.err.value > 0:
            raise RuntimeError(self.err.value)
        return result
    def close(self):
        destroy(self.id)

def persian_start(year):
    return -492268 + 365 * (year - 1) + (8 * year + 21) // 33


def solar_corrections():
    """A bit means that the arithmetic Persian year starts one day later than ICU."""
    cal = Calendar("persian")
    result = bytearray(512)
    try:
        for year in range(4096):
            y, month, _, _, day, _ = cal.get(persian_start(year) + 10)
            assert y == year and month == 0 and day in (11, 12)
            result[year // 8] |= (day - 11) << (year % 8)
    finally:
        cal.close()
    return result


def month_table(name, first, last, approximate_day):
    """Eight bytes per year. Store a day number, thirteen month lengths,
    and the inserted month ordinal."""
    cal = Calendar(name)
    day = approximate_day
    while cal.get(day)[0] < first:
        day += 30
    y, ordinal, _, _, d, _ = cal.get(day)
    assert (y, ordinal) == (first, 0), (name, y, ordinal, d)
    day -= d - 1
    table = bytearray()
    try:
        for year in range(first, last + 1):
            start = day
            mask = leap = 0
            for i in range(13):
                y, ordinal, month, inserted, d, length = cal.get(day)
                if i == 12 and y == year + 1:
                    break
                assert (y, ordinal, d) == (year, i, 1), (name, year, i, day, y, ordinal, d)
                assert length in (29, 30)
                if inserted:
                    assert not leap
                    leap = i + 1
                mask |= (length - 29) << i
                day += length
            assert bool(leap) == (day - start > 360)
            table.extend(struct.pack("<iI", start, mask | leap << 13))
    finally:
        cal.close()
    return table


# ICU4X icu_calendar_data 2.0.0, CalendarChineseV1 and CalendarDangiV1.
# Retain the three-byte year records for 1900..2149 as data. These are
# the modern boundaries used by Scriptw before the Goose rewrite.
# Copyright © 2016-2025 Unicode, Inc. Unicode-3.0, see THIRD-PARTY-NOTICES.md.
MODERN = {
    "chinese": (
        "0jYZUgc+pQ4oStYUSwY4mwogWrUMagUyWQscUncGUgcsJfsWJQs8Swokq9QOrQI0awUeaWsIqQ0ukh0bkg5AJQ0o"
        "TdoSVgo4tgIitbUK1AYyqQ4ckn4Ikg4sJu0WKwU6VwokttIOWgs01AYgyY4KSQcukxYZkwo+KwUoW+oQrQo2agUi"
        "VbsMpAsySQsck3oGlQosLRUVNgU6rQokqtUQsgU0pQ0eSp0KSg0wlSoZlwo8VgUoteoS1Qo20gYipa4MpQ4ySgYc"
        "l4wEmwoqWhUXagU6aQskUtcQUgs2JQseS7YISwouqzQZrQI8bQUmaesSqQ04kg0iJb0MJQ0yTXodVgpAtgIqteUU"
        "1QY6qQ4kkt4Qkg42Jg0gVooIVwos1jQZWgM+1QYmydYSSQc4kwYiK7UKKwUwWwoaWnUGagUqVRsVpAs8SQsmk9oO"
        "lQo0LQUeraoItQosqlUZ0gU+pQ0oSv0SSg04lQwiLrUMVgUwtQoasnUG0gYspe4UJQc6SwYkl8wOqwwyWgUe1ooI"
        "aQsuUpcZUgs+JQsoS/oSSwo2qwQgW8UKrQUwagsaUnsGkg0sJR0XJQ06VQokrdQOtgQ0tQUcqo0IyQ4ukj4bkg4+"
        "Jg0oVuoSVwo2VgUg1aYKVQcwSQcck44EkwYqKxUVKwU6WwoiWtUOagU0ZQseSrcISgsulToZlQo+LQUmreoQtQo2"
        "qgUipasKpQ0wSg0clZwGlgwqThkVVgU6tQokstUO0gY0pQ4eSq4KiwYslywXqwQ8WwUm1uoQags2UgciJbcMRQsw"
        "iwoam3QEqwQqWwkVrQU6qgsmUtsSkg02JQ0gS7oKVQowrVQZtgQ+tQYoqu0UyQ44kg4kJr0OKg00VgoctpQGVgUs"
        "1QoXVQs6Sgcmk84QlQY2KwUeV6oImwouWpUbagU+ZQsoSvcUSgs6FQsiK9UMTQUyrQocanUGqgUspQsXpQ08Sg0m"
        "Fd0QFg02TgkgraoI1goutJUb0gZApQ4o"
    ),
    "dangi": (
        "0jYZUgc+pQ4oSs4USwU4lwogVrUMagUyVQscUncGUgcsJfcWJQs8Swokm9IOrQo0agUgaWsIqQsuUhsbkg1AJQ0o"
        "TdoSVgk4tQIirbUK1AYyqQ0ckn0Ikg4sJu0WJwU6VwokttIO2go01AYgqY4KSQcukxYZkwo+KwUoW+oQbQk2agsi"
        "VLsOpAsySQsck3oGlQosKxUVLQU6rQokatUQsg00pA0gSZ0KSg0wlToZlgo+VgUoteoS1Qo20gYipa4MpQ4ySg4c"
        "lowGmwoqVhUXagU6WQskUtcQUgc2JQceS7YISwouqzIZrQI8awUmaesSqQ04kg0iJbsMJQ0yTXodVgpAtgIqrfUU"
        "1AY8qQ0kkt0Qkg42Jg0gVooIVwostjIZWgs+1AYoyc4SSQc4kwYiJ7UKKwUwWwoaWnUGagMqVRsVpAs8SQsmk9oO"
        "lQo0LQUeXYoIrQosqlUZ0gU+pQ0oSt0SSg04lQoiLbUMVgUwtQoaqnUG0gYspe4UpQ46Sg4mlswQmwwyWgUe1YoI"
        "aQsuUpcZUgc+JQsoS/YSSwo2qwQgW8UKbQUwaQsaUnsGkg0sJR0XJQ06TQokrdQOtgI0tQUcqY0IqQ4ukj0bkg4+"
        "Jg0oVuoSVwo21gQgtaYK1QYwyQ4cko4GkwYqKxUVKwU6WwoiWtUOagU0VQseSbcISQsukzoZlQo+LQUmreoQtQo2"
        "qgUipasKpQ0wSg0clZoGlQwqLhUVVgU6tQokstUO0gY0pQ4eSr4KSgYulywXqww8WgUo1eoQaQs2UgcipbYMJQsw"
        "SwYal5QEqwQqWwUVrQU6aQsmUtsSkg02JQ0gS7oKVQowrVQZtgQ+tQUoqu0UyQ44kg4kJb0OJg00VgocrpQG1gQs"
        "1QoX1QY6yQYmk84QkwY2KwUeV6oIWwouWlUbagU+ZQsoSvcUSQs6lQoiK9UMLQUyrQocanUGqgUspQsXpQ08Sg0m"
        "ldwQlgw2TgkgraoItQouspUb0gZApQ4o"
    ),
}


def mean_new_year(year, offset):
    """Check joins against the ICU4X mean-term model used in rt_calendar."""
    day = 86400000
    solar = day * 146097 // 400
    month = day * 295305888531 // 10000000000
    term = 945848640000 + offset + (year - 2000) * solar
    reference = 947182440000 + offset
    end = (term // day + 1) * day - 1
    moon = reference + ((end - reference) // month) * month
    remaining = 2
    leap = False
    while remaining or (not leap and (moon + month) // day <= term // day):
        moon += month
        if not leap and moon // day <= term // day:
            leap = True
        else:
            remaining -= 1
            term += solar // 12
    return moon // day


def modern_boundaries(name, table, first):
    """Replace the modern interval and check both joins to the wider data."""
    modern = base64.b64decode(MODERN[name])
    epoch = datetime.date(1970, 1, 1)
    expected = None
    for i in range(len(table) // 8):
        year = first + i
        start, bits = struct.unpack_from("<iI", table, 8 * i)
        if 1900 <= year < 2150:
            pos = (year - 1900) * 3
            bits = int.from_bytes(modern[pos:pos + 3], "little")
            start = (datetime.date(year, 1, 19) - epoch).days + (bits >> 17)
        # Píngqì and the astronomical data must join on one civil day.
        if year in (1601, 2599):
            old, new = {"chinese": (27940000, 28800000), "dangi": (30472000, 32400000)}[name]
            assert start == mean_new_year(year, old if year < 1900 else new)
        if expected is not None:
            assert start == expected, (name, year, start, expected)
        bits &= 0x1ffff
        leap = bool(bits >> 13)
        struct.pack_into("<iI", table, i * 8, start, bits)
        expected = start + 29 * (12 + leap) + (bits & 8191).bit_count()


def literal(blob):
    return ''.join(chr(x) if 32 <= x <= 126 and x not in (34, 92) else f'\\x{x:02x}' for x in blob)


def main():
    data = {"persian": solar_corrections()}
    for key, name, first, last, approx in [
        ("umalqura", "islamic-umalqura", 1300, 1600, -32000),
        ("chinese", "chinese", 1600, 2599, -135300),
        ("dangi", "dangi", 1600, 2599, -135300),
    ]:
        data[key] = month_table(name, first, last, approx)
        if key in MODERN:
            modern_boundaries(key, data[key], first)
        print(name, len(data[key]), flush=True)
    with Path("src/calendar_data.goose").open("w") as f:
        f.write("// Calendar boundaries generated by scripts/generate_calendars.py from ICU 78.\n")
        f.write("// Copyright © 2016-2025 Unicode, Inc. Unicode-3.0, see THIRD-PARTY-NOTICES.md.\n")
        for key, blob in data.items():
            f.write(f"\nfn calendar_{key}(out: u8[>..]&) {{\n")
            for i in range(0, len(blob), 384):
                f.write('    out.append("' + literal(blob[i:i+384]) + '");\n')
            f.write("}\n")


if __name__ == "__main__":
    main()
