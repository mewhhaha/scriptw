"""Exercise the public Scriptw embedding ABI on Linux and portable Wasm."""

import subprocess
import sys
import tempfile
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPTW = ROOT / "build/bin/scriptw"
sys.path.insert(0, str(ROOT / "scripts"))
from scriptw_embed import GuestError, PendingError, Program, TrapError

MODULE = """
import { increment, current } from './state.mjs';
print("init");
export function count(s) { return increment() + ":" + s }
export function emit(s) { print(s); return current() }
export function now() { return Date.now() }
export function take(s) { return arguments.length === 0 ? "none" : s }
export async function echo(s) { return "async:" + await Promise.resolve(s) }
export function late() { return new Promise(() => {}) }
export function fail() { throw new RangeError("bad") }
export async function reject() { throw "rejected" }
export function broken() { throw {toString(){throw "secondary"}} }
export function known() { return eval("6 * 7") }
export function generated(s) { return eval(s) }

let saved;
let weak;
let finalized = 0;
const registry = new FinalizationRegistry(n => {
  Promise.resolve().then(() => { finalized += n; });
});
export function pressure(kib) {
  const buf = new Uint8Array(Math.abs(+kib) * 1024);
  buf[0] = 77;
  saved = {buf};
  const tmp = {buf};
  weak = new WeakRef(tmp);
  registry.register(tmp, 1);
  if (+kib < 0) throw new RangeError("after allocation");
  return buf.length;
}
export function weakGone() { return weak.deref() === undefined }
export function cleanups() { return finalized }
let view;
export function pendingWait() {
  view = new Int32Array(new SharedArrayBuffer(4));
  Atomics.waitAsync(view, 0, 0);
  return pressure("6656");
}
export function wake() { return Atomics.notify(view, 0); }
export function allocate() {
  let buf = new Uint8Array(1024 * 1024);
  buf[0] = increment();
  return buf[0] + ":" + buf[buf.length - 1];
}
function churn(n, box) {
  let sum = 0, buf, ref;
  for (let i=0; i<n; i++) {
    buf = new Uint8Array(1024 * 1024);
    sum += buf[0] + buf[buf.length - 1];
    buf[0] = buf[buf.length - 1] = i;
    if (i === 2) box.buf = buf;
    if (i === 3) ref = new WeakRef({buf});
  }
  saved = box;
  return sum + ":" + buf[0] + ":" + ref.deref().buf[0];
}
export function stress(n) {
  let outer = {name:"alive"}, box = {};
  return ["first", churn(+n, box), outer.name, box.buf[0]].join(":");
}
export function retained() { return saved.buf[0] }

// Retain a small object after the buffers so collection must reuse
// interior holes rather than simply rolling back the end of the heap.
export function buffers() {
  let total = 0;
  for (const n of [65537, 64000, 54000, 49999, 36000, 32768]) {
    for (let j = 0; j < 20; ++j) {
      const buf = new Uint8Array(n);
      total += buf.length + buf[0] + buf[n - 1];
      buf[0] = buf[n - 1] = 123;
    }
  }
  saved = {buf: [total]};
  return total;
}
"""

# Use the raw memory and export protocol independently of the Python host.
PORTABLE = """
const assert = require("node:assert/strict");
const mod = new WebAssembly.Module(require("fs").readFileSync(process.argv[1]));
let log = "";
function make(snapshot) {
  let e;
  function output(x) {
    log += read(e, x);
    return x >> 32n;
  }
  e = new WebAssembly.Instance(mod, {scriptw: {
    stdout: output, stderr: output, clock: () => 123456000000n
  }}).exports;
  if (snapshot) {
    let extra = snapshot.length - e.memory.buffer.byteLength;
    if (extra > 0) e.memory.grow(Math.ceil(extra / 65536));
    new Uint8Array(e.memory.buffer).set(snapshot);
    e.scriptw_restore();
  } else e._initialize();
  return e;
}
function read(e, x) {
  return Buffer.from(e.memory.buffer, Number(x & 0xffffffffn), Number(x >> 32n)).toString();
}
function call(e, name, s = "") {
  const msg = Buffer.from(name + s), p = e.scriptw_reserve(msg.length);
  new Uint8Array(e.memory.buffer).set(msg, p);
  const status = e.scriptw_call(Buffer.byteLength(name));
  return [status, read(e, e.scriptw_result())];
}
const e = make();
assert.deepEqual(call(e, "count", "✈️"), [0, "1:✈️"]);
assert.deepEqual(call(e, "now"), [0, "123456"]);
assert.deepEqual(call(e, "fail"), [1, "RangeError: bad"]);
assert.deepEqual(call(e, "echo", "𐐷"), [0, "async:𐐷"]);
assert.deepEqual(call(e, "stress", "32"), [0, "first:0:31:3:alive:2"]);
const len = Number(e.scriptw_save());
const snapshot = new Uint8Array(e.memory.buffer).slice(0, len);
const f = make(snapshot);
f.scriptw_collect();
assert.deepEqual(call(f, "retained"), [0, "2"]);
assert.deepEqual(call(f, "count", "a"), [0, "2:a"]);
assert.deepEqual(call(e, "count", "b"), [0, "2:b"]);
const bytes = new Uint8Array(f.memory.buffer);
bytes.set(snapshot);
bytes.fill(0, len);
f.scriptw_restore();
assert.deepEqual(call(f, "count", "c"), [0, "2:c"]);
const idle = make(snapshot);
assert.equal(idle.scriptw_maintain(), 0);
assert.deepEqual(call(idle, "pressure", "6656"), [0, "6815744"]);
const before = idle.scriptw_gc_count();
assert.equal(idle.scriptw_maintain(), 1);
assert.equal(idle.scriptw_gc_count(), before + 1n);
assert.equal(idle.scriptw_maintain(), 0);
assert.deepEqual(call(idle, "retained"), [0, "77"]);
idle.scriptw_reserve(1);
assert.throws(() => idle.scriptw_maintain(), WebAssembly.RuntimeError);
assert.equal(log, "init\\n");
assert.throws(() => e._initialize(), WebAssembly.RuntimeError);
"""


