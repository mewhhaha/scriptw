"""Exercise fixture selection and failure reporting without building the compiler."""
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

import run_tests as suite


class FixtureRunnerTest(unittest.TestCase):
    def invoke(self, *args):
        output = StringIO()
        with redirect_stdout(output), redirect_stderr(output):
            try:
                status = suite.main(list(args))
            except SystemExit as exc:
                status = exc.code
        return status, output.getvalue()

    def test_list_and_bad_selections_do_not_need_tools(self):
        with patch.object(suite, "COMPILER", Path(__file__) / "missing"):
            status, output = self.invoke("--list")
            self.assertEqual(status, 0)
            self.assertEqual(output.splitlines().count("uncaught_exit_status"), 1)
            self.assertIn("hello_minimal_wasi", output.splitlines())
            self.assertEqual(self.invoke("hello_minimal_wasi", "typo")[0], 2)
            self.assertEqual(self.invoke("--jobs", "0")[0], 2)

    def test_selected_checks_keep_both_hosts_and_fail_on_a_mismatch(self):
        with patch.object(suite, "SCRIPTW", Path(__file__)), patch.object(suite, "COMPILER", Path(__file__)), \
                patch.object(suite, "run_node_oracle", return_value=(0, "ok", "")), \
                patch.object(suite, "run_scriptw", side_effect=[(0, "ok", ""), (0, "wrong", "")]) as run:
            status, output = self.invoke("hello_minimal_wasi")
        self.assertEqual([call.args[-1] for call in run.call_args_list], ["wtime-aot", "node"])
        self.assertEqual(status, 1)
        self.assertIn("node:wasi", output)
        self.assertIn("0 passed, 1 failed", output)

    def test_early_error_requires_a_real_syntax_diagnostic(self):
        for code, error, expected in [(1, "SyntaxError (1:1): invalid", True),
                                      (1, "InternalError", False), (0, "SyntaxError (1:1)", False)]:
            with patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], code, "", error)):
                self.assertEqual(suite.early_error("const x", False)[0], expected)

    def test_timeout_keeps_order_and_later_checks_run(self):
        def timeout():
            raise subprocess.TimeoutExpired(["scriptw", "run", "--runner", "node"], 20)

        checks = [suite.Check("first", timeout), suite.Check("later", lambda: (True, ""))]
        with patch.object(suite, "SCRIPTW", Path(__file__)), patch.object(suite, "COMPILER", Path(__file__)), \
                patch.object(suite, "suites", return_value=[("test", checks)]):
            status, output = self.invoke("--jobs", "2", "later", "first", "later")
        self.assertEqual(status, 1)
        self.assertIn("[FAIL] first\nscriptw run --runner node timed out after 20s", output)
        self.assertLess(output.index("[FAIL] first"), output.index("[PASS] later"))
        self.assertIn("1 passed, 1 failed", output)


if __name__ == "__main__":
    unittest.main()
