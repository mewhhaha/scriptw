"""Measure JSON parsing, serialization and complete API batches against another native build."""
import json

from bench_standalone import fixture
from bench_strings import benchmark


def programs():
    # Keep parse and stringify separate. Use the same input bytes on both
    # builds, accumulate a result from every iteration, and compare the
    # complete final value and checksum against Node.
    rows = [{"id": i, "customer": f"Zoë {i}", "paid": i % 2 == 0,
             "total": 1500 + i, "ref": None} for i in range(160)]
    nested = [{"id": i, "items": [{"name": "tea", "price": 1299, "ids": [i, 3, 4]},
                                  {"name": "Cake", "price": 130, "ids": [3, 6]}]}
              for i in range(50)]
    for name, value, count, read in [
        ("integers", list(range(-512, 512)), 300, "last[i%1024]"),
        ("prices", [i / 100 for i in range(1, 513)], 100, "last.length"),
        ("fractions", [i / 7 for i in range(512)], 24, "last.length"),
        ("line-items", [{"cost": i / 100, "id": i, "discount": i / 10}
                        for i in range(80)], 240, "last[i%80].id"),
        ("rows", rows, 180, "last[i%160].total"),
        ("nested", nested, 180, "last[i%50].items[0].price"),
        ("wide", {f"column{i}": i for i in range(1024)}, 45, "last.column123"),
        ("escaped", ['A\n"B\tC\\x 😀' + str(i) for i in range(512)], 150, "last.length"),
        ("small", {"event": "dispatch", "id": 327, "enabled": True, "attempts": 8}, 40000, "last.id"),
    ]:
        text = json.dumps(value, ensure_ascii=False, separators=(",", ":"))
        setup = f"const text={json.dumps(text, ensure_ascii=False)};let last,sum=0;"
        loop = f"for(let i=0;i<{count};i++)"
        yield f"parse-{name}", (setup + loop + "{last=JSON.parse(text);sum+=" + read
                                + ";}print(sum,JSON.stringify(last));")
        yield f"stringify-{name}", (setup + "const data=JSON.parse(text);" + loop
                                    + "{last=JSON.stringify(data);sum+=last.length;}print(sum,last);")

    yield from api_programs()


def api_programs():
    for name in ("edge-json-api.js", "edge-nested-result.js"):
        js = fixture(name).decode().rstrip()
        tail = "print(JSON.stringify(run()));"
        if not js.endswith(tail):
            raise ValueError(f"Unrecognized entry point in {name}")
        yield name, (js[:-len(tail)] + "let last;for(let i=0;i<400;i++)last=run();"
                     "print(JSON.stringify(last));")


if __name__ == "__main__":
    benchmark(programs(), __doc__)
