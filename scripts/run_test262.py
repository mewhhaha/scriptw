#!/usr/bin/env python3
"""Pinned Test262 conformance runner for the Goose Scriptw compiler.

Compiles each Test262 case directly through `build/scriptw-compiler` into real
WebAssembly (WASI Preview 1) and executes it via `wtime-aot` (native) or `node`
(portable WASI). Never silently skips failures or counts unsupported dynamic-eval
cases as passing.
"""

from __future__ import annotations

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parent.parent
TEST262_ROOT = ROOT / "test262" / "vendor" / "test262"
TEST_DIR = TEST262_ROOT / "test"
HARNESS_DIR = TEST262_ROOT / "harness"
COMPILER_BIN = ROOT / "build" / "scriptw-compiler"

FRONTMATTER_RE = re.compile(r"/\*---\s*(.*?)\s*---\*/", re.DOTALL)


def resolve_wtime_aot() -> str:
    env_bin = os.environ.get("WTIME_AOT_BIN")
    if env_bin and os.access(env_bin, os.X_OK):
        return env_bin
    env_file = ROOT / "build" / "toolchain.env"
    if env_file.is_file():
        for line in env_file.read_text(encoding="utf-8").splitlines():
            if line.startswith("WTIME_AOT_BIN="):
                val = line.split("=", 1)[1].strip()
                if val and os.access(val, os.X_OK):
                    return val
    found = shutil.which("wtime-aot")
    if found:
        return found
    for cand in (
        ROOT.parent / "wtime/tools/wtime-aot/target/release/wtime-aot",
        ROOT / "build/toolchain/wtime-aot-v0.14.0/wtime-aot",
    ):
        if cand.is_file() and os.access(cand, os.X_OK):
            return str(cand)
    raise SystemExit("run_test262: wtime-aot not found; run ./build.sh first")


def default_backend() -> str:
    m = platform.machine().lower()
    return "aarch64" if m in ("aarch64", "arm64") else "x64"


def parse_list_field(fm: str, key: str) -> list[str]:
    m = re.search(rf"^{key}:\s*\[(.*?)\]", fm, re.MULTILINE | re.DOTALL)
    if m:
        raw = m.group(1)
        return [x.strip().strip("'\"") for x in raw.split(",") if x.strip()]
    m = re.search(rf"^{key}:\s*\n((?:\s*-\s+.*\n?)+)", fm, re.MULTILINE)
    if m:
        items: list[str] = []
        for line in m.group(1).splitlines():
            line = line.strip()
            if line.startswith("-"):
                items.append(line[1:].strip().strip("'\""))
        return items
    return []


def parse_frontmatter(src: str) -> dict:
    meta = {
        "flags": [],
        "includes": [],
        "features": [],
        "negative_phase": None,
        "negative_type": None,
    }
    m = FRONTMATTER_RE.search(src)
    if not m:
        return meta
    fm = m.group(1).replace("\r\n", "\n").replace("\r", "\n")
    meta["flags"] = parse_list_field(fm, "flags")
    meta["includes"] = parse_list_field(fm, "includes")
    meta["features"] = parse_list_field(fm, "features")
    neg = re.search(r"^negative:\s*\n((?:\s+.*\n?)+)", fm, re.MULTILINE)
    if neg:
        block = neg.group(1)
        mp = re.search(r"phase:\s*([A-Za-z0-9_-]+)", block)
        mt = re.search(r"type:\s*([A-Za-z0-9_$-]+)", block)
        if mp:
            meta["negative_phase"] = mp.group(1)
        if mt:
            meta["negative_type"] = mt.group(1)
    return meta


_HARNESS_CACHE: dict[str, str] = {}


def load_harness(name: str) -> str:
    if name not in _HARNESS_CACHE:
        p = HARNESS_DIR / name
        _HARNESS_CACHE[name] = p.read_bytes().decode("utf-8")
    return _HARNESS_CACHE[name]


