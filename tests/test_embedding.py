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
import { encode, decode } from 'scriptw:utf8';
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

const shape = {a:1, b:2, c:3, d:4, e:5, value:"first"};
// Materialize descriptors before the first collection so the repeated
// reads target an old, mutable property table.
Object.defineProperty(shape, "value", {enumerable:false});
const key = Symbol("value");
let bytes = encode("hello");
export function properties(action) {
  function read() {
    return [Reflect.get(shape, "value"), Reflect.get(shape, "extra"),
            Reflect.get(shape, key), decode(bytes)].join("|");
  }
  if (action === "change") {
    shape.extra = "new";
    shape[key] = "symbol";
    shape.value = "second";
    const updated = read();
    delete shape.value;
    delete shape[key];
    Object.setPrototypeOf(shape, {value:"parent"});
    const inherited = read();
    Object.defineProperty(shape, "value", {get() { return this.extra + "!"; }, configurable:true});
    shape[key] = "again";
    bytes = encode("café🏠");
    const accessor = read();
    Object.defineProperty(shape, "value", {value:"last"});
    for (let i=0; i<128; ++i) shape["k"+i] = i;
    return [updated, inherited, accessor, read()].join(";");
  }
  return read();
}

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
export function smallBuffers(seed) {
  let total = 0;
  for (let i = 0; i < 2048; ++i) {
    const n = 1 + (i * 13 + +seed) % 512;
    const b = new Uint8Array(n);
    total += b[0] + b[n-1];
    b[0] = b[n-1] = 123;
  }
  saved = {buf: [total]};
  return total;
}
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
PORTABLE_HOST = """
const assert = require("node:assert/strict");
const mod = new WebAssembly.Module(require("fs").readFileSync(process.argv[1]));
let log = "";
function make(snapshot, load) {
  let e;
  function output(x) {
    log += read(e, x);
    return x >> 32n;
  }
  e = new WebAssembly.Instance(mod, {"scriptw:chunks": {load: id => load(e, id)}, scriptw: {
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
"""

