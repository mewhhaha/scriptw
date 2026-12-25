"""Loop collection under allocation pressure, including implicit JS calls."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SCRIPTW = ROOT / "build" / "bin" / "scriptw"
WASI = """
const {WASI} = require("node:wasi");
const wasi = new WASI({version: "preview1", returnOnExit: true});
const mod = new WebAssembly.Module(require("node:fs").readFileSync(process.argv[1]));
const instance = new WebAssembly.Instance(mod, wasi.getImportObject());
process.exitCode = wasi.start(instance);
console.error(instance.exports.memory.buffer.byteLength);
"""


class LoopCollection(unittest.TestCase):
    def measure(self, source, native=False, outlined=False):
        with tempfile.TemporaryDirectory(dir=ROOT / "build") as directory:
            src = Path(directory) / "loop.js"
            wasm = src.with_suffix(".wasm")
            src.write_text(source)
            expected = subprocess.check_output(
                ["node", "-e", "globalThis.print = console.log;\n" + source], timeout=30)
            flags = ["--explain"] if outlined else []
            build = subprocess.run([SCRIPTW, "build", "wasi", *flags, "-o", wasm, src],
                                   check=True, timeout=30, stderr=subprocess.PIPE if outlined else None)
            if outlined:
                runtime, = (r for r in map(json.loads, build.stderr.splitlines()) if r["scope"] == "runtime")
                self.assertTrue(any(name.startswith("arm.") for name in runtime["symbols"]))
            run = subprocess.run(["node", "--no-warnings", "-e", WASI, wasm],
                                 capture_output=True, check=True, timeout=30)
            self.assertEqual(run.stdout, expected)
            if native:
                self.assertEqual(subprocess.check_output(
                    [SCRIPTW, "run", "--runner", "wtime-aot", src], timeout=60), expected)
            return int(run.stderr)

    def test_forwarded_captures_survive_collection(self):
        # A returned closure is the last root for the two captured objects,
        # the mutable counter, and a function with its own environment.
        self.measure("""
            function make(left, right) {
                "use strict";
                let count = 0;
                function read(x) { return x.value + count; }
                return function forward() {
                    return function next() {
                        ++count;
                        return [left.value, count, right.value, read(left), read.name];
                    };
                };
            }
            function run() {
                const next = make({value: 41}, {value: 17})();
                print(next().join(","));
                for (let i = 0; i < 80000; ++i) {
                    const tmp = make({value: i}, {value: -i})();
                    if (tmp()[3] !== i + 1) throw Error("bad capture");
                }
                print(next().join(","));
            }
            run();
        """, native=True)

    def test_pending_operands_survive_collection(self):
        # An inlined map or filter runs its loop while the earlier operands
        # of the same expression are held only by the Wasm stack.
        self.measure("""
            const rows = [];
            for (let i = 0; i < 60000; i++) rows.push("k" + i);
            function check(round) {
                const seen = [];
                const literal = ["head-" + round, rows.map(k => k + "-" + round + "-" + k).length];
                seen.push("call-" + round, rows.filter(k => (k + "+" + round).length > 3).length);
                const text = ("text-" + round) + rows.map(k => k + "/" + round).length;
                const noise = [];
                for (let i = 0; i < 20; i++) noise.push("noise" + i + round);
                return literal[0] === "head-" + round && seen[0] === "call-" + round &&
                       text === "text-" + round + "60000";
            }
            function* steps() {
                for (let round = 0; ; round++) {
                    const literal = ["head-" + round, rows.map(k => k + "-" + round + "-" + k).length];
                    const noise = [];
                    for (let i = 0; i < 20; i++) noise.push("noise" + i + round);
                    yield literal[0] === "head-" + round;
                }
            }
            let bad = 0;
            const step = steps();
            for (let round = 0; round < 12; round++) {
                if (!check(round)) bad++;
                if (!step.next().value) bad++;
            }
            print("bad", bad);
        """, native=True)

    def test_alias_fields_survive_collection(self):
        # The second field is live only on an exceptional exit. Both
        # objects must remain roots after their container disappears.
        self.measure("""
            function hold(n) { return {value: n}; }
            function run(n) {
                const row = {left: hold(n), right: hold(n + 1)};
                const a = row, b = a;
                let last;
                try {
                    for (let i = 0; i < 180000; ++i) last = hold(i);
                    if (n) throw last;
                } catch (e) { print(b.right.value, e.value); }
                print(a.left.value);
            }
            run(7);
        """, native=True)

    def test_strict_function_and_prototype_survive_independently(self):
        # Break both original links and grow the two inline property tables.
        # The retained prototype must not rely on the function staying live.
        self.measure("""
            function make(value) {
                "use strict";
                return function read(arg) { return value + arg; };
            }
            function detached() {
                const proto = make(1).prototype;
                delete proto.constructor;
                proto.marker = {value: 42};
                return proto;
            }
            function run() {
                const fn = make(7), proto = detached();
                print(Reflect.ownKeys(fn).join(","), fn.name, fn.length,
                      fn.prototype.constructor === fn, fn.prototype !== make(7).prototype);
                fn.prototype = {replacement: true};
                for (let i = 0; i < 80; ++i) fn["key" + i] = i;
                for (let i = 0; i < 80000; ++i) {
                    const next = make(i);
                    if (next(1) !== i + 1) throw Error("lost capture");
                }
                print(proto.marker.value, fn(3), fn.key79, new fn().replacement);
            }
            run();
        """, native=True)

    def test_wide_frame_survives_collection(self):
        # All of these objects are newer than run's entry watermark.
        # No container keeps them alive during the allocation loop.
        bindings = "\n".join(f"const v{i} = {{value: seed + {i}}};" for i in range(83))
        values = ",".join(f"v{i}.value" for i in range(83))
        source = f"""
            function run(seed) {{
                {bindings}
                let last;
                for (let i = 0; i < 180000; ++i) last = {{value: i}};
                return [{values},last.value].join(",");
            }}
            print(run(31));
        """
        self.assertLess(self.measure(source, native=True), 8 * 1024 * 1024)

    def test_roots_across_nested_loops_and_handlers(self):
        # The buffers die before the next checkpoint. The carried object
        # crosses both inner loops and is read only via the outer backedge.
        # Two other objects are used exclusively on exceptional exits.
        buffers = [f"""
            const bytes{i} = new Uint8Array(524288);
            bytes{i}[0] = seed + {i};
            total += bytes{i}[0];
            for (let j = 0; j < 30000; ++j) last = {{value: j}};
            total += last.value;
        """ for i in range(20)]
        source = """
            function work(seed) {
                let total = 0, last, carried;
                const caught = {value: seed + 100}, cleanup = {value: seed + 200};
                try {
                    BUFFERS
                    for (let n = 0; n < 3; ++n) {
                        for (let i = 0; i < 180000; ++i) last = {value: i};
                        if (n) print(carried.value, last.value);
                        carried = {value: seed + n};
                        for (let i = 0; i < 180000; ++i) last = {value: i + n};
                    }
                    throw last;
                } catch (e) { print(caught.value, e.value); }
                finally { print(cleanup.value, total); }
            }
            work(31);
        """
        # Exercise bodies below and above the 16 KiB outlining threshold.
        for count in (8, 20):
            with self.subTest(buffers=count):
                program = source.replace("BUFFERS", "\n".join(buffers[:count]))
                self.assertLess(self.measure(program, native=True), 8 * 1024 * 1024)

    def test_implicit_allocation(self):
        for name, setup, body in [
            ("projected", "", """
                const row = {s: 'long enough string' + i, weight: 1};
                total += row.s.length + row.weight;
            """),
            ("dense", "", """
                const row = ['long enough string' + i, 1];
                total += row[0].length + row[1];
            """),
            ("getter", "const reader = {get item(){return [1,2,3]}};",
             "total = reader.item[0];"),
        ]:
            with self.subTest(name=name):
                sizes = []
                for n in (10000, 100000, 1000000):
                    sizes.append(self.measure(setup + """
                        function sum(n) {
                            let total = 0;
                            for (let i = 0; i < n; ++i) { %s }
                            return total;
                        }
                        print(sum(%d));
                    """ % (body, n), native=n == 1000000))
                # Allow pages for the first collection, then require reuse.
                self.assertLess(sizes[1] - sizes[0], 4 * 1024 * 1024)
                self.assertLessEqual(sizes[2] - sizes[1], 1024 * 1024)

    def test_promise_queue_reuses_consumed_slots(self):
        # Two jobs keep each other queued throughout one drain. Reusing the
        # consumed prefix must preserve the order of the remaining jobs.
        source = """
            const jobs = [Promise.resolve(0), Promise.resolve(1)];
            const limit = %d;
            let done = 0, ordered = true;
            function step(id) {
                if (id !== (done & 1)) ordered = false;
                ++done;
                if (done <= limit) jobs[id].then(step);
                if (done === limit + jobs.length) print(done, ordered);
            }
            jobs[0].then(step);
            jobs[1].then(step);
        """
        short = self.measure(source % 60000)
        long = self.measure(source % 300000, native=True)
        self.assertLessEqual(long - short, 1024 * 1024)

    def test_json_results_across_collections(self):
        # Alternate a stable shape with enough unrelated garbage to recycle
        # its last result. Keep an older returned string alive independently.
        self.measure("""
            function serialize(record) { return JSON.stringify(record); }
            function body(status) { return serialize({status, error: "policy"}); }
            const first = body(401);
            let total = 0;
            for (let i = 0; i < 180000; i++) {
                const text = "unrelated temporary string " + i;
                total += text.length;
                if (i % 257 === 0 && body(403) !== '{"status":403,"error":"policy"}') {
                    throw Error("changed response");
                }
            }
            print(total, first, body(403));
        """, native=True)

    def test_decimal_strings_across_collections(self):
        # Retain short strings while other numbers compete for the same
        # slots. Longer results must survive reuse of unrelated heap blocks.
        self.measure("""
            const values = [0, -0, -1, 0.125, -0.125, 99999999, 100000000,
                            1234567890123, 1e-7, 1e21, Infinity, -Infinity, NaN];
            const saved = [];
            for (let i=0; i<512; i++) saved.push(String(i));
            let total = 0;
            for (let i=0; i<160000; i++) {
                total += ("temporary allocation " + i).length;
                if (i % 1024 === 0) {
                    for (let j=0; j<512; j++) {
                        if (String(j) !== saved[j]) throw Error("changed decimal");
                    }
                    for (const n of values) total += String(n).length;
                }
            }
            print(total, saved.join(","), values.map(String).join(","));
        """, native=True)

    def test_private_numeric_pair(self):
        # Materializing this pair every iteration crosses the loop budget
        # several times, even when collection keeps up with allocation.
        source = """
            function sum(n) {
                let total = 0;
                for (let i = 0; i < n; ++i) {
                    const pair = [i, i + 1];
                    total += pair[0] + pair[1];
                }
                return total;
            }
            print(sum(250000));
        """
        self.assertLess(self.measure(source, native=True), 1024 * 1024)

    def test_batch_ownership_across_collections(self):
        source = """
            let saved;
            function read(row) { return row.i + row.meta.offset; }
            function consume(rows, cb) {
                const out = [];
                for (const row of rows) out.push(cb(row));
                return out;
            }
            function run(n) {
                const rows = [];
                for (let i=0; i<n%32+1; i++) rows.push({i,meta:{offset:n}});
                return consume(rows, read);
            }
            const original = read;
            let checksum = 0;
            for (let i=0; i<50000; ++i) {
                if (i===123) read = r => { saved=r; return r.i; };
                const result = run(i);
                checksum += result[result.length-1];
                read = original;
            }
            print(checksum, saved.i, saved.meta.offset);
        """
        self.assertLess(self.measure(source, native=True), 8 * 1024 * 1024)

    def test_escaping_record_size(self):
        for width in (255, 256, 257, 513):
            fields = ",".join(f"a{i}:{i}" for i in range(width))
            with self.subTest(width=width):
                self.measure("const obj={" + fields + "};const next={keep:42};"
                             "print(Object.keys(obj).length,obj.a0,obj.a" + str(width-1) +
                             ",next.keep,JSON.stringify(obj).length);", native=True)

    def test_wide_record_growth(self):
        for width in (17, 33, 65):
            fields = ",".join(f"a{i}:n" for i in range(width - 1))
            for append in (True, False):
                with self.subTest(width=width, append=append):
                    literal = "{" + fields + ("}; obj.more=n;" if append else ",more:n};")
                    source = ("let s=0; for(let n=0;n<10000;++n){let obj=" +
                              literal + "s+=obj.more+obj.a0;} print(s);")
                    self.assertLess(self.measure(source, native=True), 1024 * 1024)

    def test_sparse_views_across_collections(self):
        # Keep only interior views of large buffers among tiny records.
        # Rotate the surviving ranges as reclaimed storage is overwritten.
        memory_bytes = self.measure("""
            const keep = [];
            let sum = 0;
            for (let i = 0; i < 240000; i++) {
                const item = {left:i, right:i+1};
                if (i % 251 === 0) {
                    const bytes = new Uint8Array(12291 + i % 127);
                    const view = bytes.subarray(4093 + i % 7, bytes.length - 1);
                    view[0] = i;
                    view[4096] = i >> 4;
                    view[view.length-1] = i >> 8;
                    keep[(i / 251) % 31] = {view, item};
                }
                if (i % 31 === 0) {
                    const scratch = new Uint8Array(496 + i % 33);
                    sum += scratch[i % 496];
                    scratch.fill(255);
                }
                sum += item.left;
            }
            for (const pair of keep) {
                const v = pair.view;
                print(pair.item.right, v[0], v[4096], v[v.length-1]);
            }
            print(sum);
        """, native=True)
        self.assertLess(memory_bytes, 16 * 1024 * 1024)

    def test_live_roots(self):
        # Keep a reference beyond the previous fixed 1024-local spill area.
        padding = ", ".join(f"x{i} = {i}" for i in range(1030))
        for name, source in [
            ("nested-records", """
                function make(i) { return {id:i, headers:{value:i+1}}; }
                function run() {
                    const first = make(1);
                    const child = make(2).headers;
                    delete first.headers;
                    let last;
                    for (let i = 0; i < 250000; ++i) last = make(i);
                    print(first.id, child.value, last.id, last.headers.value);
                }
                run();
            """),
            ("wide", """
                function wide(n) {
                    let %s;
                    const keep = [n, x1029];
                    let last;
                    for (let i = 0; i < 250000; i++) last = 'temporary string' + i;
                    return keep.join('-') + last;
                }
                print('caller' + 123 + wide(7));
            """ % padding),
            ("suspended", """
                function* work() {
                    const before = yield 1;
                    const keep = [before, 'saved'];
                    let last;
                    for (let i = 0; i < 250000; i++) last = 'temporary string' + i;
                    yield last;
                    return keep.join('-');
                }
                const g = work();
                print(g.next().value, g.next('input').value, g.next().value);
            """),
            ("coercion", """
                function run(x) {
                    let total = 0;
                    for (let i = 0; i < 250000; i++) total += +x;
                    return total;
                }
                print(run({valueOf() {return [3, 4][0]}}));
            """),
        ]:
            with self.subTest(name=name):
                self.assertLess(self.measure(source, native=True), 8 * 1024 * 1024)

    def test_outlined_switch_arms(self):
        # Large enough to split. Exercise a live input, a value allocated
        # inside an arm, a nested catch and an exception crossing the call.
        # The break and outer catch must still see writes in the parent.
        padding = "box.n += 1;\n" * 60
        source = """
            function dispatch(kind, box) {
                let saved = {value: box.n};
                switch (kind) {
                case 0:
                    PAD
                    if (box.stop) { saved.value = 91; break; }
                    return 8;
                case 1:
                    PAD
                    let keep = {value: box.n};
                    let last;
                    for (let i=0; i<180000; ++i) last = 'temporary string' + i;
                    try { throw last; } catch (e) {
                        last = [saved.value, keep.value, e].join(',');
                    }
                    return last;
                case 2:
                    PAD
                    if (box.stop) throw new Error('through helper');
                    return saved.value;
                case 3:
                    try {
                        if (box.stop) {
                            PAD
                            saved = {value: 44};
                            throw 1;
                        }
                    } catch (e) { return saved.value + e; }
                    return 0;
                default:
                    PAD
                    return saved.value + box.n;
                }
                return saved.value;
            }
            for (const kind of [0, 1, 2, 3, 4]) {
                try { print(dispatch(kind, {stop:true, n:17})); }
                catch (err) { print(err.message); }
            }
        """.replace("PAD", padding)
        self.assertLess(self.measure(source, native=True, outlined=True), 8 * 1024 * 1024)

    def test_cyclic_read_selection(self):
        source = """
            var rows, keys;
            function masked() {
                var sum = 0;
                for (var i = 0; i < 8192; i++) sum += rows[i & 63][keys[i & 3]];
                return sum;
            }
            function remainder() {
                var sum = 0;
                for (var i = 0; i <= 8191; i++) sum += rows[i % 64][keys[i % 4]];
                return sum;
            }
            function lexical(rows, keys) {
                let sum = 0;
                for (let i = 0; i < 128; ++i) { sum += rows[i & 1][keys[i % 4]]; }
                return sum;
            }
            function effectful() {
                var sum = 0;
                for (var i = 0; i < 8192; i++) sum += rows[i & 63][keys[i & 3]]++;
                return sum;
            }
            function irregular() {
                var sum = 0;
                for (var i = 0; i < 8192; i++) sum += rows[i % 63][keys[i % 4]];
                return sum;
            }
            print(masked(), remainder(), lexical(rows, keys), effectful(), irregular());
        """
        with tempfile.TemporaryDirectory(dir=ROOT / "build") as directory:
            wasm = Path(directory) / "reads.wasm"
            build = subprocess.run(
                [SCRIPTW, "build", "wasi", "--module", "--explain", "-o", wasm, "-"],
                input=source, text=True, capture_output=True, check=True, timeout=30)
        admitted = {r["start"] for r in map(json.loads, build.stderr.splitlines())
                    if r["scope"] == "cyclic-read" and r["bytes"] > 0}
        expected = {source.index("for (", source.index("function " + name))
                    for name in ("masked", "remainder", "lexical")}
        self.assertEqual(admitted, expected)

    def test_per_loop_selection(self):
        src = """
            function work(x) {
                let total = 0;
                for (let i = 0; i < 500; ++i) total += i * 2;
                for (let i = 0; i < 500; ++i) {
                    if (i > 0) for (let j = 0; j < 5; ++j) x.read();
                }
                return total;
            }
        """
        ir = subprocess.check_output([SCRIPTW, "dump-ir", "-"], input=src, text=True, timeout=30)
        loops = [line.strip() for line in ir.splitlines() if line.strip().startswith("loop ")]
        self.assertEqual(loops, ["loop 1", "loop 1 1", "loop 1 1"])


if __name__ == "__main__":
    unittest.main()