def harness_source(meta: dict) -> str:
    flags = set(meta["flags"])
    if "raw" in flags:
        return ""
    parts: list[str] = []
    parts.append(load_harness("sta.js"))
    parts.append("\n")
    parts.append(load_harness("assert.js"))
    parts.append("\n")
    if "async" in flags:
        parts.append(load_harness("doneprintHandle.js"))
        parts.append("\n")
    for inc in meta["includes"]:
        parts.append(load_harness(inc))
        parts.append("\n")
    return "".join(parts)


def run_one_case(
    rel_path: str,
    src: str,
    meta: dict,
    strict: bool,
    runner: str,
    wtime_aot: str,
    backend: str,
    baseline: bool,
    timeout_s: float,
) -> tuple[str, str, str]:
    """Returns (outcome, category, detail).

    outcome in {"pass", "fail", "unsupported"}.
    """
    flags = set(meta["flags"])
    is_module = "module" in flags
    is_async = "async" in flags
    neg_phase = meta["negative_phase"]
    neg_type = meta["negative_type"]

    try:
        # Run the harness as a global script before evaluating the module.
        # The module itself is read from its original file, including for self-imports.
        prelude = harness_source(meta)
        directive = '"use strict";\n' if strict and "raw" not in flags else ""
        full_src = prelude if is_module else prelude + directive + src
    except OSError as exc:
        return ("fail", "harness_error", str(exc))
    c_args = [str(COMPILER_BIN)]
    # Harness text comes from stdin, but relative module requests refer to the test file.
    link = is_module or "import" in full_src
    if link:
        c_args.extend(["--allow-files", str(TEST_DIR.resolve()), "--"])
    c_args.extend(["build", "wasi", "--test262-host"])
    if link:
        name = rel_path.removesuffix(" [strict]").removesuffix(" [sloppy]")
        # INTERPRETING.md specifies one virtual module with a host-provided source.
        c_args.extend(["--empty-binary-source", "<module source>"])
        c_args.extend(["--source-name", str((TEST_DIR / name).resolve())])
    if prelude and not is_module:
        c_args.extend(["--prelude-bytes", str(len(prelude.encode("utf-8")))])
    if "CanBlockIsFalse" in flags:
        c_args.append("--no-block")
    if is_module:
        c_args.append("--module-entry")
    c_args.append("-")

    try:
        comp = subprocess.run(
            c_args,
            input=full_src.encode("utf-8"),
            capture_output=True,
            timeout=timeout_s,
        )
    except subprocess.TimeoutExpired:
        return ("fail", "compile_timeout", "compiler timeout")

    if comp.returncode != 0:
        err = comp.stderr.decode("utf-8", errors="replace").strip()
        if (((comp.returncode == 1 and neg_phase in ("parse", "early"))
             or (comp.returncode == 3 and neg_phase == "resolution"))
                and neg_type and err.startswith(f"{neg_type} (")):
            return ("pass", "expected_compile_error", err)
        return ("fail", "compile_error", err[:240])

    if neg_phase in ("parse", "early"):
        return ("fail", "unexpected_compile_success", f"expected {neg_phase} {neg_type}")

    if neg_phase == "resolution":
        return ("fail", "missing_resolution_error", f"expected resolution {neg_type}")

    wasm_bytes = comp.stdout
    if not wasm_bytes.startswith(b"\x00asm"):
        return ("fail", "invalid_wasm_output", "compiler output lacked Wasm magic")

    with tempfile.TemporaryDirectory(prefix="scriptw-t262-") as td:
        td_path = Path(td)
        wasm_file = td_path / "case.wasm"
        wasm_file.write_bytes(wasm_bytes)

        try:
            if runner == "node":
                script = (
                    'const fs=require("fs"),{WASI}=require("wasi");'
                    'const w=new WASI({version:"preview1"});'
                    'const m=new WebAssembly.Module(fs.readFileSync(process.argv[1]));'
                    'const i=new WebAssembly.Instance(m,w.getImportObject());'
                    'process.exitCode=w.start(i);'
                )
                exec_proc = subprocess.run(
                    ["node", "--no-warnings", "-e", script, str(wasm_file)],
                    capture_output=True,
                    timeout=timeout_s,
                )
            else:
                exe_file = td_path / "case"
                aot_cmd = [wtime_aot, str(wasm_file), "--backend", backend, "-o", str(exe_file)]
                if baseline and backend == "x64":
                    aot_cmd.append("--baseline")
                aot_proc = subprocess.run(aot_cmd, capture_output=True, timeout=timeout_s)
                if aot_proc.returncode != 0:
                    err = aot_proc.stderr.decode("utf-8", errors="replace").strip()
                    return ("fail", "aot_error", err[:240])
                os.chmod(exe_file, 0o755)
                exec_proc = subprocess.run([str(exe_file)], capture_output=True, timeout=timeout_s)
        except subprocess.TimeoutExpired:
            return ("fail", "runtime_timeout", "execution timeout")

    out = exec_proc.stdout.decode("utf-8", errors="replace")
    err = exec_proc.stderr.decode("utf-8", errors="replace").strip()

    # The test host emits a standalone diagnostic before raising the
    # catchable EvalError. An exception message chosen by JS may contain
    # the same words, including when a negative test throws EvalError.
    diagnostic = "UnsupportedError: dynamic source evaluation is unsupported in standalone Wasm"
    if err.partition("\n")[0] == diagnostic:
        return ("unsupported", "unsupported_dynamic_eval", err[:200])

    if neg_phase == "runtime":
        if exec_proc.returncode != 0:
            if exec_proc.returncode == 1 and neg_type and re.match(rf"^Uncaught {re.escape(neg_type)}(:|$)", err):
                return ("pass", "expected_runtime_error", err[:160])
            return ("fail", "wrong_error_type", f"expected {neg_type}, got: {err[:180]}")
        return ("fail", "unexpected_runtime_success", f"expected runtime {neg_type}")

    if exec_proc.returncode != 0:
        return ("fail", "runtime_error", err[:240] or f"exit {exec_proc.returncode}")

    if is_async:
        if "Test262:AsyncTestFailure" in out:
            return ("fail", "async_failure", out.strip()[:200])
        if "Test262:AsyncTestComplete" not in out:
            return ("fail", "async_incomplete", out.strip()[:200])

    return ("pass", "ok", "")


