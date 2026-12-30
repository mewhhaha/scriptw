"""Measure literal string splitting and a JSON-lines parser on native Scriptw."""

import json

from bench_strings import benchmark


def programs():
    # Keep one result from every split and verify the complete final array.
    records = [json.dumps({"id": i, "name": "green tea 🍵", "price": 1500 + i,
                           "available": True}, ensure_ascii=False) for i in range(128)]
    lines = "\r\n".join(records)
    for name, text, sep, rounds in [
        ("crlf", lines + "\r\n", "\r\n", 300),
        ("parse", lines, "\r\n", 300),
        ("missing", "\n".join(records), "\r\n", 300),
        ("short", "name :: value", " :: ", 40000),
        ("dense", "a," * 256, ",", 1000),
    ]:
        parse = ".map(s => JSON.parse(s).price)" if name == "parse" else ""
        read = "item" if parse else "item.length"
        yield name, f"""
            const text = {json.dumps(text)};
            let sum = 0, last;
            for (let i=0; i<{rounds}; ++i) {{
                last = text.split({json.dumps(sep)}){parse};
                const item = last[i % last.length];
                sum += last.length + {read};
            }}
            print(sum, JSON.stringify(last));
        """


if __name__ == "__main__":
    benchmark(programs(), __doc__)
