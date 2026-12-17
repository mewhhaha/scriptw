"""Count DD's TextDecoder normalization and BOM branches in a separate Worker."""

import argparse
import json
import tempfile
from pathlib import Path

from bench_split_worker import build, reference_requests, sha
from profile_worker_functions import counters, function_names
from test_react import FIXTURES, ROUTES, SCRIPTW

NORMALIZE = """  function utf8Decode(bytes, fatal = false) {
    const u8 = toUint8Array(bytes);"""
FIRST = "      let bytes = toUint8Array(input);"
CALL = "      return utf8Decode(bytes, this.fatal);"
BOM = """      if (!this.ignoreBOM && bytes.length >= 3 && bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) {
        bytes = bytes.subarray(3);
      }"""
MARKERS = (
    "first",
    "same",
    "ignore",
    "eligible",
    "ef",
    "bb",
    "strip",
    "second",
    "reused",
    "fatal",
)


def replace(text, old, new):
    if text.count(old) != 1:
        raise ValueError(f"Unexpected DD decoder at {old!r}")
    return text.replace(old, new)


def variant(work, sources, mode):
    """Build diagnostic DD copies only. Never remove BOM handling in a shipped decoder."""
    if mode in ("previous", "direct", "with_bom"):
        return sources
    text = sources[-1].read_text()
    if mode == "toggle":
        # Replay only. Inputs here are already Uint8Arrays with no BOM.
        text = replace(
            text,
            NORMALIZE,
            """  let normalize = true, checkBOM = true;
  globalThis.configureReplay = (a, b) => { normalize = a; checkBOM = b; };
  function utf8Decode(bytes, fatal = false) {
    const u8 = normalize ? toUint8Array(bytes) : bytes;""",
        )
        text = replace(text, BOM, BOM.replace("if (!this", "if (checkBOM && !this"))
    if mode in ("intermediate", "both"):
        # Keep normalization for the other callers that pass arbitrary inputs.
        text = replace(
            text,
            NORMALIZE,
            """  function utf8Decode(bytes, fatal = false) {
    return utf8DecodeView(toUint8Array(bytes), fatal);
  }
  function utf8DecodeView(u8, fatal = false) {""",
        )
        text = replace(text, CALL, "      return utf8DecodeView(bytes, this.fatal);")
    if mode in ("split", "both"):
        text = replace(text, BOM, "")
    elif mode == "intermediate":
        # A custom subarray can return a different type. Let the original
        # entry point normalize its result, after reading the fatal option.
        text = replace(
            text,
            "        bytes = bytes.subarray(3);",
            "        return utf8Decode(bytes.subarray(3), this.fatal);",
        )
    patched = work / f"decoder-{mode}.js"
    patched.write_text(text)
    return [*sources[:-1], patched]


def instrument(text):
    # Marker call counts come from Wasm globals, outside the timed builds.
    markers = "".join(
        f"  function probe_{name}() {{ return true; }}\n" for name in MARKERS
    )
    text = replace(
        text,
        NORMALIZE,
        markers
        + NORMALIZE
        + """
    probe_second();
    if (u8 === bytes) probe_reused();
    if (fatal) probe_fatal();""",
    )
    text = replace(
        text,
        FIRST,
        FIRST
        + """
      probe_first();
      if (bytes === input) probe_same();""",
    )
    return replace(
        text,
        BOM,
        """      if (this.ignoreBOM) {
        probe_ignore();
      } else if (bytes.length >= 3 && probe_eligible() &&
                 bytes[0] === 0xef && probe_ef() &&
                 bytes[1] === 0xbb && probe_bb() && bytes[2] === 0xbf) {
        probe_strip();
        bytes = bytes.subarray(3);
      }""",
    )


def profile(args, work):
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [
        FIXTURES / "utf8.mjs",
        FIXTURES / "host.mjs",
        dd / "src/dd_url.js",
        dd / "src/dd_web_runtime.js",
    ]
    expected = reference_requests(work, worker, sources, args.pairs, ROUTES)
    # Exercise positive branches in the initialization snapshot so a missing
    # marker cannot look like zero BOMs on the real requests.
    lazy = work / "lazy.mjs"
    lazy.write_text(
        """
const prefixed = new Uint8Array([239,187,191,65]);
if (new TextDecoder().decode(prefixed) !== "A" ||
    new TextDecoder("utf-8", {ignoreBOM:true}).decode(prefixed) !== "\ufeffA" ||
    new TextDecoder("utf-8", {fatal:true}).decode(new Uint8Array([66]).buffer) !== "B")
    throw new Error("Decoder probe failed");
"""
        + lazy.read_text()
    )
    runtime = work / "probe.js"
    runtime.write_text(instrument(sources[-1].read_text()))
    sources[-1] = runtime
    explain = work / "explain"
    build(work, "split", SCRIPTW, sources, explain=explain)
    (record,) = (
        r
        for line in explain.read_text().splitlines()
        if (r := json.loads(line))["scope"] == "runtime"
    )
    symbols = record["symbols"]
    names = function_names(SCRIPTW, sources, work / "lazy.mjs", symbols)
    ids = {
        name.removeprefix("probe_"): symbols.get(f"js_fast.{i}", symbols[f"js.{i}"])
        for i, name in names.items()
        if name.startswith("probe_") or name == "toUint8Array"
    }
    if set(ids) != {*MARKERS, "toUint8Array"}:
        raise ValueError(f"Missing decoder probes: {ids}")
    ids["wasm"] = symbols["utf8_decode"]
    dest = work / "split"
    paths = {p.stem: p for p in dest.rglob("*.wasm")}
    chunks = {int(m) for m in paths if m != "app"}
    rows = counters(
        dest,
        args.workerd.resolve(),
        chunks,
        expected,
        paths,
        {("app", i) for i in ids.values()},
        None,
        [],
    )
    counts = {name: [r.get(f"app#{idx}", 0) for r in rows] for name, idx in ids.items()}
    calibration = {
        "first": 3,
        "same": 2,
        "ignore": 1,
        "eligible": 1,
        "ef": 1,
        "bb": 1,
        "strip": 1,
        "second": 3,
        "reused": 3,
        "fatal": 1,
    }
    if any(counts[key][0] != value for key, value in calibration.items()):
        raise ValueError(
            f"Unexpected probe calibration: {[(k, v[:3]) for k, v in counts.items()]}"
        )
    return {
        "worker": sha(worker),
        "dd": sha(dd / "src/dd_web_runtime.js"),
        "routes": ROUTES,
        "counts": counts,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dd", type=Path, required=True)
    parser.add_argument("--workerd", type=Path, required=True)
    parser.add_argument("--pairs", type=int, default=20)
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    if args.pairs < 1:
        parser.error("--pairs must be positive")
    with tempfile.TemporaryDirectory() as tmp:
        report = profile(args, Path(tmp))
        args.json.write_text(json.dumps(report) + "\n")
        for key, values in report["counts"].items():
            print(key, set(values[1::2]), set(values[2::2]))
