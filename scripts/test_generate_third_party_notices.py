#!/usr/bin/env python3
"""Unit tests for scripts/generate-third-party-notices.py."""

from __future__ import annotations

import importlib.util
from pathlib import Path
import tempfile
import unittest

SCRIPT_PATH = Path(__file__).resolve().parent / "generate-third-party-notices.py"
SPEC = importlib.util.spec_from_file_location("generate_third_party_notices", SCRIPT_PATH)
assert SPEC is not None and SPEC.loader is not None
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


class GenerateThirdPartyNoticesTests(unittest.TestCase):
    def test_assert_no_local_paths_rejects_leaks(self) -> None:
        MOD.assert_no_local_paths("clean text with `vendor/wasmtime-47.0.0`", MOD.ROOT)
        with self.assertRaises(RuntimeError):
            MOD.assert_no_local_paths(f"leaked {MOD.ROOT}/vendor/foo", MOD.ROOT)
        with self.assertRaises(RuntimeError):
            MOD.assert_no_local_paths("leaked /home/alice/.cargo/registry/src/foo", MOD.ROOT)
        with self.assertRaises(RuntimeError):
            MOD.assert_no_local_paths("leaked /Users/alice/.cargo/registry/src/foo", MOD.ROOT)

    def test_missing_registry_dir_fails_loudly_without_local_paths(self) -> None:
        fake_meta = {
            "workspace_members": ["scriptw-cli 0.1.0"],
            "packages": [
                {
                    "id": "scriptw-cli 0.1.0",
                    "name": "scriptw-cli",
                    "version": "0.1.0",
                    "license": "MIT",
                    "source": None,
                    "manifest_path": str(MOD.ROOT / "crates/scriptw-cli/Cargo.toml"),
                },
                {
                    "id": "example-crate 1.2.3",
                    "name": "example-crate",
                    "version": "1.2.3",
                    "license": "MIT OR Apache-2.0",
                    "repository": "https://example.invalid/example-crate",
                    "source": "registry+https://github.com/rust-lang/crates.io-index",
                    "manifest_path": "/nonexistent-cargo-home/registry/src/example-crate-1.2.3/Cargo.toml",
                },
            ],
        }
        with self.assertRaises(RuntimeError) as ctx:
            MOD.render_notices(fake_meta, MOD.ROOT)
        message = str(ctx.exception)
        self.assertIn("example-crate 1.2.3", message)
        self.assertIn("cargo fetch --locked", message)
        self.assertNotIn("/nonexistent-cargo-home", message)
        self.assertNotIn(str(MOD.ROOT), message)

    def test_subcrates_without_license_files_resolve_canonical_spdx_texts(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            cases = [
                ("sub-mit-apache", "1.0.0", "MIT/Apache-2.0", ["MIT", "Apache-2.0"]),
                (
                    "sub-llvm",
                    "2.0.0",
                    "Apache-2.0 WITH LLVM-exception",
                    ["Apache-2.0 WITH LLVM-exception"],
                ),
                (
                    "sub-unlicense",
                    "3.0.0",
                    "Unlicense OR MIT",
                    ["Unlicense", "MIT"],
                ),
                (
                    "sub-triple",
                    "4.0.0",
                    "MIT OR Apache-2.0 OR LGPL-2.1-or-later",
                    ["MIT", "Apache-2.0"],
                ),
            ]
            packages = [
                {
                    "id": "scriptw-cli 0.1.0",
                    "name": "scriptw-cli",
                    "version": "0.1.0",
                    "license": "MIT",
                    "source": None,
                    "manifest_path": str(MOD.ROOT / "crates/scriptw-cli/Cargo.toml"),
                }
            ]
            for name, version, spdx, _expected in cases:
                crate_dir = tmp_path / f"{name}-{version}"
                crate_dir.mkdir()
                (crate_dir / "Cargo.toml").write_text(
                    f'[package]\nname = "{name}"\nversion = "{version}"\nlicense = "{spdx}"\n',
                    encoding="utf-8",
                )
                packages.append(
                    {
                        "id": f"{name} {version}",
                        "name": name,
                        "version": version,
                        "license": spdx,
                        "repository": f"https://example.invalid/{name}",
                        "source": "registry+https://github.com/rust-lang/crates.io-index",
                        "manifest_path": str(crate_dir / "Cargo.toml"),
                    }
                )
            rendered = MOD.render_notices(
                {"workspace_members": ["scriptw-cli 0.1.0"], "packages": packages},
                MOD.ROOT,
            )
            self.assertNotIn(tmp, rendered)
            self.assertNotIn("inherits the canonical SPDX license text", rendered)
            for name, version, _spdx, expected_ids in cases:
                for spdx_id in expected_ids:
                    self.assertIn(f"{name} {version} (declared `{spdx_id}`)", rendered)
            self.assertIn("Jason Evans", rendered)
            self.assertIn("Alex Crichton", rendered)
            self.assertIn("Ulf Adams", rendered)
            self.assertIn("UNICODE LICENSE V3", rendered)
            self.assertIn("LLVM Exceptions to the Apache 2.0 License", rendered)

    def test_unresolvable_spdx_expression_without_license_file_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            crate_dir = Path(tmp) / "mystery-0.1.0"
            crate_dir.mkdir()
            (crate_dir / "Cargo.toml").write_text(
                '[package]\nname = "mystery"\nversion = "0.1.0"\nlicense = "Proprietary-99.0"\n',
                encoding="utf-8",
            )
            fake_meta = {
                "workspace_members": [],
                "packages": [
                    {
                        "id": "mystery 0.1.0",
                        "name": "mystery",
                        "version": "0.1.0",
                        "license": "Proprietary-99.0",
                        "source": "registry+https://github.com/rust-lang/crates.io-index",
                        "manifest_path": str(crate_dir / "Cargo.toml"),
                    }
                ],
            }
            with self.assertRaises(RuntimeError) as ctx:
                MOD.render_notices(fake_meta, MOD.ROOT)
            self.assertIn("mystery 0.1.0", str(ctx.exception))
            self.assertIn("Proprietary-99.0", str(ctx.exception))

    def test_every_workspace_third_party_crate_is_attributed_in_notices(self) -> None:
        meta = MOD.run_cargo_metadata(MOD.ROOT)
        packages = MOD.collect_packages(meta, MOD.ROOT)
        rendered = MOD.render_notices(meta, MOD.ROOT)
        self.assertNotIn("were not present on disk", rendered)
        self.assertNotIn("inherit the canonical SPDX license text", rendered)
        section = rendered.split("## Deduplicated crate and vendored license texts", 1)[1]
        for pkg in packages:
            token = f"{pkg['name']} {pkg['version']} ("
            self.assertIn(
                token,
                section,
                f"missing embedded license attribution for {pkg['name']} {pkg['version']}",
            )

    def test_write_and_check_roundtrip(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "THIRD-PARTY-NOTICES.md"
            self.assertEqual(MOD.main(["--write", "--output", str(out)]), 0)
            self.assertEqual(MOD.main(["--check", "--output", str(out)]), 0)
            # Mutating the output must cause --check to fail.
            out.write_text(out.read_text(encoding="utf-8") + "\ndrift\n", encoding="utf-8")
            self.assertEqual(MOD.main(["--check", "--output", str(out)]), 1)


if __name__ == "__main__":
    unittest.main()
