"""Compare the compiled UTF-8 module with Node's native text codecs."""

import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPTW = ROOT / "build/bin/scriptw"

REFERENCE = """
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", {ignoreBOM: true});
const encode = s => encoder.encode(s);
const decode = b => decoder.decode(b);
const print = console.log;
"""

CASES = r"""
for (const s of ["", "a\0b", "\ufeff", "\u007f\u0080\u07ff\u0800\ud7ff\ue000\uffff",
                 "🏠\u{10ffff}", "\ud800", "\udfff", "a\ud800x\udc00",
                 "\ud800\ud800\udc00\udc00", "1234567\udbff" + "\udfff",
                 "𝄞".slice(1), "축하합니다", "abcdefgh".repeat(17) + "é\ud800xyz"]) {
    const bytes = encode(s);
    print(bytes instanceof Uint8Array, bytes.byteOffset, bytes.buffer.byteLength,
          bytes.join(","), JSON.stringify(decode(bytes)));
}
for (const bytes of [[], [239,187,191,65], [192,128], [224,159,191], [237,160,128],
                     [240,143,191,191], [244,144,128,128], [241,128,128,65],
                     [226,130], [226,130,194,163], [240,144,128], [244,143,191,191]]) {
    const view = new Uint8Array([33, ...bytes, 33]).subarray(1, bytes.length + 1);
    const text = decode(view);
    view.fill(0);
    print(JSON.stringify(text));
}
const data = new Uint8Array(12);
data.fill(65);
for (let lead = 0; lead < 256; ++lead) {
    data[8] = lead;
    for (const second of [0x7f,0x80,0x8f,0x90,0x9f,0xa0,0xbf,0xc0]) {
        data[9] = second;
        data[10] = 128;
        data[11] = 191;
        print(JSON.stringify(decode(data)));
    }
}
const shared = new Uint8Array(new SharedArrayBuffer(2));
shared.set([195, 169]);
print(decode(shared));
const a = encode("hello"), b = encode("hello");
a[1] = 97;
print(decode(a), decode(b));
"""

CONTRACT = """
import * as utf8 from "scriptw:utf8";
print(encode === utf8.encode, encode.name, decode.name, encode.length, decode.length);
const detached = new Uint8Array(8);
detached.buffer.transfer();
const small = new ArrayBuffer(8, {maxByteLength: 16});
const fixed = new Uint8Array(small, 2, 4);
small.resize(3);
for (const f of [() => encode(42), () => encode(new String("abc")),
                 () => decode(new Uint8ClampedArray(1)), () => decode(new Uint16Array(1)),
                 () => decode(detached), () => decode(fixed), () => new encode("x")]) {
    try { f(); print("unexpected success"); }
    catch (e) { print(e.name); }
}
"""


class Utf8(unittest.TestCase):
    def test_apply_gets_length_once_before_reading_typed_bytes(self):
        # CreateListFromArrayLike must observe the getter, including its
        # mutations and detachment, even if it reports the intrinsic length.
        source = r"""
const chars = String.fromCharCode;
let calls = 0;
const observed = new Uint8Array([65, 66]);
Object.defineProperty(observed, "length", {get() { ++calls; observed[0]++; return 1; }});
print(chars.apply(null, observed), calls);
const changed = new Uint8Array([65, 66]);
Object.defineProperty(changed, "length", {get() { ++calls; changed[1]++; return 2; }});
print(Reflect.apply(chars, null, changed), calls);
const detached = new Uint8Array([65, 66]);
Object.defineProperty(detached, "length", {get() { ++calls; detached.buffer.transfer(); return 2; }});
print(JSON.stringify(chars.apply(null, detached)), calls);
const throwing = new Uint8Array([99]);
Object.defineProperty(throwing, "length", {get() { throw new RangeError(); }});
try { chars.apply(null, throwing); } catch (e) { print(e.name); }
"""
        expected = [b"B 1", b"AC 2", br'"\u0000\u0000" 3', b"RangeError"]
        with tempfile.TemporaryDirectory(dir=ROOT / "build") as directory:
            src = Path(directory) / "typed-apply.js"
            src.write_text(source)
            for runner in ("wtime-aot", "node"):
                with self.subTest(runner=runner):
                    result = subprocess.check_output([SCRIPTW, "run", "--runner", runner, src], timeout=60)
                    self.assertEqual(result.splitlines(), expected)

    def test_native_and_portable(self):
        with tempfile.TemporaryDirectory(dir=ROOT / "build") as directory:
            src = Path(directory) / "codec.mjs"
            src.write_text(REFERENCE + CASES)
            expected = subprocess.check_output(["node", src], timeout=30)
            expected += b"true encode decode 1 1\n" + b"TypeError\n" * 7
            src.write_text('import {encode, decode} from "scriptw:utf8";\n' + CASES + CONTRACT)
            for runner in ("wtime-aot", "node"):
                with self.subTest(runner=runner):
                    result = subprocess.check_output([SCRIPTW, "run", "--runner", runner, src], timeout=60)
                    self.assertEqual(result.splitlines(), expected.splitlines())


if __name__ == "__main__":
    unittest.main()
