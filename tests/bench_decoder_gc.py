"""Compare GC check intervals on temporary copies of DD decoder Wasm.

No compiler changes. Interval zero is a diagnostic control only. For timing,
splice just the two edited bodies into the original module. Counters instead
run on separate WABT modules with additional globals and exports.
"""

import argparse
import json
import os
import shutil
import socket
import subprocess
import tempfile
import time
from contextlib import ExitStack, contextmanager
from http.client import HTTPConnection
from pathlib import Path

from bench_split_worker import build, reference_requests, sha
from bench_worker_tiers import interleave, orders, strict_sources
from profile_worker_functions import body_sizes, function_names, read_counters
from profile_worker_roots import checkpoints
from scriptw_embed import Linker
from test_react import FIXTURES, ROUTES, SCRIPTW, run

TARGETS = {"asciiBytesToString": 1, "utf8Decode": 0}


def uleb(n):
    return bytes([n]) if n < 128 else bytes([128 + n % 128]) + uleb(n // 128)


def read_leb(data, pos):
    n = shift = 0
    while True:
        byte = data[pos]
        pos += 1
        n |= (byte & 127) << shift
        if byte < 128:
            return n, pos
        shift += 7


def sections(data):
    """Read the compiler-owned code section, leaving other sections opaque."""
    pos = 8
    while data[pos] != 10:
        n, pos = read_leb(data, pos + 1)
        pos += n
    size, at = read_leb(data, pos + 1)
    count, i = read_leb(data, at)
    bodies = []
    for _ in range(count):
        n, i = read_leb(data, i)
        bodies.append(data[i : i + n])
        i += n
    assert i == at + size
    return data[: pos + 1], bodies, data[i:]


def patch(wat, ids, interval, only=None, count=False):
    exports = []
    for name, i in ids.items():
        if only and name != only:
            continue
        start = wat.index(f"  (func (;{i};)")
        end = wat.index("\n  (", start)
        lines = wat[start:end].splitlines()
        sites = list(checkpoints(lines))
        assert len(sites) == 2, (name, sites)
        guard = sites[TARGETS[name]][0]
        lo = guard - 22
        hi = next(j for j in range(guard + 1, len(lines)) if lines[j].strip() == "end") + 1
        assert lines[lo - 1].strip().startswith("loop ")
        check = lines[lo:hi]
        if count:
            for tag in ("heads", "budget", "collect"):
                exports.append(f'(global ${name}_{tag} (export "hit_{name}_{tag}") (mut i64) (i64.const 0))')

            def hit(tag, name=name):
                g = f"${name}_{tag}"
                return f"global.get {g} i64.const 1 i64.add global.set {g}"

            lines[lo - 1] += "\n" + hit("heads")
            check[guard - lo] += "\n" + hit("collect")
            check.insert(0, hit("budget"))
        if interval == 0:
            check = []
        elif interval > 1:
            assert interval & (interval - 1) == 0
            lines[1] += "\n    (local $tick i32)"
            # Zero initialized. Test the previous value, then increment modulo 2^32.
            check = [
                f"local.get $tick local.get $tick i32.const 1 i32.add local.set $tick i32.const {interval - 1} i32.and i32.eqz if",
                *check,
                "end",
            ]
        lines[lo:hi] = check
        wat = wat[:start] + "\n".join(lines) + wat[end:]
    if count:
        wat = wat[: wat.rindex(")")] + "\n".join(exports) + ")\n"
    return wat


class Variants:
    def __init__(self, path, ids):
        self.ids = ids
        self.orig = path.read_bytes()
        self.wat = run("wasm2wat", path).decode()
        self.first = min(body_sizes({"app": path})["app"])
        if self.make(path.parent, 1) != self.orig:
            raise ValueError("WABT changed an unmodified decoder body")

    def make(self, dest, interval, only=None, count=False):
        src = dest / "probe.wat"
        out = dest / "probe.wasm"
        src.write_text(patch(self.wat, self.ids, interval, only, count))
        run("wat2wasm", src, "-o", out)
        variant = out.read_bytes()
        src.unlink()
        out.unlink()
        if count:
            return variant
        # Preserve every other body, custom section and import byte for byte.
        prefix, bodies, suffix = sections(self.orig)
        _, new, _ = sections(variant)
        for i in self.ids.values():
            bodies[i - self.first] = new[i - self.first]
        code = uleb(len(bodies)) + b"".join(uleb(len(b)) + b for b in bodies)
        return prefix + uleb(len(code)) + code + suffix


def find_ids(compiler, sources, entry, explain):
    (runtime,) = [
        r for line in explain.read_text().splitlines() if (r := json.loads(line))["scope"] == "runtime"
    ]
    syms = runtime["symbols"]
    names = function_names(compiler, sources, entry, syms)
    targets = {
        name: syms.get(f"js_fast.{i}", syms[f"js.{i}"]) for i, name in names.items() if name in TARGETS
    }

    if set(targets) != set(TARGETS):
        raise ValueError("Missing DD decoder functions")
    return targets


def worker_benchmark(args, sources):
    pairs, trials, intervals = args.pairs, args.trials, args.intervals
    exe = args.workerd
    worker = args.dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"

    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        expected = reference_requests(work, worker, sources, pairs, ROUTES)
        files = build(work, "split", SCRIPTW, sources, explain=work / "explain")
        ids = find_ids(SCRIPTW, sources, work / "lazy.mjs", work / "explain")
        print(ids, flush=True)
        base = work / "split"
        variants = Variants(base / "app.wasm", ids)
        cases = {}
        chunks = {int(Path(f).stem) for f in files if f != "app.wasm"}
        report = {
            "files": files,
            "ids": ids,
            "cpus": sorted(os.sched_getaffinity(0)),
            "pairs": pairs,
            "trials": trials,
            "intervals": intervals,
            "workerd": run(exe, "--version").decode(),
            "variants": {},
            "samples": [],
        }
        for n in intervals:
            name = str(n)
            dest = work / name
            shutil.copytree(base, dest)
            path = dest / "app.wasm"
            path.write_bytes(variants.make(dest, n))
            cases[name] = dest, chunks, []
            report["variants"][name] = {"bytes": path.stat().st_size, "sha256": sha(path)}
        for order in orders(list(cases), trials):
            report["samples"].append(interleave(exe, cases, order, expected, True))

            print("trial", len(report["samples"]), flush=True)
        for n in intervals:
            name = str(n)
            dest = work / name
            (dest / "app.wasm").write_bytes(variants.make(dest, n, count=True))
            report["variants"][name]["counters"] = read_counters(dest, exe, chunks, expected[:40])
        return report


FOCUS = """
const decoder = new TextDecoder('utf-8', {fatal:true});
const bytes = new Uint8Array(17152);
bytes.fill(65);
export function render(path) {
    if (path === 'invalid') {
        try { decoder.decode(new Uint8Array([0xe2,0x82])); }
        catch(e) { return e.name; }
        return 'unexpected';
    }
    if (path === 'unicode') return decoder.decode(new Uint8Array([65,195,169,240,159,143,160]));
    if (path === 'warm') return decoder.decode(bytes);
    return decoder.decode(new Uint8Array(+path).fill(65));
}
"""


@contextmanager
def serve(dest, exe, expected, *, check=None):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        sock.listen()
        conn = HTTPConnection(*sock.getsockname(), timeout=30)
        fd = sock.fileno()
        proc = subprocess.Popen(
            [exe, "serve", "config.capnp", "-S", f"http={fd}"],
            cwd=dest,
            pass_fds=(fd,),
            stdout=subprocess.DEVNULL,
        )
    try:
        clock = ((~proc.pid) << 3) | 2

        def step(path="/warm", body=expected):
            before = time.clock_gettime_ns(clock)
            conn.request("GET", path)
            response = conn.getresponse()
            data = response.read()
            cpu = time.clock_gettime_ns(clock) - before
            if response.status != 200 or data != body:
                raise ValueError((response.status, data[:100]))
            return cpu

        if check is not None:
            step("/check", check)
        yield step
    finally:
        conn.close()
        proc.terminate()
        proc.wait(timeout=15)


def native_case(stack, path, aot):
    lib = path.with_suffix(".so")
    run(aot, path, "--backend", "x64", "--cdylib", "-o", lib)
    instance = stack.enter_context(Linker().link(lib).instantiate())
    assert instance.call("render", "invalid") == "TypeError"
    assert instance.call("render", "unicode") == "Aé🏠"
    for n in (0, 1, 7, 8, 9, 63, 64, 65, 255, 256, 257, 4095, 4096, 4097, 17152):
        assert instance.call("render", str(n)) == "A" * n
    return instance


def build_decoder(args, sources, work, compiler):
    native = args.mode == "native"
    entry = work / ("focus.mjs" if native else "lazy.mjs")
    mix = "for(let i=0;i<bytes.length;i+=8){bytes[i]=195;bytes[i+1]=169;}" if args.mixed else ""
    entry.write_text(FOCUS.replace("bytes.fill(65);", "bytes.fill(65);" + mix))
    explain = work / "explain"
    if native:
        base = work / "test.wasm"
        with explain.open("wb") as stream:
            flags = [x for s in sources for x in ("--preload", s)]
            subprocess.run(
                [compiler, "build", "embedded", *flags, entry, "--explain", "-o", base],
                check=True,
                stderr=stream,
            )
    else:
        build(work, "bundled", compiler, sources, explain=explain)
        base = work / "bundled/app.wasm"
        # The focused entry returns the decoded text directly, without the
        # storefront status, headers or loader timestamps.
        host = base.parent / "host.mjs"
        prefix, sep, _ = host.read_text().partition("    const [code,mime")
        if not sep:
            raise ValueError("Unexpected Worker fixture")
        host.write_text(
            prefix.replace("const path = new URL(req.url).pathname;", 'const path = "warm";')
            + "    return new Response(text);\n  }\n};\n"
        )

    return base, find_ids(compiler, sources, entry, explain)


def focused(args, sources, work, stack):
    native = args.mode == "native"
    if args.strict_previous:
        labels = ["previous", "split"]
        if args.strict_intermediate:
            labels.insert(1, "intermediate")
        ids = {}
    elif args.latin1_previous:
        # Use the same typed view on both compilers to isolate the guarded
        # conversion from the effect of replacing the byte-by-byte copy.
        labels = ["previous", "intermediate", "split", "unmodified"]
        ids = {}
    else:
        base, ids = build_decoder(args, sources, work, SCRIPTW)
        variants = Variants(base, ids)
        labels = ["1", "8", "64", "256", "0", *[f"{n}-{name}" for n in (64, 0) for name in TARGETS]]
    cases = {}
    batch = 100 if native else 12
    warmup = 4 if native else 8
    results = {
        "ids": ids,
        "cpus": sorted(os.sched_getaffinity(0)),
        "samples": [],
        "hashes": {},
        "batch": batch,
    }
    expected = "éAAAAAA" * 2144 if args.mixed else "A" * 17152
    results["mixed"] = args.mixed
    for label in labels:
        dest = work / label
        if args.strict_previous:
            dest.mkdir()
            compiler = {"previous": args.strict_previous, "intermediate": args.strict_intermediate,
                        "split": SCRIPTW}[label]
            preloads = [sources[0], FIXTURES / "latin1.mjs", *sources[1:]]
            if label != "previous":
                preloads = strict_sources(dest, preloads)
            path, ids[label] = build_decoder(args, preloads, dest, compiler)
            dest = path.parent
        elif args.latin1_previous:
            dest.mkdir()
            compiler = args.latin1_previous if label in ("previous", "intermediate") else SCRIPTW
            preloads = sources
            if label in ("intermediate", "split"):
                preloads = [sources[0], FIXTURES / "latin1.mjs", *sources[1:]]
            path, ids[label] = build_decoder(args, preloads, dest, compiler)
            dest = path.parent
        else:
            interval, _, only = label.partition("-")
            if native:
                dest.mkdir()
            else:
                shutil.copytree(base.parent, dest)
            path = dest / "app.wasm"
            path.write_bytes(variants.make(dest, int(interval), only))
        results["hashes"][label] = sha(path)
        cases[label] = (
            native_case(stack, path, args.aot)
            if native else stack.enter_context(serve(dest, args.workerd, expected.encode()))
        )

    for i, order in enumerate(orders(labels, args.trials + warmup)):
        sample = {}
        for name in order:
            case = cases[name]
            if native:
                start = time.process_time_ns()
                decoded = [case.call("render", "warm") for _ in range(batch)]
                sample[name] = (time.process_time_ns() - start) / batch
                assert all(x == expected for x in decoded)
            else:
                sample[name] = sum(case() for _ in range(batch)) / batch
        if i >= warmup:
            results["samples"].append(sample)
    if native:
        results["memory"] = {}
        for name, inst in cases.items():
            mem = results["memory"][name] = [inst.memory_bytes]
            for n in [262144, 1048576, 1048576, 1048576]:
                text = inst.call("render", str(n))
                assert text == "A" * n
                mem.append(inst.memory_bytes)
    return results


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run with assertions enabled to validate decoder output")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("worker", "focused", "native"))
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--workerd", type=Path)
    parser.add_argument("--aot", type=Path, help="wtime-aot binary for the native x64 test")
    parser.add_argument("--pairs", type=int, default=120, help="Flight and HTML pairs per Worker trial")
    parser.add_argument(
        "--intervals",
        type=int,
        nargs="+",
        default=[1, 8, 64, 256, 0],
        help="Worker intervals, 0 omits the two guards",
    )
    parser.add_argument(
        "--latin1-previous",
        type=Path,
        help="Compare the byte-string hook on both compilers in focused and native modes",
    )
    parser.add_argument("--strict-previous", type=Path, help="Compare strict decoding with DD plus Latin-1")
    parser.add_argument("--strict-intermediate", type=Path, help="Additional strict decoder compiler")
    parser.add_argument("--mixed", action="store_true", help="Include a two-byte character every eight bytes")
    parser.add_argument("--trials", type=int, required=True)
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    if args.strict_intermediate and not args.strict_previous:
        parser.error("--strict-intermediate needs --strict-previous")
    if args.strict_previous and args.latin1_previous:
        parser.error("Choose one previous decoder")
    if (args.strict_previous or args.mixed) and args.mode == "worker":
        parser.error("Use focused or native mode for strict decoder inputs")
    if args.latin1_previous and args.mode == "worker":
        parser.error("Use bench_worker_tiers.py --latin1 for full Worker comparisons")
    if args.trials < 1 or args.pairs < 1:
        parser.error("Use positive trial and pair counts")
    if len(set(args.intervals)) != len(args.intervals) or any(
        n < 0 or n > 2**30 or n & (n - 1) for n in args.intervals
    ):
        parser.error("Use distinct powers of two up to 2^30, or zero")
    if args.mode == "native":
        if not args.aot:
            parser.error("--aot required in native mode")
    else:
        if not args.workerd:
            parser.error("--workerd required")
        args.workerd = args.workerd.resolve()
    dd = args.dd.resolve()
    sources = [
        FIXTURES / "utf8.mjs",
        FIXTURES / "host.mjs",
        dd / "src/dd_url.js",
        dd / "src/dd_web_runtime.js",
    ]
    if args.mode == "worker":
        result = worker_benchmark(args, sources)
    else:
        with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
            result = focused(args, sources, Path(tmp), stack)
    args.json.write_text(json.dumps(result) + "\n")
