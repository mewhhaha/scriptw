"""Measure marking across a caller heap and a nested allocating loop."""

from bench_strings import benchmark


def programs():
    # Keep records in the caller, then install younger references in them
    # while the inner loop collects. Read all records after the last GC.
    for count in (32, 4096, 16384):
        yield (
            f"caller-{count}",
            f"""
function churn(roots) {{
    let sum = 0;
    for (let i=0; i<500000; i++) {{
        const item = {{id:i, value:i+1}};
        if (i % 31 === 0) roots[(i / 31) % roots.length].child = item;
        sum += item.value;
    }}
    return sum;
}}
function outer() {{
    const roots = [];
    for (let i=0; i<{count}; i++) roots.push({{id:i, child:{{value:i}}}});
    let sum = churn(roots);
    for (const root of roots) sum += root.id + root.child.value;
    print(sum);
}}
outer();
""",
        )


if __name__ == "__main__":
    benchmark(programs(), __doc__)
