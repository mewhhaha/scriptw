"""Compare the installed launcher and shell CLI on real files."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import os
import shutil
import stat
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCRIPTW = ROOT / "build/bin/scriptw"
SHELL = ROOT / "scripts/scriptw"


class CliTest(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory(prefix="scriptw cli ")
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.src = self.root / "source"
        self.src.mkdir()
        (self.src / "helper.mjs").write_text("export const n = 42;")
        self.entry = self.src / "app file.mjs"
        self.entry.write_text("import {n} from './helper.mjs'; print(n);")
        self.cli = self.root / "launcher"
        self.cli.symlink_to(SCRIPTW)

    def invoke(self, *args, cli=None, quiet=False):
        return subprocess.run([cli or self.cli, *args], cwd=self.root, timeout=30,
                              capture_output=True, env=dict(os.environ, SCRIPTW_QUIET=str(int(quiet))))

    def test_literal_keys_and_direct_constructors(self):
        src = self.src / "probe.js"
        out = self.src / "probe.wasm"

        def build(expression):
            src.write_text(f"print({expression});")
            result = self.invoke("build", "wasi", "-o", out, src)
            self.assertEqual(result.returncode, 0, result.stderr)
            return out.read_bytes()

        self.assertEqual(build('[1]["length"]'), build("[1].length"))
        self.assertEqual(build('"abc"["sli"+"ce"](1)'), build('"abc".slice(1)'))
        for expression, marker in [
            ('[1]["length"]', b"length"),
            ('"abc"["sli"+"ce"](1)', b"slice"),
            ('new Error("ok").message', b"Error"),
            ('new WeakMap().has({})', b"WeakMap"),
            ('new Uint8Array(4).length', b"Uint8Array"),
        ]:
            with self.subTest(expression=expression):
                wasm = build(expression)
                self.assertIn(marker, wasm)
                self.assertNotIn(b"DateTimeFormat", wasm)
                self.assertLess(len(wasm), 250000)
                expected = subprocess.check_output(["node", "-e", "globalThis.print=console.log;" + src.read_text()])
                for runner in ("wtime-aot", "node"):
                    result = self.invoke("run", "--runner", runner, src)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(result.stdout, expected)

        for expression in ['(x => x)(Error).name', 'globalThis[globalThis.key]',
                           '({})[Math.random() ? "x" : "y"]']:
            with self.subTest(expression=expression):
                marker = b"DateTimeFormat" if "Math.random" not in expression else b"normalize"
                self.assertIn(marker, build(expression))

    def test_preload_order_identity_and_scope(self):
        host = self.root / "host modules"
        host.mkdir()
        (host / "helper.mjs").write_text("export const n = 7;")
        first = host / "first module.mjs"
        first.write_text("import {n} from './helper.mjs'; globalThis.events ??= []; events.push(n);")
        second = self.src / "second.mjs"
        second.write_text("events.push(2);")
        (self.src / "dep.mjs").write_text("events.push(3);")
        self.entry.write_text("""import './second.mjs'; import './dep.mjs';
            import {n} from './helper.mjs'; print(events.join(), n, typeof absent);""")
        args = ("--preload", first, "--preload", second, "--preload", first, self.entry)
        for runner in ("node", "wtime-aot"):
            result = self.invoke("run", "--runner", runner, *args)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout, b"7,2,3 42 undefined\n")
        second.write_text("throw new Error('stop before entry')")
        result = self.invoke("run", *args)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b"stop before entry", result.stderr)
        self.assertEqual(result.stdout, b"")

    def test_module_paths_and_diagnostics(self):
        alias = self.root / "alias.mjs"
        alias.symlink_to(self.entry)
        target = self.root / "link.wasm"
        target.symlink_to(self.root / "actual.wasm")
        for path in (self.src / "out.wasm", self.root / "out.wasm", target):
            args = ("build", "wasi", alias.name, "-o", path)
            ref = self.invoke(*args, cli=SHELL)
            self.assertEqual(ref.returncode, 0, ref.stderr)
            expected = path.read_bytes()
            path.write_bytes(b"old")
            result = self.invoke(*args)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stderr, ref.stderr)
            self.assertEqual(path.read_bytes(), expected)
        self.assertTrue(target.is_symlink())
        result = self.invoke("build", "wasm", self.entry, quiet=True)
        self.assertEqual(result.stderr, b"")
        self.assertEqual(self.entry.with_suffix(".wasm").read_bytes(), expected)

    def test_staged_output_keeps_source_scope_and_existing_files(self):
        (self.root / "other.mjs").write_text("export const n = 1;")
        self.entry.write_text("import {n} from '../other.mjs'; print(n);")
        for path in (self.root / "out.wasm", self.src / "out.wasm"):
            path.write_bytes(b"keep")
            result = self.invoke("build", "wasi", self.entry, "-o", path)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(path.read_bytes(), b"keep")

    def test_precompile_cache(self):
        cache = self.root / "shared cache"
        source = self.src / "edit.js"
        direct = self.root / "direct"
        dest = self.root / "cached"
        src = "function f(x) { return x * 2; } print(f(21));"
        source.write_text(src)
        options = ("precompile", "--cache", cache)

        def compile_with(cli, *args, output=dest):
            result = self.invoke(*options, *args, source, "-o", output, cli=cli)
            self.assertEqual(result.returncode, 0, result.stderr)
            return output.read_bytes()

        for flags in ((), ("--baseline",)):
            result = self.invoke("precompile", *flags, source, "-o", direct)
            self.assertEqual(result.returncode, 0, result.stderr)
            expected = direct.read_bytes()
            self.assertEqual(compile_with(self.cli, *flags), expected)
            dest.write_bytes(b"replaced")
            self.assertEqual(compile_with(SHELL, *flags), expected)
        self.assertTrue(any(cache.iterdir()))

        source.write_text(src.replace("* 2", "* 3"))
        outputs = [self.root / f"worker-{i}" for i in range(3)]
        with ThreadPoolExecutor(max_workers=3) as pool:
            binaries = list(pool.map(lambda p: compile_with(self.cli, output=p), outputs))
        self.assertTrue(all(b == binaries[0] for b in binaries))
        self.assertEqual(self.invoke("precompile", source, "-o", direct).returncode, 0)
        self.assertEqual(binaries[0], direct.read_bytes())

        # Changing the output target must not reuse a standalone command.
        self.assertEqual(self.invoke("precompile", "--embedded", self.entry, "-o", direct).returncode, 0)
        result = self.invoke(*options, "--embedded", self.entry, "-o", dest)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(dest.read_bytes(), direct.read_bytes())

        source.write_text("let = ;")
        self.assertNotEqual(self.invoke(*options, source, "-o", dest).returncode, 0)
        self.assertEqual(dest.read_bytes(), direct.read_bytes())
        source.write_text(src)
        self.assertNotEqual(self.invoke("precompile", "--cache", direct, source, "-o", dest).returncode, 0)
        self.assertEqual(dest.read_bytes(), direct.read_bytes())
        shutil.rmtree(cache)
        for out in outputs:
            self.assertEqual(subprocess.check_output([out], timeout=30), b"63\n")

    def test_precompile_permissions_and_failure(self):
        out = self.root / "my command"
        out.write_bytes(b"old")
        out.chmod(0o600)
        args = ("precompile", "--baseline", self.entry, "-o", out)
        result = self.invoke(*args)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(stat.S_IMODE(out.stat().st_mode), 0o755)
        self.assertEqual(subprocess.check_output([out]), b"42\n")
        expected = out.read_bytes()
        self.entry.write_text("const = ;")
        self.assertNotEqual(self.invoke(*args).returncode, 0)
        self.assertEqual(out.read_bytes(), expected)


if __name__ == "__main__":
    unittest.main()
