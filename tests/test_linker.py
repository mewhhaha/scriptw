"""Exercise declared imports and shared memory through the public host API."""

import asyncio
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCRIPTW = ROOT / "build/bin/scriptw"
sys.path.insert(0, str(ROOT / "scripts"))
from scriptw_embed import GuestError, HostError, Linker, Program, SharedBuffer

REGISTRY = {
    "dd:host": {"add": "number,number->number", "echo": "string->string",
                "mirror": "bytes->bytes", "later": "async string->string",
                "fail": "->void", "sync": "->void"},
    "app:data": {"mem": "shared:64", "second": "shared:8"},
}

OPS = """
function ops() {
  let out = [];
  for (const T of [Int8Array, Uint8Array, Int16Array, Uint16Array,
                   Int32Array, Uint32Array, BigInt64Array, BigUint64Array]) {
    const a = new T(mem, 8);
    const wide = a.BYTES_PER_ELEMENT === 8;
    const x = wide ? -1n : -1, y = wide ? 7n : 7;
    out.push(Atomics.store(a,0,x), Atomics.load(a,0), Atomics.compareExchange(a,0,x,y),
             Atomics.add(a,0,y), Atomics.sub(a,0,y), Atomics.and(a,0,y),
             Atomics.or(a,0,y), Atomics.xor(a,0,y), Atomics.exchange(a,0,x), a[0]);
  }
  return out.join(",");
}
"""

SOURCE = """
import {add, echo, mirror, later, fail, sync} from "dd:host";
import {mem, second} from "app:data";
export function portable() {
  return add(Atomics.add(new Int32Array(mem), 0, 1), 2);
}
export function numbers() {
  return [add(3,39), add.length, add.name, Object.is(add(-0,-0),-0),
          Number.isNaN(add(Infinity,-Infinity))].join(",");
}
export function binary() {
  let b = new Uint8Array([9,1,2,3,7]);
  const r = mirror(b.subarray(1,4));
  return [r instanceof Uint8Array,r.join(""),b.join("")].join(",");
}
let retained;
export function keep(s) {
  const data = new Uint8Array(+s);
  data[0] = 255;
  retained = mirror(data);
  return echo("é".repeat(+s));
}
export function readLast() { return retained[retained.length-1]; }
export function bad() { add(2, {valueOf(){ throw "conversion"; }}); }
export function detached() {
  const b = new Uint8Array(4);
  b.buffer.transfer();
  mirror(b);
}
export function error() { fail() }
export async function future(s) { return await later(echo(s)); }
export async function race() { return await Promise.race([later("slow"), later("fast")]); }
export async function rejected() {
  try { await later("fail"); } catch (e) { return e.message; }
}
export function info() { return [mem instanceof SharedArrayBuffer, mem.byteLength, mem.growable].join(","); }
export function wait() { return Atomics.wait(new Int32Array(mem),0,0,5000); }
export async function waitAsync() { return await Atomics.waitAsync(new Int32Array(mem),0,0,5000).value; }
export function notify() { return Atomics.notify(new Int32Array(mem),0,1); }
export function timeout() { return Atomics.wait(new Int32Array(mem),0,0,1); }
export async function expired() {
  const view = new Int32Array(mem);
  const a = Atomics.waitAsync(view, 0, 0, 1);
  const b = Atomics.waitAsync(view, 0, 0, 1000);
  Atomics.wait(view, 1, 0, 10);
  return [Atomics.notify(view,0,1), await a.value, await b.value].join(",");
}
export function stress(n) {
  const a = new Int32Array(mem);
  sync();
  for (let k=0; k<+n; k++) Atomics.add(a,0,1);
  return Atomics.add(new Uint8Array(second),0,1);
}
export function read() { return new DataView(mem).getInt32(0,true); }
export function growHeap() { return new Uint8Array(8*1024*1024).length; }
export """ + OPS


PORTABLE = """
const assert = require("node:assert/strict");
const mod = new WebAssembly.Module(require("fs").readFileSync(process.argv[1]));
const imports = {};
for (const {module, name} of WebAssembly.Module.imports(mod)) {
  (imports[module] ??= {})[name] = () => { throw Error("unexpected import " + name); };
}
imports["dd:host"]["add|nn>n"] = arg => {
  const p = Number(arg), v = new DataView(e.memory.buffer);
  v.setFloat64(p+24, v.getFloat64(p+32,true) + v.getFloat64(p+40,true), true);
  return 0n;
};
const e = new WebAssembly.Instance(mod, imports).exports;
e._initialize();
assert(e.memory.buffer instanceof SharedArrayBuffer);
const view = new Int32Array(e.memory.buffer, 65536, 1);
Atomics.store(view, 0, 40);
const name = Buffer.from("portable"), p = e.scriptw_reserve(name.length);
new Uint8Array(e.memory.buffer).set(name, p);
assert.equal(e.scriptw_call(0x80000000 | name.length), 0);
const r = e.scriptw_result();
assert.equal(Buffer.from(e.memory.buffer, Number(r & 0xffffffffn), Number(r >> 32n)).toString(), "42");
assert.equal(Atomics.load(view, 0), 41);
"""


