"""Measure region sweeping across native heaps with different survivor spacing."""

from bench_peers import cases
from bench_strings import benchmark


def programs():
    # Keep one changing survivor per stride in a bounded ring. Overwrite
    # older roots and checksum the remaining records after repeated GC.
    for stride in (1, 16, 128, 1024):
        yield (
            f"stride-{stride}",
            f"""
const keep = [];
let sum = 0;
for (let i=0; i<500000; i++) {{
    const item = {{i, next:i+1, previous:i-1}};
    if (i % {stride} === 0) keep[(i / {stride}) % 2048] = item;
    sum += item.next;
}}
for (const item of keep) sum += item.i + item.previous;
print(sum);
""",
        )
    for name, source, _, count in cases(1024):
        if count:
            yield name, source.replace("print(elapsed);", "print(1);")


if __name__ == "__main__":
    benchmark(programs(), __doc__)
