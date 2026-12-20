"""Compare string operations in two native Scriptw builds on Linux."""
import argparse
import json
import os
from pathlib import Path
import resource
import statistics
import subprocess
import tempfile


def workloads():
    # Keep the results live. The length sum covers every iteration and
    # the final serialized value detects changes to the string content.
    for name, value, count in [
        ("plain", "abcdef" * 65, 6000),
        ("escape", "a\nb\t" * 120, 500),
        ("tiny", "tag", 50000),
        ("uni", "a𐀀\udeff\n\té" * 40, 600),
    ]:
        yield name, json.dumps(value), "JSON.parse(t)", count

    # Mixed primitives and numbers require observable element conversions.
    # Rotate delimiters so each full CSV result depends on the iteration.
    ids = list(range(2048))
    mixed = [None if i % 5 == 0 else f"cat{i}" if i % 2 == 0 else i for i in ids]
    for name, row in [("ids", ids), ("mixed", mixed), ("strings", list(map(str, ids)))]:
        yield name, row, 't.join(i % 2 ? "," : "|")', 4

    # Build complete responses with incremental writes, including row setup.
    yield "rows", 2000, """(function render(count) {
        const rows = [];
        for (let j=0; j<count; j++) rows.push({id:j, title:"Green tea 茶 " + j});
        let html = "<ul>";
        for (const row of rows) {
            html += '<li data-id="' + row.id + '">' + row.title + '</li>';
        }
        return html + "</ul>";
    })(t)""", 1

    html_replace = """t.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;").replaceAll("'", "&#39;")"""
    yield "replText", "Green tea and Cake " * 200, html_replace, 70
    yield "replHTML", 'Green tea 茶 & "cake" <b>ok</b> ' * 120, html_replace, 12
    yield "replShort", "Ada & Zoë", html_replace, 6000
    yield "lines", "Tea 茶\r\nCake\r\n" * 200, r't.replaceAll("\r\n","\n")', 40

    escape = """t.split("&").join("&amp;").split("<").join("&lt;").split(">").join("&gt;").split('"').join("&quot;").split("'").join("&#39;")"""
    yield "clean", "green tea", escape, 120000
    yield "html", "<&>o\"'&bé" * 12, escape, 12000
    yield "cascade", "&a%" * 35, 't.split("&").join("aa").split("a").join("%").split("%").join("x!")', 16000
    for name, value in [
        ("plainuri", "hello" * 70),
        ("early", "%20" + "a" * 512),
        ("late", "a" * 512 + "%20"),
        ("dense", "%20%2F" * 80),
        ("uniuri", "茶+%20%F0%90%80%80" * 18),
    ]:
        yield name, value, "decodeURIComponent(t)", 6000


def child_seconds():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def programs():
    for name, value, expression, count in workloads():
        yield name, (
            f"let t={json.dumps(value)};let s=0;let last;"
            f"for(let i=0;i<{count};i++){{last={expression};s+=last.length}}"
            "print(s,JSON.stringify(last));"
        )

    # Each traversal visits the same 4096 characters in a different order.
    for name, index in [("forward", "i"), ("reverse", "mask-i"), ("random", "(i*179)&mask")]:
        yield f"ascii-{name}", f"""
            const text = "item=938&qty=05;".repeat(256);
            const mask = text.length-1;
            let sum = 0;
            for (let i=0; i<=mask; ++i) sum += text.charCodeAt({index});
            print(sum);
        """


def compare(folder, args, name, src):
    expected = subprocess.check_output(["node", "-e", "const print=console.log;" + src], timeout=30)
    samples = {"previous": [], "current": []}
    for label, cli in zip(samples, [args.previous, args.current]):
        subprocess.run(
            [cli, "precompile", "-", "-o", folder / label],
            input=src.encode(), check=True, timeout=60,
        )
    affinity = os.sched_getaffinity(0)
    try:
        if args.cpu is not None:
            os.sched_setaffinity(0, {args.cpu})
        for i in range(args.rounds + 2):
            for label in (reversed(samples) if i % 2 else samples):
                start = child_seconds()
                output = subprocess.check_output([folder / label], timeout=30)
                elapsed = (child_seconds() - start) * 1000
                if output != expected:
                    raise ValueError(f"{name} produced unexpected output with {label}")
                if i >= 2:
                    samples[label].append(elapsed)
    finally:
        os.sched_setaffinity(0, affinity)
    old, new = map(statistics.median, samples.values())
    print(f"{name:<21} {old:8.2f} {new:8.2f} {100 * (new / old - 1):+7.1f}%", flush=True)
    return samples


def benchmark(cases, description):
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("--previous", required=True, type=Path)
    parser.add_argument("--current", type=Path, default=Path("build/bin/scriptw"))
    parser.add_argument("--cpu", type=int, help="Pin timed processes to a logical CPU")
    parser.add_argument("--rounds", type=int, default=14)
    parser.add_argument("--json", type=Path, help="Write individual CPU milliseconds")
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    print("Child CPU milliseconds per process")
    print("Case                  Previous  Current   Change")
    with tempfile.TemporaryDirectory() as tmp:
        samples = {
            name: compare(Path(tmp), args, name, src)
            for name, src in cases
        }
    if args.json:
        args.json.write_text(json.dumps(samples, indent=2) + "\n")


if __name__ == "__main__":
    benchmark(programs(), __doc__)
