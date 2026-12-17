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
const decodeRange = (buf, off, len) => decoder.decode(new Uint8Array(buf, off, len));
const strict = new TextDecoder("utf-8", {ignoreBOM: true, fatal: true});
const decodeStrict = b => strict.decode(b);
const print = console.log;
"""

CASES = r"""
function checkStrict(view) {
    try { print(JSON.stringify(decodeStrict(view))); }
    catch (e) { print(e.name); }
}
for (const n of [0, 1, 6, 7, 8, 9, 15, 16, 4095, 4096]) {
    for (const tail of [[], [0], [195,169], [224,160,128], [237,159,191], [237,160,128],
                        [240,144,128,128], [244,143,191,191], [244,144,128,128],
                        [226,130], [128], [192,128], [240,144,128,65]]) {
        const buf = new Uint8Array(n + tail.length + 2).fill(65);
        buf.set(tail, n + 1);
        buf[buf.length - 1] = 128;
        checkStrict(buf.subarray(1, buf.length - 1));
    }
}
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
    checkStrict(view);
    const text = decode(view);
    const slice = decodeRange(view.buffer, view.byteOffset, view.byteLength);
    view.fill(0);
    print(JSON.stringify(text), JSON.stringify(slice));
}
const data = new Uint8Array(12);
data.fill(65);
for (let lead = 0; lead < 256; ++lead) {
    data[8] = lead;
    for (const second of [0x7f,0x80,0x8f,0x90,0x9f,0xa0,0xbf,0xc0]) {
        data[9] = second;
        data[10] = 128;
        data[11] = 191;
        checkStrict(data);
        print(JSON.stringify(decode(data)));
    }
}
const shared = new Uint8Array(new SharedArrayBuffer(2));
shared.set([195, 169]);
print(decode(shared));
const snapshot = new Uint8Array(new SharedArrayBuffer(18)).fill(65);
snapshot.set([195,169], 16);
const strictText = decodeStrict(snapshot);
const sharedText = decodeRange(snapshot.buffer, 7, 11);
snapshot.fill(0);
print(strictText, sharedText);
const growing = new ArrayBuffer(8, {maxByteLength: 16});
growing.resize(12);
new Uint8Array(growing).set([65, 66, 67, 68], 8);
print(decodeRange(growing, 8, 4), JSON.stringify(decodeRange(growing, 12, 0)));
growing.resize(8);
try { decodeRange(growing, 8, 4); } catch (e) { print(e.name); }
const a = encode("hello"), b = encode("hello");
a[1] = 97;
print(decode(a), decode(b));
function takeBuffer(fn, value) { return fn(value).buffer; }
for (const sample of ["", "abc", "\ufeffé🙂", "\ud800"]) {
    const buf = takeBuffer(encode, sample);
    print(buf !== takeBuffer(encode, sample), buf.byteLength, JSON.stringify(decode(new Uint8Array(buf))));
}
print(takeBuffer(s => ({get buffer() { return s + "!"; }}), "custom"));
print(takeBuffer(encode.bind(null, "bound"), "x").byteLength);
const proto = Object.getPrototypeOf(Uint8Array.prototype);
const original = Object.getOwnPropertyDescriptor(proto, "buffer");
let retained;
Object.defineProperty(proto, "buffer", {configurable: true, get() { retained = this; return 42; }});
const observed = takeBuffer(encode, "shared");
Object.defineProperty(proto, "buffer", original);
print(observed, decode(retained));
Object.defineProperty(Uint8Array.prototype, "buffer", {configurable: true, get() { return this; }});
const shadow = takeBuffer(encode, "shadow");
delete Uint8Array.prototype.buffer;
print(shadow instanceof Uint8Array, decode(shadow));
"""

CONTRACT = """
import * as utf8 from "scriptw:utf8";
print(encode === utf8.encode, encode.name, decode.name, encode.length, decode.length,
      decodeStrict === utf8.decodeStrict, decodeStrict.name, decodeStrict.length,
      decodeRange === utf8.decodeRange, decodeRange.name, decodeRange.length);
const detached = new Uint8Array(8);
detached.buffer.transfer();
const small = new ArrayBuffer(8, {maxByteLength: 16});
const fixed = new Uint8Array(small, 2, 4);
small.resize(3);
for (const [buf, off, len] of [[detached.buffer, 0, 0], [fixed, 0, 0], [small, "1", 1],
                              [small, 0, {valueOf() { print("coerced"); return 0; }}],
                              [small, 4, 0], [small, 2, 2], [small, -1, 0], [small, 0, 1.5],
                              [small, 0, Infinity], [small, NaN, 0], [small, 2, 4294967295],
                              [small, 4294967296, 0]]) {
    try { decodeRange(buf, off, len); print("unexpected success"); }
    catch (e) { print(e.name); }
}
for (const f of [() => encode(42), () => encode(new String("abc")),
                 () => decode(new Uint8ClampedArray(1)), () => decode(new Uint16Array(1)),
                 () => decode(detached), () => decode(fixed), () => new encode("x"),
                 () => decodeStrict(detached), () => decodeStrict(fixed),
                 () => decodeStrict(new Uint8ClampedArray(1)), () => decodeStrict(new Uint16Array(1))]) {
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
            expected += b"true encode decode 1 1 true decodeStrict 1 true decodeRange 3\n"
            expected += b"TypeError\n" * 4 + b"RangeError\n" * 8 + b"TypeError\n" * 11
            src.write_text('import {encode, decode, decodeStrict, decodeRange} from "scriptw:utf8";\n' + CASES + CONTRACT)
            for runner in ("wtime-aot", "node"):
                with self.subTest(runner=runner):
                    result = subprocess.check_output([SCRIPTW, "run", "--runner", runner, src], timeout=60)
                    self.assertEqual(result.splitlines(), expected.splitlines())


if __name__ == "__main__":
    unittest.main()