def collect_tests(paths: list[str], limit: int) -> list[Path]:
    files: list[Path] = []
    for raw in paths:
        p = TEST_DIR / raw
        if p.is_file():
            files.append(p)
        elif p.is_dir():
            for f in sorted(p.rglob("*.js")):
                if "_FIXTURE" in f.name:
                    continue
                files.append(f)
        else:
            raise SystemExit(f"Test262 path not found: {p}")
    if limit > 0:
        files = files[:limit]
    return files


def pass_rate(passed: int, total: int) -> float:
    # Preserve a visible gap when even a single execution is outstanding.
    pct = 100.0 * passed / total if total else 0.0
    rounded = round(pct, 2)
    return pct if passed < total and rounded == 100.0 else rounded


def main() -> int:
    ap = argparse.ArgumentParser(description="Run pinned Test262 cases through Goose Scriptw.")
    ap.add_argument(
        "--paths",
        default="language/literals,language/types,language/comments,language/white-space,language/punctuators,language/statements/if,language/statements/while,language/statements/do-while,language/statements/for,language/statements/switch,language/statements/try,language/expressions/addition,language/expressions/subtraction,language/expressions/multiplication,language/expressions/division,language/expressions/modulus,language/expressions/exponentiation,language/expressions/logical-not,language/expressions/conditional,built-ins/Math,built-ins/JSON,built-ins/Boolean,built-ins/Array/isArray",
        help="Comma-separated paths relative to test262/vendor/test262/test/",
    )
    ap.add_argument("--limit", type=int, default=0, help="Max test files to run (0 = all in paths)")
    ap.add_argument("--jobs", type=int, default=min(8, os.cpu_count() or 4), help="Parallel worker count")
    ap.add_argument("--runner", choices=("wtime-aot", "node"), default="wtime-aot")
    ap.add_argument("--no-baseline", action="store_true", help="Disable wtime-aot --baseline")
    ap.add_argument("--both-modes", action="store_true", help="Run both sloppy and strict modes for dual-mode tests")
    ap.add_argument("--timeout", type=float, default=10.0, help="Per-case timeout seconds")
    ap.add_argument("--show-failures", type=int, default=20, help="Number of sample failures to print")
    ap.add_argument("--json", dest="json_out", default="", help="Optional JSON report path")
    args = ap.parse_args()

    if not COMPILER_BIN.is_file():
        print("ERROR: build/scriptw-compiler missing; run ./build.sh first", file=sys.stderr)
        return 1
    if not TEST_DIR.is_dir():
        print(f"ERROR: pinned Test262 corpus missing at {TEST_DIR}", file=sys.stderr)
        return 1

    wtime_aot = resolve_wtime_aot() if args.runner == "wtime-aot" else ""
    backend = default_backend()
    baseline = not args.no_baseline

    path_list = [x.strip() for x in args.paths.split(",") if x.strip()]
    files = collect_tests(path_list, args.limit)
    if not files:
        print("ERROR: no Test262 files matched", file=sys.stderr)
        return 1

    jobs: list[tuple[str, str, dict, bool]] = []
    for f in files:
        rel = str(f.relative_to(TEST_DIR))
        # Universal newlines would change observable function source text.
        src = f.read_bytes().decode("utf-8", errors="replace")
        meta = parse_frontmatter(src)
        flags = set(meta["flags"])
        if "onlyStrict" in flags:
            jobs.append((rel, src, meta, True))
        elif "noStrict" in flags or "raw" in flags or "module" in flags:
            jobs.append((rel, src, meta, False))
        elif args.both_modes:
            jobs.append((rel + " [sloppy]", src, meta, False))
            jobs.append((rel + " [strict]", src, meta, True))
        else:
            jobs.append((rel, src, meta, False))

    t0 = time.monotonic()
    counts = Counter()
    cats = Counter()
    failures: list[dict] = []
    unsupported_cases: list[str] = []

    with ThreadPoolExecutor(max_workers=max(1, args.jobs)) as pool:
        futs = {
            pool.submit(
                run_one_case,
                label,
                src,
                meta,
                strict,
                args.runner,
                wtime_aot,
                backend,
                baseline,
                args.timeout,
            ): label
            for label, src, meta, strict in jobs
        }
        for done, fut in enumerate(as_completed(futs), 1):
            label = futs.pop(fut)
            if done % 5000 == 0:
                print(f"Completed {done}/{len(jobs)} executions", file=sys.stderr, flush=True)
            outcome, cat, detail = fut.result()
            counts[outcome] += 1
            cats[cat] += 1
            if outcome == "fail":
                failures.append({"test": label, "category": cat, "detail": detail})
            elif outcome == "unsupported":
                unsupported_cases.append(label)

    elapsed = time.monotonic() - t0
    total = len(jobs)
    passed = counts["pass"]
    failed = counts["fail"]
    unsupported = counts["unsupported"]
    pct = pass_rate(passed, total)

    print(
        f"Test262 ({args.runner}, files={len(files)}, executions={total}): "
        f"{passed} passed ({pct}%), {failed} failed, {unsupported} unsupported ({elapsed:.2f}s)"
    )
    print("Categories:", dict(cats.most_common()))

    failures.sort(key=lambda x: x["test"])
    if args.show_failures > 0 and failures:
        print(f"\nSample failures (first {min(args.show_failures, len(failures))} of {len(failures)}):")
        for item in failures[: args.show_failures]:
            print(f"  [{item['category']}] {item['test']}: {item['detail']}")

    if args.json_out:
        out_p = Path(args.json_out)
        out_p.parent.mkdir(parents=True, exist_ok=True)
        out_p.write_text(
            json.dumps(
                {
                    "runner": args.runner,
                    "backend": backend,
                    "baseline": baseline,
                    "paths": path_list,
                    "files": len(files),
                    "executions": total,
                    "passed": passed,
                    "failed": failed,
                    "unsupported": unsupported,
                    "pass_rate_pct": pct,
                    "elapsed_s": round(elapsed, 2),
                    "categories": dict(cats),
                    "sample_failures": failures[:50],
                    "failures": failures,
                    "unsupported_cases": sorted(unsupported_cases),
                },
                indent=2,
            )
            + "\n",
            encoding="utf-8",
        )

    return 0 if failed == 0 and unsupported == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
