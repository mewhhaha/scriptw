"""Execute outlined paths that the storefront never takes, including exception edges."""

import tempfile
import unittest
from pathlib import Path

from outline_cold_arms import extract
from profile_cold_arms import arms, assemble, functions
from test_react import run


class ColdArms(unittest.TestCase):
    def test_control_and_locals(self):
        module = """(module
          (tag (param i64))
          (func (param i32) (result i64) (local i64)
            block (result i64)
              try_table (catch 0 0)
                local.get 0
                if (result i64)
                  i64.const 23 local.set 1
                  local.get 0 i32.const 2 i32.eq
                  if
                    i64.const 100 throw 0
                  end
                  i64.const 5
                else
                  i64.const 11 local.set 1
                  i64.const 6
                end
                local.get 1 i64.add return
              end
              unreachable
            end
            local.get 1 i64.add)
          (func (export "then") (result i64) i32.const 1 call 0)
          (func (export "else") (result i64) i32.const 0 call 0)
          (func (export "caught") (result i64) i32.const 2 call 0)
          (func (export "exit") (result i32) (local i32)
            block
              i32.const 1
              if
                i32.const 41 local.set 0 br 1
              end
              unreachable
            end
            local.get 0))
        """
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "check.wasm"
            assemble(path, module, [])
            expected = run("wasm-interp", path, "--run-all-exports")
            self.assertIn(b"caught() => i64:123", expected)
            wat = run("wasm2wat", path).decode()
            helpers = []
            for fid, body in functions(wat, [0, 4]).items():
                lines = body.splitlines()
                for start, end in reversed(list(arms(lines))):
                    if fid == 0 and "(result" not in lines[start] and lines[start].strip() != "else":
                        continue
                    helper, caller = extract(lines, start, end, f"test{len(helpers)}")
                    helpers.append(helper)
                    lines[start + 1 : end] = [caller]
                wat = wat.replace(body, "\n".join(lines))
            self.assertEqual(len(helpers), 3)
            assemble(path, wat, helpers)
            self.assertEqual(run("wasm-interp", path, "--run-all-exports"), expected)


if __name__ == "__main__":
    unittest.main()