class Embedding(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory(dir=ROOT / "build")
        cls.addClassCleanup(temp.cleanup)
        cls.root = Path(temp.name)
        (cls.root / "state.mjs").write_text("""
            let n = 0;
            export function increment() { return ++n }
            export function current() { return n }
        """)
        src = cls.root / "guest.mjs"
        src.write_text(MODULE)
        cls.wasm = src.with_suffix(".wasm")
        cls.lib = src.with_suffix(".so")
        subprocess.run([SCRIPTW, "build", "embedded", src], check=True)
        subprocess.run([SCRIPTW, "precompile", "--embedded", src], check=True)
        cls.program = Program(cls.lib)

    def setUp(self):
        self.log = []
        self.instance = self.program.instantiate(write=lambda fd, data: self.log.append((fd, data)))
        self.addCleanup(self.instance.close)
        self.assertEqual(self.log, [(1, b"init\n")])

    def test_portable(self):
        subprocess.run(["node", "-e", PORTABLE, self.wasm], check=True, timeout=30)

    def test_arguments_and_errors(self):
        call = self.instance.call
        self.assertEqual(call("take"), "none")
        self.assertEqual(call("take", ""), "")
        self.assertEqual(call("echo", "𐐷\0é"), "async:𐐷\0é")
        for name, message in (("fail", "RangeError: bad"), ("reject", "rejected"),
                              ("broken", "Unprintable exception"), ("missing", "TypeError")):
            with self.assertRaisesRegex(GuestError, message):
                call(name)
        with self.assertRaises(PendingError):
            call("late")
        with self.assertRaisesRegex(GuestError, "EvalError"):
            call("generated", "3 + 11")
        self.assertEqual(call("known"), "42")

    def test_snapshots_and_parallel_calls(self):
        self.assertEqual(self.instance.call("count", "a"), "1:a")
        snap = self.instance.snapshot()
        values = [str(x) for x in range(16)]
        self.assertEqual(self.program.map(snap, "count", values, workers=4),
                         ["2:" + x for x in values])
        self.assertEqual(self.instance.call("count", "b"), "2:b")
        self.instance.restore(snap)
        self.assertEqual(self.instance.call("count", "c"), "2:c")
        with self.assertRaises(ValueError):
            Program(self.lib).instantiate(snap)
        barrier = threading.Barrier(2, timeout=10)

        def worker(n):
            output = bytearray()

            def write(fd, data):
                self.assertEqual(fd, 1)
                output.extend(data)
                with self.assertRaisesRegex(RuntimeError, "busy"):
                    clone.call("count")
                with self.assertRaisesRegex(RuntimeError, "busy"):
                    clone.maintain()
                if output.endswith(b"\n"):
                    barrier.wait()

            with self.program.instantiate(snap, write=write) as clone:
                self.assertEqual(clone.call("emit", n), "1")
                self.assertEqual(output, (n + "\n").encode())

        with ThreadPoolExecutor(max_workers=2) as pool:
            list(pool.map(worker, ["left", "right"]))

    def test_idle_maintenance(self):
        vm = self.instance
        self.assertFalse(vm.maintain())
        vm.collect()
        start = vm.gc_count
        snap = vm.snapshot()
        self.assertEqual(vm.call("pressure", "6656"), "6815744")
        self.assertEqual(vm.gc_count, start)
        self.assertTrue(vm.maintain())
        self.assertFalse(vm.maintain())
        self.assertEqual(vm.gc_count, start + 1)
        self.assertEqual(vm.call("retained"), "77")
        self.assertEqual(vm.call("weakGone"), "true")
        self.assertEqual(vm.call("cleanups"), "1")
        vm.restore(snap)
        self.assertEqual(vm.gc_count, start)
        with self.assertRaisesRegex(GuestError, "after allocation"):
            vm.call("pressure", "-6656")
        self.assertTrue(vm.maintain())
        self.assertEqual(vm.call("retained"), "77")

    def test_idle_maintenance_leaves_waiters_pending(self):
        vm = self.instance
        self.assertEqual(vm.call("pendingWait"), "6815744")
        before = vm.gc_count
        self.assertFalse(vm.maintain())
        self.assertEqual(vm.gc_count, before)
        self.assertEqual(vm.call("wake"), "1")

    def test_idle_maintenance_preserves_automatic_budget(self):
        vm = self.instance
        vm.collect()
        start = vm.gc_count
        # A small request crossing the early threshold doesn't own the debt.
        vm.call("pressure", "5632")
        self.assertFalse(vm.maintain())
        vm.call("pressure", "1024")
        self.assertFalse(vm.maintain())
        self.assertEqual(vm.gc_count, start)
        vm.call("pressure", "2048")
        self.assertTrue(vm.maintain())
        self.assertEqual(vm.gc_count, start + 1)
        # When the queue is busy, leave collection to the next reservation.
        vm.call("pressure", "9216")
        self.assertEqual(vm.call("retained"), "77")
        self.assertEqual(vm.gc_count, start + 2)
        self.assertFalse(vm.maintain())

    def test_memory_and_collection(self):
        vm = self.instance
        initial = vm.snapshot()
        with self.program.instantiate(initial, max_pages=vm.memory_bytes // 65536) as limited:
            with self.assertRaises(TrapError):
                limited.call("stress", "96")
            with self.assertRaisesRegex(RuntimeError, "closed"):
                limited.call("count")
        self.assertEqual(vm.call("stress", "96"), "first:0:95:3:alive:2")
        self.assertLess(vm.memory_bytes, 32 * 1024 * 1024)
        vm.collect()
        snap = vm.snapshot()
        with self.program.instantiate(snap) as restored:
            for i in range(60):
                self.assertEqual(restored.call("allocate"), f"{i + 1}:0")
            self.assertLess(restored.memory_bytes, 32 * 1024 * 1024)
            self.assertEqual(restored.call("retained"), "2")
        vm.restore(initial)
        with self.assertRaises(GuestError):
            vm.call("retained")
        self.assertEqual(vm.call("allocate"), "1:0")
        with self.assertRaises(TrapError):
            self.program.instantiate(snap, max_pages=1)

    def test_weak_slots_reached_through_weak_map_values(self):
        # No directly reachable WeakRef or registry can trigger the weak
        # slot pass. Both refs appear only after following two live keys.
        src = self.root / "weak-chain.mjs"
        src.write_text("""
            const root = {}, map = new WeakMap();
            export function setup() {
                const link = {}, target = {};
                map.set(link, [new WeakRef(target), new WeakRef(root)]);
                map.set(root, link);
                return map.get(link)[0].deref() === target;
            }
            export function check() {
                const refs = map.get(map.get(root));
                return refs[0].deref() === undefined && refs[1].deref() === root;
            }
        """)
        lib = src.with_suffix(".so")
        subprocess.run([SCRIPTW, "precompile", "--embedded", "-o", lib, src], check=True)
        with Program(lib).instantiate() as vm:
            vm.collect()
            self.assertEqual(vm.call("setup"), "true")
            vm.collect()
            self.assertEqual(vm.call("check"), "true")

    def test_reuse_mixed_buffer_sizes(self):
        vm = self.instance
        total = str(sum((65537, 64000, 54000, 49999, 36000, 32768)) * 20)
        for i in range(24):
            self.assertEqual(vm.call("buffers"), total)
            vm.collect()
            self.assertEqual(vm.call("retained"), total)
        self.assertLess(vm.memory_bytes, 32 * 1024 * 1024)

    def test_host_exception_discards_instance(self):
        def fail(fd, data):
            raise OSError("writer failed")
        with self.program.instantiate(self.instance.snapshot(), write=fail) as clone:
            with self.assertRaisesRegex(OSError, "writer failed"):
                clone.call("emit", "a")
            with self.assertRaisesRegex(RuntimeError, "closed"):
                clone.call("count")

    def test_script_and_scalar_module(self):
        for suffix, prefix in [("js", ""), ("mjs", "export ")]:
            src = self.root / ("counter." + suffix)
            src.write_text("let n=0;" + prefix + 'function count(s){return (++n)+":"+s}')
            lib = self.root / (suffix + ".so")
            subprocess.run([SCRIPTW, "precompile", "--embedded", "-o", lib, src], check=True)
            with Program(lib).instantiate() as instance:
                self.assertEqual(instance.call("count", "é"), "1:é")


if __name__ == "__main__":
    unittest.main()
