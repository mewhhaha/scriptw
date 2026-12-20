"""Cross-check compiler region claims against WABT and independent entry counters."""
from pathlib import Path
import shutil
import sys
import tempfile
import unittest

from bench_peers import counters, ROOT
from profile_allocations import measure
sys.path.insert(0, str(ROOT / "scripts"))
from wasm_effects import compile_graph


@unittest.skipUnless(all(shutil.which(k) for k in ("wasm-objdump", "wasm-validate", "wat2wasm", "wasm2wat")),
                     "WABT required for independent Wasm audit")
class Effects(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.source = Path(work.name) / "app.js"
        self.output = self.source.with_suffix(".wasm")

    def graph(self, source, target="wasi"):
        self.source.write_text(source)
        return compile_graph(ROOT / "build/bin/scriptw", target, self.source, self.output)

    def test_allocator_entries_match_direct_call_sites(self):
        # Keep many live values across a loop so the module uses GC spill helpers.
        source = """
        function make(i) {
            const a=[i], b=[i], c=[i], d=[i], e=[i], f=[i], g=[i], h=[i], j=[i];
            for (let k=0; k<2; ++k) a.push(k);
            return [a,b,c,d,e,f,g,h,j];
        }
        let result;
        for (let n=0; n<3000; ++n) result=make(n);
        print(1);
        print(result[8][0]);
        """
        graph = self.graph(source)
        cost = counters(self.output, "node", b"2999\n", 1, graph.symbols)
        sites, gc = measure(ROOT / "build/bin/scriptw", "node", source, self.source.parent)
        self.assertEqual(cost["collections"], gc)
        self.assertEqual(cost["allocations"], sum(n for n, _ in sites.values()))
        self.assertEqual(cost["requested_bytes"], sum(b for _, b in sites.values()))

    def test_artifact_and_region_have_different_bounds(self):
        minimal = self.graph('print("done");').report()
        self.assertEqual(minimal["allocation_bound"], 0)
        costs = []
        for trips in (1, 100000):
            js = """
            function sum(n) {
                let x=0;
                for(let i=0;i<n;++i){const pair=[i,i+1];x+=pair[0]+pair[1];}
                return x;
            }
            if(sum(%d)!==%d) throw 1;
            print("done");
            """ % (trips, trips**2)
            graph = self.graph(js)
            report = graph.report()
            self.assertIsNone(report["allocation_bound"])
            self.assertIn("allocate", report["blockers"])
            region, = report["regions"]
            self.assertEqual(region["allocation"], "none")
            self.assertTrue(js[region["start"]:region["end"]].startswith("for("))
            with self.assertRaises(ValueError):
                graph.verify_region(dict(region, bytes=region["bytes"] + 1))
            cost = counters(self.output, "node", b"done\n", 0, graph.symbols)
            costs.append(cost["allocations"])
            self.assertEqual(cost["collections"], 0)
        self.assertEqual(costs[0], costs[1])

    def test_cyclic_read_helpers(self):
        graph = self.graph("""
            function read(rows, keys) {
                var sum = 0;
                for (var i = 0; i < 128; i++) sum += rows[i & 1][keys[i & 1]];
                return sum;
            }
            print(read([{x:1}, {y:2}], ["x", "y"]));
        """)
        region, = graph.report()["regions"]
        self.assertEqual(region["scope"], "cyclic-read")
        self.assertGreater(region["bytes"], 0)
        with self.assertRaises(ValueError):
            graph.verify_region(dict(region, scope="guarded-for"))
        graph.seeds["allocate"].add(graph.symbols["prop_scan"])
        with self.assertRaises(ValueError):
            graph.verify_region(region)

    def test_unknown_and_observable_effects(self):
        for body in ('x += "a"', 'throw x', 'x += cb()', 'x += cb.value'):
            report = self.graph("function f(cb){let x=0;for(let i=0;i<5;++i){" +
                                body + "}return x;}").report()
            region, = report["regions"]
            self.assertIn("blocker", region)
            self.assertEqual(region["bytes"], 0)
        report = self.graph("function* f(){for(let i=0;i<5;++i)yield i;}").report()
        self.assertEqual(report["regions"][0]["blocker"], "suspension")
        self.assertIn("suspend", report["blockers"])
        report = self.graph("let keep;function set(x){keep=x;return keep;}", "embedded").report()
        self.assertIn("host_escape", report["blockers"])
        self.assertIsNone(report["allocation_bound"])


if __name__ == "__main__":
    unittest.main()