PORTABLE = PORTABLE_HOST + """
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

    def test_split_worker(self):
        src = self.root / "split.mjs"
        src.write_text("""
            export async function request(name) {
                const service = await import(`./services/${name}.mjs`);
                return service.next();
            }
        """)
        services = self.root / "services"
        services.mkdir()
        for name in ("red", "blue"):
            (services / (name + ".mjs")).write_text(
                f'let n=0; export function next() {{return "{name}" + ++n;}}')
        subprocess.run([SCRIPTW, "build", "embedded", "--split", "--additional-module",
                        "services/*.mjs", src], check=True)
        check = """
            const seen = [];
            function load(entry, id) {
                seen.push(id);
                const bytes = require("node:fs").readFileSync(process.argv[1] + ".chunks/" + id + ".wasm");
                new WebAssembly.Instance(new WebAssembly.Module(bytes), {entry});
                return 1;
            }
            const a = make(null, load);
            assert.equal(seen.length, 0);
            assert.deepEqual(call(a, "request", "red"), [0, "red1"]);
            assert.deepEqual(call(a, "request", "red"), [0, "red2"]);
            assert.equal(seen.length, 1);
            assert.deepEqual(call(a, "request", "blue"), [0, "blue1"]);
            assert.equal(new Set(seen).size, 2);
            const b = make(null, load);
            assert.deepEqual(call(b, "request", "red"), [0, "red1"]);
            assert.equal(seen.length, 3);
            assert.deepEqual(call(a, "request", "red"), [0, "red3"]);
        """
        subprocess.run(["node", "-e", PORTABLE_HOST + check, src.with_suffix(".wasm")],
                       check=True, timeout=30)

    def test_clock_and_static_globals(self):
        # Compile separately so a dynamic lookup cannot mask missing services
        # in a smaller worker. Use the same deterministic host clock as above.
        def worker(name, body, expected):
            src = self.root / (name + ".mjs")
            src.write_text("export function run(key) {" + body + "}")
            wasm = src.with_suffix(".wasm")
            subprocess.run([SCRIPTW, "build", "embedded", src], check=True)
            check = 'assert.deepEqual(call(make(), "run", "Date"), [0, process.argv[2]]);'
            subprocess.run(["node", "-e", PORTABLE_HOST + check, wasm, expected],
                           check=True, timeout=30)
            return wasm.stat().st_size

        plain = worker("plain", "return 42", "42")
        for name, body, expected in [
            ("clock", "return Date.now()", "123456"),
            ("clockGlobal", "return globalThis.Date.now()", "123456"),
            ("mathGlobal", "return globalThis.Math.abs(-42)", "42"),
        ]:
            with self.subTest(name=name):
                self.assertLess(worker(name, body, expected), plain * 2)
        worker("dynamic", "return new globalThis[key](0).getUTCFullYear()", "1970")
        worker("escaped", "const C = Date; return C.UTC(1970, 0, 2)", "86400000")
        worker("replaced", "Date.now = () => 17; return Date.now()", "17")
        worker("rebound", "Date = { now() { return 19 } }; return Date.now()", "19")
        worker("locale", "return Intl.getCanonicalLocales('EN-us')[0] + Date.now()", "en-US123456")

    def test_descriptor_changes_and_codec_across_snapshots(self):
        vm = self.instance
        vm.collect()
        self.assertEqual(vm.call("properties"), "first|||hello")
        snap = vm.snapshot()
        for _ in range(2):
            self.assertEqual(vm.call("properties", "change"),
                             "second|new|symbol|hello;parent|new||hello;"
                             "new!|new|again|café🏠;last|new|again|café🏠")
            vm.collect()
            self.assertEqual(vm.call("properties"), "last|new|again|café🏠")
            vm.restore(snap)
            self.assertEqual(vm.call("properties"), "first|||hello")

    def test_small_buffers_after_repeated_sweeps(self):
        for seed in range(8):
            self.assertEqual(self.instance.call("smallBuffers", str(seed)), "0")
            self.instance.collect()
            self.instance.collect()
            self.assertEqual(self.instance.call("retained"), "0")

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

    def test_trailing_json_fits_single_parse_budget(self):
        src = self.root / "parse.mjs"
        src.write_text("""
            export function parse(s) {
                try { return String(JSON.parse(s).length); }
                catch (e) { return e.name; }
            }
        """)
        subprocess.run([SCRIPTW, "precompile", "--embedded", src], check=True)
        program = Program(src.with_suffix(".so"))
        text = "[" + "0," * 50000 + "0]"
        # A second parse of the array would exhaust this 2 MiB instance.
        for suffix, expected in [("", "50001"), ("x", "SyntaxError")]:
            with program.instantiate(max_pages=32) as vm:
                self.assertEqual(vm.call("parse", text + suffix), expected)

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

    def test_old_references_across_automatic_collections(self):
        src = self.root / "generations.mjs"
        src.write_text("""
            const holder = {read: null}, array = [null], map = new WeakMap();
            let weak;
            export function update(s) {
                const view = new Uint8Array(64).subarray(7);
                view[0] = +s;
                holder.read = () => view[0];
                array[0] = {value: +s + 1};
                map.set(holder, {value: +s + 2});
                return new Uint8Array(9 * 1024 * 1024).length;
            }
            export function check() {
                return [holder.read(), array[0].value, map.get(holder).value].join(",");
            }
            export function drop() {
                weak = new WeakRef(array[0]);
                array[0] = null;
                return new Uint8Array(9 * 1024 * 1024).length;
            }
            export function gone() { return weak.deref() === undefined; }
        """)
        lib = src.with_suffix(".so")
        subprocess.run([SCRIPTW, "precompile", "--embedded", "-o", lib, src], check=True)
        with Program(lib).instantiate() as vm:
            vm.collect()
            for i in range(12):
                before = vm.gc_count
                vm.call("update", str(i))
                self.assertEqual(vm.call("check"), f"{i},{i + 1},{i + 2}")
                self.assertGreater(vm.gc_count, before)
                if i == 2:
                    snap = vm.snapshot()
            self.assertLess(vm.memory_bytes, 32 * 1024 * 1024)
            vm.restore(snap)
            self.assertEqual(vm.call("check"), "2,3,4")
            vm.call("update", "42")
            self.assertEqual(vm.call("check"), "42,43,44")
            vm.collect()
            self.assertEqual(vm.call("check"), "42,43,44")
            vm.call("drop")
            self.assertEqual(vm.call("gone"), "true")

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
