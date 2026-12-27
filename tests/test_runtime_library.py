"""Integration checks for opt-in runtime linking with WABT."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
from link_runtime import build
from scriptw_embed import Program

CLI = ROOT / "build/bin/scriptw"
HOST = """
const {WASI}=require('node:wasi'), w=new WASI({version:'preview1',returnOnExit:true});
const mod=new WebAssembly.Module(require('fs').readFileSync(process.argv[1]));
const i=new WebAssembly.Instance(mod,w.getImportObject());
process.exitCode=w.start(i);
"""


@unittest.skipUnless(shutil.which("wasm-objdump") and shutil.which("wasm-validate"), "WABT required")
class LibraryTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)

    def test_orders_and_callbacks(self):
        programs = [
            'print("hello");',
            'print(JSON.stringify({x:"a,b".split(",")}));',
            'try { JSON.parse("{"); } catch(e) { print(e.name); }',
            'print("\u00c9\u01d5".normalize("NFD").length, "stra\u00dfe".toUpperCase());',
            'const f=Reflect.get(JSON,"stringify");print(f([1,2],(k,v)=>k==="1"?4:v));',
        ]
        for i, src in enumerate(programs):
            (self.work / f"{i}.js").write_text(src)

        def compile_one(i, folder):
            path = self.work / f"{folder}-{i}.wasm"
            report = build(CLI, self.work / f"{i}.js", "wasi", path, self.work / folder)
            return path.read_bytes(), report

        serial = [compile_one(i, "serial") for i in range(len(programs))]
        with ThreadPoolExecutor(2) as pool:
            jobs = {i: pool.submit(compile_one, i, "parallel") for i in reversed(range(len(programs)))}
            for i, (binary, report) in enumerate(serial):
                self.assertEqual(binary, jobs[i].result()[0])
                expected = subprocess.check_output(["node", "-e", "globalThis.print=console.log;" + programs[i]])
                self.assertEqual(expected, subprocess.check_output(
                    ["node", "--no-warnings", "-e", HOST, self.work / f"serial-{i}.wasm"]))
                if i == 0:
                    self.assertTrue(report["minimal"])
                    self.assertLess(len(binary), 512)
                else:
                    self.assertLess(report["bytes"], report["before"])
        again, stats = compile_one(1, "serial")
        self.assertEqual(again, serial[1][0])
        self.assertGreater(stats["hits"], 0)
        self.assertEqual(stats["misses"], 0)
        self.assertTrue(stats["plan_hit"])
        for plan in (self.work / "serial").glob("*/*.plan"):
            plan.write_bytes(b"partial")
        with self.assertRaisesRegex(ValueError, "invalid relocation plan"):
            compile_one(1, "serial")

    def test_independent_mutable_instances(self):
        js = self.work / "counter.js"
        js.write_text('let n=0;function count(s){return JSON.stringify([++n,s.split(",")[0]]);}')
        wasm = self.work / "counter.wasm"
        lib = self.work / "counter.so"
        build(CLI, js, "embedded", wasm, self.work / "library")
        tools = dict(line.split("=", 1) for line in (ROOT / "build/toolchain.env").read_text().splitlines())
        subprocess.run([tools["WTIME_AOT_BIN"], wasm, "--backend", tools["AOT_BACKEND"],
                        "--cdylib", "-o", lib], check=True)
        program = Program(lib)
        with program.instantiate() as first, program.instantiate() as second:
            self.assertEqual(first.call("count", "a,b"), '[1,"a"]')
            self.assertEqual(first.call("count", "c,d"), '[2,"c"]')
            self.assertEqual(second.call("count", "e,f"), '[1,"e"]')


if __name__ == "__main__":
    unittest.main()
