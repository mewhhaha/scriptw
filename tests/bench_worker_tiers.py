"""Measure the cost and payback of Wasm tiering in the split React Router Worker."""
import argparse
import json
import os
import platform
import re
import tempfile
from contextlib import ExitStack, closing
from datetime import datetime, timezone
from pathlib import Path

from bench_split_worker import build, reference_requests, response_steps, sha, trial
from profile_decoder_inputs import variant as decoder_variant
from profile_worker_functions import body_sizes, trace_rows
from test_react import FIXTURES, ROOT, ROUTES, SCRIPTW, run


def view_sources(work, sources):
    """Pass DD's normalized view directly to the ordinary Wasm decoder."""
    return decoder_sources(work, sources, FIXTURES / "utf8-view.mjs",
                           "if (!fatal && $ && $.utf8DecodeView) return $.utf8DecodeView(u8);")


def decoder_sources(work, sources, adapter, hook):
    """Install a test hook in a temporary DD copy, leaving the oracle unchanged."""
    runtime = sources[-1].read_text()
    anchor = "    if (!fatal && $ && $.utf8Decode) return $.utf8Decode(u8.buffer, u8.byteOffset, u8.byteLength);"
    if runtime.count(anchor) != 1:
        raise ValueError("Unexpected DD UTF-8 decoder")
    patched = work / "strict_dd_web_runtime.js"
    patched.write_text(runtime.replace(anchor, "    " + hook + "\n" + anchor))
    return [sources[0], adapter, *sources[1:-1], patched]


def input_sources(work, sources, adapter, mode):
    if adapter == "view":
        sources = view_sources(work, sources)
    elif adapter == "range":
        sources = [FIXTURES / "utf8-range.mjs", *sources[1:]]
    return decoder_variant(work, sources, mode)


def strict_sources(work, sources, *, enabled=None):
    adapter = FIXTURES / "strict-utf8.mjs"
    guard = "fatal && $ && $.utf8DecodeStrict"
    if enabled is not None:
        # The boxed constants 2 and 3 use the same number of Wasm bytes.
        # Zero would change instruction lengths and move subsequent code.
        source = adapter.read_text()
        adapter = work / f"strict-{int(enabled)}.mjs"
        adapter.write_text(source + f"globalThis.__dd_typed.useStrict = {2 + int(enabled)};\n")
        guard += " && $.useStrict === 3"
    return decoder_sources(work, sources, adapter, f"if ({guard}) return $.utf8DecodeStrict(u8);")


def session(workerd, dest, chunks, expected, flags, health, *, trace=False, threads=False, sizes=None, routes=ROUTES):
    # Leave the default config untouched. Some flags invalidate workerd's
    # bootstrap cache, so retain that fact separately from Wasm tier counts.
    config = "config.capnp"
    if flags or trace:
        original = (dest / config).read_text()
        config = "control.capnp"
        options = flags + (["--trace-wasm-compilation-times"] if trace else [])
        if original.count("services =") != 1:
            raise ValueError("Expected one workerd services list")
        (dest / config).write_text(original.replace(
            "services =", f"v8Flags = {json.dumps(options)}, services ="))
    with tempfile.TemporaryFile() as output, tempfile.TemporaryFile() as errors:
        try:
            rows = trial(workerd, dest, chunks, expected, health, routes, config=config,
                         threads=threads, stdout=output, stderr=errors)
        finally:
            errors.seek(0)
            messages = errors.read().decode().splitlines()
            for line in messages:
                if "bootstrap compile cache failed its compatibility check" not in line:
                    raise RuntimeError(line)
        if not trace:
            return rows, bool(messages)
        output.seek(0)
        data = output.read()
    counts = {tier: len(re.findall(rb"using " + tier.encode() + rb",", data))
              for tier in ("Liftoff", "TurboFan")}
    if not counts["Liftoff"] or ("--liftoff-only" in flags and counts["TurboFan"]):
        raise ValueError(f"Unexpected V8 trace for {flags}: {counts}")
    if sizes is not None:
        return {f"{mod}#{i}": events for (mod, i), events in trace_rows(data.decode(), sizes).items()}
    return counts


