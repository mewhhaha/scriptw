"""Cross-check compiler region claims against WABT and independent entry counters."""
from pathlib import Path
import shutil
import sys
import tempfile
import unittest

from bench_peers import counters, ROOT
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
            cost = counters(self.output, "node", b"done\n", 0)
            costs.append(cost["allocations"])
            self.assertEqual(cost["collections"], 0)
        self.assertEqual(costs[0], costs[1])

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
