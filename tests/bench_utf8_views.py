"""Replay a profiled sequence of nonfatal TextDecoder calls in one render."""

import argparse
import json
import lzma
import os
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path

from bench_decoder_gc import serve
from bench_split_worker import build, sha
from bench_worker_tiers import orders, view_sources
from scriptw_embed import Linker
from test_react import FIXTURES, SCRIPTW, run


def replay(profile, direct):
    lengths = profile["lengths"][2]
    offsets = profile["offsets"][2]
    high = profile["high"][2]
    if not lengths or len(lengths) != len(offsets) or profile["counts"]["invalid"][2]:
        raise ValueError(
            "Expected a complete, valid UTF-8 profile for the first HTML response"
        )
    # Synthetic payloads match the first HTML response's lengths and address
    # residues. Include one two-byte scalar in each non-ASCII input.
    expected = "".join(
        ("é" + "A" * (n - 2)) if i in high else "A" * n for i, n in enumerate(lengths)
    )
    source = f"""
import {{decode}} from "scriptw:utf8";
const decoder = new TextDecoder();
const views = [];
const lengths = {json.dumps(lengths)};
const offsets = {json.dumps(offsets)};
const high = {json.dumps(high)};
for (let i = 0; i < lengths.length; i++) {{
    const n = lengths[i], off = offsets[i];
    const buffer = new Uint8Array(n + off + 1).fill(255);
    const v = buffer.subarray(off, off + n);
    v.fill(65);
    if (high.includes(i)) {{ v[0] = 195; v[1] = 169; }}
    views.push(v);
}}
const results = [];
export function render(path) {{
    for (let i = 0; i < views.length; i++)
        results[i] = {"decode" if direct else "decoder.decode"}(views[i]);
    return path === "/check" ? results.join("") : results[0];
}}
"""
    return source, expected, expected[: lengths[0] - int(0 in high)]


def measure(args, work, stack, profile):
    dd = args.dd.resolve()
    sources = [
        FIXTURES / "utf8.mjs",
        FIXTURES / "host.mjs",
        dd / "src/dd_url.js",
        dd / "src/dd_web_runtime.js",
    ]
    cases = {}
    batch = 12 if args.workerd else 32
    report = {
        "cpus": sorted(os.sched_getaffinity(0)),
        "batch": batch,
        "hashes": {},
        "samples": [],
    }
    for key in ["previous", "intermediate", "split", "direct", "unchanged"]:
        compiler = (
            args.previous.resolve()
            if key in ("previous", "intermediate", "direct")
            else SCRIPTW
        )
        dest = work / key
        dest.mkdir()
        preloads = sources
        if key == "intermediate":
            preloads = view_sources(dest, sources)
        elif key == "split":
            preloads = [FIXTURES / "utf8-range.mjs", *sources[1:]]
        source, check, expected = replay(profile, key == "direct")
        entry = dest / "lazy.mjs"
        entry.write_text(source)
        if args.workerd:
            build(dest, "bundled", compiler, preloads)
            module = dest / "bundled/app.wasm"
            host = module.parent / "host.mjs"
            prefix, sep, _ = host.read_text().partition("    const [code,mime")
            if not sep:
                raise ValueError("Unexpected Worker fixture")
            host.write_text(prefix + "    return new Response(text);\n  }\n};\n")
            cases[key] = stack.enter_context(
                serve(
                    module.parent,
                    args.workerd.resolve(),
                    expected.encode(),
                    check=check.encode(),
                )
            )
        else:
            module = dest / "app.wasm"
            flags = [x for src in preloads for x in ("--preload", src)]
            run(compiler, "build", "embedded", *flags, entry, "-o", module)
            library = module.with_suffix(".so")
            run(args.aot, module, "--backend", "x64", "--cdylib", "-o", library)
            cases[key] = stack.enter_context(Linker().link(library).instantiate())
            if cases[key].call("render", "/check") != check:
                raise ValueError(f"{key} full sequence mismatch")
        report["hashes"][key] = sha(module)

    for i, order in enumerate(orders(list(cases), args.trials + 8)):
        sample = {}
        for key in order:
            case = cases[key]
            if args.workerd:
                sample[key] = sum(case() for _ in range(batch)) / batch
            else:
                start = time.process_time_ns()
                results = [case.call("render", "warm") for _ in range(batch)]
                sample[key] = (time.process_time_ns() - start) / batch
                if any(text != expected for text in results):
                    raise ValueError(f"{key} result mismatch")
        if i >= 8:
            report["samples"].append(sample)
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--profile", type=Path, required=True)
    parser.add_argument("--previous", type=Path, required=True)
    parser.add_argument("--trials", type=int, default=50)
    parser.add_argument("--json", type=Path, required=True)
    runner = parser.add_mutually_exclusive_group(required=True)
    runner.add_argument("--workerd", type=Path)
    runner.add_argument("--aot", type=Path)
    args = parser.parse_args()
    if args.trials < 1:
        parser.error("--trials must be positive")
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        if args.profile.suffix == ".xz":
            with lzma.open(args.profile, "rt") as source:
                profile = json.load(source)
        else:
            profile = json.loads(args.profile.read_text())
        result = measure(args, Path(tmp), stack, profile)
    args.json.write_text(json.dumps(result) + "\n")