class HostLinker(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory(dir=ROOT / "build")
        cls.addClassCleanup(temp.cleanup)
        cls.root = Path(temp.name)
        cls.registry = cls.root / "host.json"
        cls.registry.write_text(json.dumps(REGISTRY))
        src = cls.root / "guest.mjs"
        src.write_text(SOURCE)
        for cmd in ("check", "dump-ir"):
            subprocess.run([SCRIPTW, cmd, "--link", cls.registry, src], check=True, stdout=subprocess.PIPE)
        cls.lib = src.with_suffix(".so")
        subprocess.run([SCRIPTW, "precompile", "--embedded", "--link", cls.registry, src], check=True)

    def setUp(self):
        async def later(s):
            if s == "fail":
                raise HostError("rejected")
            if s == "slow":
                await asyncio.sleep(.05)
            return s

        def fail():
            raise HostError("host error")

        self.linker = Linker()
        barrier = threading.Barrier(4, timeout=10)

        def synchronize():
            barrier.wait()

        values = dict(add=lambda a, b: a + b, echo=lambda s: s, mirror=lambda b: b[::-1],
                      later=later, fail=fail, sync=synchronize)
        for name, fn in values.items():
            self.linker.define("dd:host", name, fn)
        self.linker.define("app:data", "mem", SharedBuffer(64))
        self.linker.define("app:data", "second", SharedBuffer(8))
        self.program = self.linker.link(self.lib)
        self.vm = self.program.instantiate()
        self.addCleanup(self.vm.close)

    def test_strict_host_values_and_promises(self):
        self.assertEqual(self.vm.call("numbers"), "42,2,add,true,true")
        self.assertEqual(self.vm.call("binary"), "true,321,91237")
        for method in ["bad", "detached"]:
            with self.assertRaisesRegex(GuestError, "TypeError"):
                self.vm.call(method)
        with self.assertRaisesRegex(GuestError, "Error: host error"):
            self.vm.call("error")
        text = "𐐷\0é\ud800"
        self.assertEqual(self.vm.call("future", text), text)
        self.assertEqual(self.vm.call("race"), "fast")
        self.assertEqual(self.vm.call("rejected"), "rejected")

    def test_response_lifetime_across_collection(self):
        for size in (1, 32, 33, 64, 65, 4096):
            self.assertEqual(self.vm.call("keep", str(size)), "é" * size)
            self.vm.collect()
            self.assertEqual(self.vm.call("readLast"), "255")

    def test_shared_workers_and_snapshot_restore(self):
        self.assertEqual(self.vm.call("info"), "true,64,false")
        snap = self.vm.snapshot()
        result = self.program.map(snap, "stress", ["15000"] * 8, workers=4)
        self.assertEqual(sorted(result), list("01234567"))
        self.vm.call("growHeap")
        self.vm.restore(snap)
        self.assertEqual(self.vm.call("read"), "120000")
        self.assertEqual(self.vm.call("wait"), "not-equal")
        self.assertEqual(self.vm.call("waitAsync"), "not-equal")

    def test_worker_notifications(self):
        self.assertEqual(self.vm.call("timeout"), "timed-out")
        self.assertEqual(self.vm.call("expired"), "1,timed-out,ok")
        with self.program.instantiate() as peer, ThreadPoolExecutor(max_workers=1) as pool:
            for name in ("wait", "waitAsync"):
                result = pool.submit(peer.call, name)
                deadline = time.monotonic() + 4
                while self.vm.call("notify") == "0":
                    self.assertLess(time.monotonic(), deadline)
                    time.sleep(.001)
                self.assertEqual(result.result(timeout=5), "ok")
                self.assertEqual(self.vm.call("notify"), "0")

    def test_atomic_lanes(self):
        expected = subprocess.check_output(["node", "-e",
            "const mem=new SharedArrayBuffer(64);" + OPS + "console.log(ops())"], text=True)
        self.assertEqual(self.vm.call("ops"), expected.strip())

    def test_portable(self):
        wasm = self.root / "portable.wasm"
        subprocess.run([SCRIPTW, "build", "embedded", "--link", self.registry,
                        "-o", wasm, self.root / "guest.mjs"], check=True)
        subprocess.run(["node", "-e", PORTABLE, wasm], check=True, timeout=30)

    def test_link_errors(self):
        with self.assertRaisesRegex(ValueError, "missing host binding"):
            Program(self.lib)
        with self.assertRaisesRegex(ValueError, "duplicate binding"):
            self.linker.define("dd:host", "add", None)
        with self.assertRaisesRegex(ValueError, "wrong shared buffer"):
            Linker().define("app:data", "mem", SharedBuffer(8)).link(self.lib)
        invalid = self.root / "invalid.json"
        for desc in ('{"m":{"f":"->void","f":"->number"}}', '{"m":{"f":"int->number"}}',
                     '{"scriptw:utf8":{"encode":"string->bytes"}}',
                     '{"m":{"buf":"shared:0"}}', '{"scriptw":{"clock":"->void"}}'):
            invalid.write_text(desc)
            result = subprocess.run([SCRIPTW, "build", "embedded", "--link", invalid, "-"],
                                    input=b"", capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(result.stdout, b"")


if __name__ == "__main__":
    unittest.main()