def orders(names, trials):
    # Rotate all cases through every position. Reverse after a full cycle.
    for i in range(trials):
        shift = i % len(names)
        order = names[shift:] + names[:shift]
        if (i // len(names)) % 2:
            order.reverse()
        yield order


def interleave(workerd, cases, order, expected, threads, routes=ROUTES):
    # Rotate live instances between pairs so nearby renders see comparable
    # machine load. Each Worker retains its own heap and connection.
    sample = {name: [] for name in order}
    with ExitStack() as stack:
        streams = {}
        for name in order:
            dest, chunks, flags = cases[name]
            if flags:
                raise ValueError("Interleaving requires default engine settings")
            stream = response_steps(workerd, dest, chunks, expected, False, routes,
                                    threads=threads, interleave=True)
            streams[name] = stack.enter_context(closing(stream))
        for turn in orders(order, len(expected) // len(routes)):
            for name in turn:
                for _ in routes:
                    sample[name].append(next(streams[name]))
        for stream in streams.values():
            if next(stream, None) is not None:
                raise ValueError("Unexpected extra response")
    return sample


def measure(args, work):
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [FIXTURES / "utf8.mjs", FIXTURES / "host.mjs", dd / "src/dd_url.js",
               dd / "src/dd_web_runtime.js"]
    # Keep two responses per turn for both mixed and isolated controls.
    routes = {"mixed": ROUTES, "flight": [ROUTES[0]] * 2, "html": [ROUTES[1]] * 2}[args.mix]
    expected = reference_requests(work, worker, sources, args.pairs, routes)
    workerd = args.workerd.resolve()
    modes = {"default": []}
    if not args.default_only:
        modes["liftoff"] = ["--liftoff-only"]
    for budget in args.budget:
        modes[str(budget)] = [f"--wasm-tiering-budget={budget}"]
    trace_pairs = args.trace_pairs if args.trace_pairs is not None else min(5, args.pairs)
    report = dict(started=datetime.now(timezone.utc).isoformat(), system=platform.platform(),
                  revision=run("git", "-C", ROOT, "rev-parse", "HEAD").decode().strip()
                  if (ROOT / ".git").exists() else None,
                  cpus=sorted(os.sched_getaffinity(0)), node=run("node", "-v").decode().strip(),
                  workerd=run(workerd, "--version").decode().strip(), workerd_sha256=sha(workerd),
                  inputs={s.name: sha(s) for s in [worker, *sources, FIXTURES / "request.mjs",
                          FIXTURES / "lazy.mjs", FIXTURES / "workerd.mjs"]},
                  routes=routes, health=args.health, pairs=args.pairs, trials=args.trials,
                  columns_ns=["wall", "cpu"] + (["main"] if args.threads else []),
                  modes=modes, builds={},
                  trace_pairs=trace_pairs, trace={}, bootstrap_miss={}, samples=[])
    compilers = {"split": args.compiler}
    if args.previous:
        compilers["previous"] = args.previous
    if args.intermediate:
        compilers["intermediate"] = args.intermediate
    if args.control:
        compilers["control"] = args.control
    if args.latin1 or args.strict_utf8:
        report["inputs"]["latin1.mjs"] = sha(FIXTURES / "latin1.mjs")
    cases = {}
    for key, compiler in compilers.items():
        compiler = compiler.resolve()
        enable = args.strict_utf8 or (args.latin1 and key != "previous")
        preloads = [sources[0], FIXTURES / "latin1.mjs", *sources[1:]] if enable else sources
        strict = args.strict_utf8 and key != "previous"
        if strict or args.strict_control:
            preloads = strict_sources(work, preloads, enabled=strict if args.strict_control else None)
            report["inputs"].update({s.name: sha(s) for s in preloads})
        if args.utf8_range and key == "split":
            preloads = [FIXTURES / "utf8-range.mjs", *sources[1:]]
            report["inputs"][preloads[0].name] = sha(preloads[0])
        if (args.utf8_view and key == "split") or (args.utf8_range and key == "intermediate"):
            preloads = view_sources(work, preloads)
            report["inputs"].update({s.name: sha(s) for s in preloads})
        if args.decoder_inputs:
            preloads = input_sources(work, sources, args.decoder_inputs, key)
            report["inputs"].update({s.name: sha(s) for s in preloads})
        files = build(work, key, compiler, preloads)
        report["builds"][key] = dict(version=run(compiler, "version").decode().strip(), files=files)
        if args.cold_arms and key in ("split", "intermediate"):
            from outline_cold_arms import outline
            minimum = args.cold_minimum if key == "split" else args.intermediate_minimum
            report["builds"][key]["outline"] = outline(work / key, files, args.cold_arms, minimum)
        if args.decoder_inputs:
            report["builds"][key]["adapter"] = args.decoder_inputs
            report["builds"][key]["diagnostic"] = {"previous": "original", "intermediate": "normalize once",
                                                   "split": "omit BOM check"}[key]
        if args.utf8_view or args.utf8_range:
            report["builds"][key]["utf8_view"] = FIXTURES / "utf8-view.mjs" in preloads
            report["builds"][key]["utf8_range"] = FIXTURES / "utf8-range.mjs" in preloads
        if args.latin1 or args.strict_utf8:
            report["builds"][key]["latin1"] = enable
        if args.strict_utf8:
            report["builds"][key]["strict_utf8"] = strict
        chunks = {int(Path(f).stem) for f in files if f != "app.wasm"}
        for mode, flags in modes.items():
            name = f"{key}/{mode}"
            cases[name] = (work / key, chunks, flags)
            report["trace"][name] = session(workerd, work / key, chunks, expected[:2*trace_pairs],
                                             flags, args.health, trace=True, routes=routes)
    if args.strict_control:
        # Check sizes and count changed bytes, including preload metadata.
        differences = 0
        for path in (work / "split").rglob("*.wasm"):
            control = work / "previous" / path.relative_to(work / "split")
            differences += sum(a != b for a, b in zip(path.read_bytes(), control.read_bytes(), strict=True))
        report["strict_control_changed_bytes"] = differences
        if not differences:
            raise ValueError("Hook flag missing from control build")
    if args.compile_trials:
        # Keep compilation traces out of timed sessions. Match module-local
        # indices independently for each build, including any new helpers.
        sizes = {k: body_sizes({p.stem: p for p in (work / k).rglob("*.wasm")}) for k in compilers}
        report["compilations"] = []
        for order in orders(list(compilers), args.compile_trials):
            events = {}
            for key in order:
                dest, chunks, flags = cases[f"{key}/default"]
                events[key] = session(workerd, dest, chunks, expected[:2*trace_pairs], flags,
                                      args.health, trace=True, sizes=sizes[key], routes=routes)
            report["compilations"].append(events)
    report["interleave"] = args.interleave
    for i, order in enumerate(orders(list(cases), args.trials)):
        sample = {}
        if args.interleave:
            sample = interleave(workerd, cases, order, expected, args.threads, routes)
            report["bootstrap_miss"] = dict.fromkeys(order, None)
        else:
            for name in order:
                dest, chunks, flags = cases[name]
                sample[name], miss = session(workerd, dest, chunks, expected, flags, args.health,
                                             threads=args.threads, routes=routes)
                if report["bootstrap_miss"].setdefault(name, miss) != miss:
                    raise RuntimeError(f"Inconsistent workerd bootstrap behavior for {name}")
        report["samples"].append(sample)
        args.json.write_text(json.dumps(report) + "\n")
        print(f"Checked trial {i+1}/{args.trials}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", required=True, type=Path)
    parser.add_argument("--workerd", required=True, type=Path)
    parser.add_argument("--cold-arms", type=Path, help="Outline measured cold arms in split and intermediate")
    parser.add_argument("--cold-minimum", type=int, default=60)
    parser.add_argument("--intermediate-minimum", type=int, default=180)
    parser.add_argument("--compiler", type=Path, default=SCRIPTW)
    parser.add_argument("--control", type=Path, help="Fourth build for a two-factor comparison")
    parser.add_argument("--previous", type=Path, help="Second split compiler for matched trials")
    parser.add_argument("--intermediate", type=Path, help="Additional split compiler for an isolated change")
    hooks = parser.add_mutually_exclusive_group()
    hooks.add_argument("--decoder-inputs", choices=["original", "view", "range"],
                       help="Diagnostic only: compare single normalization and skipping BOM detection on BOM-free data")
    hooks.add_argument("--utf8-range", action="store_true",
                       help="Use buffer ranges on split and pass views directly on intermediate")
    hooks.add_argument("--utf8-view", action="store_true",
                       help="Pass DD views directly to the regular decoder on split")
    hooks.add_argument("--strict-utf8", action="store_true",
                       help="Use Latin-1 throughout and strict Wasm decoding except on previous")
    hooks.add_argument("--latin1", action="store_true",
                       help="Enable DD's byte-string hook for split and intermediate, leaving previous unchanged")
    parser.add_argument("--strict-control", action="store_true",
                        help="With --strict-utf8, toggle the hook on the same compiler in both arms")
    parser.add_argument("--mix", choices=("mixed", "flight", "html"), default="mixed",
                        help="Each pair serves Flight then HTML, or two requests for the selected route")
    parser.add_argument("--default-only", action="store_true", help="Omit the baseline-only engine control")
    parser.add_argument("--interleave", action="store_true", help="Rotate live default-mode Workers after each pair")
    parser.add_argument("--compile-trials", type=int, default=0,
                        help="Additional matched default-mode traces with per-function timings")
    parser.add_argument("--trace-pairs", type=int, help="Pairs per trace (default up to five)")
    parser.add_argument("--budget", type=int, action="append", default=[],
                        help="Additional V8 Wasm tiering budget to test (repeatable)")
    parser.add_argument("--health", action="store_true", help="Request /healthz before Flight")
    parser.add_argument("--no-threads", dest="threads", action="store_false",
                        help="Omit per-request /proc reads to check timing sensitivity")
    parser.add_argument("--pairs", type=int, default=60, help="Flight/HTML pairs per process")
    parser.add_argument("--trials", type=int, default=12)
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    if args.decoder_inputs:
        if args.previous or args.intermediate or args.control:
            parser.error("--decoder-inputs uses one compiler for all variants")
        args.previous = args.intermediate = args.compiler
    if args.strict_control:
        if not args.strict_utf8 or args.previous or args.intermediate or args.control:
            parser.error("--strict-control requires --strict-utf8 and a single compiler")
        args.previous = args.compiler
    if args.trace_pairs is not None and not 0 < args.trace_pairs <= args.pairs:
        parser.error("--trace-pairs must be positive and no greater than --pairs")
    if args.interleave and (not args.default_only or args.budget or args.health):
        parser.error("--interleave requires --default-only without --health or --budget")
    if args.compile_trials < 0 or min(args.trials, args.pairs) < 1 or any(not 0 < b < 2**31 for b in args.budget):
        parser.error("Use positive counts and signed 32-bit positive budgets")
    with tempfile.TemporaryDirectory() as tmp:
        measure(args, Path(tmp))


if __name__ == "__main__":
    main()
