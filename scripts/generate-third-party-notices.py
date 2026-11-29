#!/usr/bin/env python3
"""Deterministically generate and check THIRD-PARTY-NOTICES.md.

Enumerates every third-party Rust crate in the workspace lock graph via
`cargo metadata --locked --format-version 1`, collects and deduplicates full
license and notice texts from `vendor/*`, resolved Cargo crate sources,
embedded Intl/algorithm notices, and the optional jemalloc allocator, and
emits a reproducible Markdown notice file free of local host paths.
"""

from __future__ import annotations

import argparse
import difflib
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

try:
    import tomllib
except ModuleNotFoundError:  # pragma: no cover - Python 3.11+ provides tomllib
    tomllib = None

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_OUTPUT = ROOT / "THIRD-PARTY-NOTICES.md"

LICENSE_FILE_PREFIXES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")
EXCLUDED_EXTENSIONS = (".RS", ".TOML", ".JSON", ".LOCK", ".SH", ".PY", ".MD5", ".SHA256")

# Preserved verbatim from tikv-jemalloc-sys 0.7.1's `jemalloc/COPYING`.
JEMALLOC_COPYING = """\
Unless otherwise specified, files in the jemalloc source distribution are
subject to the following license:
--------------------------------------------------------------------------------
Copyright (C) 2002-present Jason Evans <jasone@canonware.com>.
All rights reserved.
Copyright (C) 2007-2012 Mozilla Foundation.  All rights reserved.
Copyright (C) 2009-present Facebook, Inc.  All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:
1. Redistributions of source code must retain the above copyright notice(s),
   this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice(s),
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDER(S) ``AS IS'' AND ANY EXPRESS
OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED.  IN NO
EVENT SHALL THE COPYRIGHT HOLDER(S) BE LIABLE FOR ANY DIRECT, INDIRECT,
INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE
OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF
ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
--------------------------------------------------------------------------------"""

# Preserved verbatim from tikv-jemallocator 0.7.0 and tikv-jemalloc-sys 0.7.1 `LICENSE-MIT`.
TIKV_JEMALLOC_MIT = """\
Copyright (c) 2014 Alex Crichton

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE."""

# Canonical copyright-free MIT permission text (matches the generic `LICENSE-MIT`
# shipped by 46 crates in the workspace lock graph, avoiding attributing another
# crate's copyright holder to packages published without a top-level LICENSE file).
CANONICAL_MIT = """\
Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE."""

LOCAL_PATH_PATTERNS = (
    re.compile(r"(?<![A-Za-z0-9._-])/(?:home|Users|root)/[^\s)`\"']+"),
    re.compile(r"(?<![A-Za-z0-9._-])[A-Za-z]:\\[^\s)`\"']+"),
)


def normalize_text(raw: str) -> str:
    """Normalize line endings and trim trailing per-line spaces."""
    text = raw.replace("\r\n", "\n").replace("\r", "\n")
    lines = [line.rstrip() for line in text.split("\n")]
    while lines and not lines[0]:
        lines.pop(0)
    while lines and not lines[-1]:
        lines.pop()
    return "\n".join(lines)


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def is_license_filename(name: str) -> bool:
    upper = name.upper()
    if upper.endswith(EXCLUDED_EXTENSIONS):
        return False
    return any(upper.startswith(prefix) for prefix in LICENSE_FILE_PREFIXES)


def read_text_file(path: Path) -> str:
    return normalize_text(path.read_bytes().decode("utf-8", errors="replace"))


def fenced_text_block(text: str) -> str:
    """Wrap `text` in a Markdown text code fence safe against backticks."""
    longest_run = 0
    for match in re.finditer(r"`+", text):
        longest_run = max(longest_run, len(match.group(0)))
    fence = "`" * max(3, longest_run + 1)
    return f"{fence}text\n{text}\n{fence}"


def escape_table_cell(value: str) -> str:
    return value.replace("|", "\\|").replace("\n", " ").strip()


def run_cargo_metadata(root: Path) -> dict:
    output = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1"],
        cwd=root,
    )
    return json.loads(output.decode("utf-8"))


def load_jemalloc_lock_versions(root: Path) -> tuple[str, str]:
    """Read locked versions of tikv-jemallocator and tikv-jemalloc-sys from Cargo.lock."""
    lock_path = root / "Cargo.lock"
    raw = lock_path.read_bytes()
    packages: dict[str, list[str]] = {}
    if tomllib is not None:
        lock = tomllib.loads(raw.decode("utf-8"))
        for pkg in lock.get("package", []):
            name = pkg.get("name")
            version = pkg.get("version")
            if name in ("tikv-jemallocator", "tikv-jemalloc-sys") and isinstance(version, str):
                packages.setdefault(name, []).append(version)
    else:  # pragma: no cover
        text = raw.decode("utf-8")
        for match in re.finditer(
            r'\[\[package\]\]\s+name = "(tikv-jemallocator|tikv-jemalloc-sys)"\s+version = "([^"]+)"',
            text,
        ):
            packages.setdefault(match.group(1), []).append(match.group(2))
    allocator_versions = sorted(set(packages.get("tikv-jemallocator", [])))
    sys_versions = sorted(set(packages.get("tikv-jemalloc-sys", [])))
    allocator = allocator_versions[0] if allocator_versions else "0.7.0"
    sys_ver = sys_versions[0] if sys_versions else "0.7.1"
    return allocator, sys_ver


def extract_comment_notice(
    path: Path,
    start_marker: str,
    end_marker: str,
) -> str:
    """Extract a contiguous `//` comment notice block between markers."""
    lines = path.read_text(encoding="utf-8").splitlines()
    collecting = False
    collected: list[str] = []
    for line in lines:
        stripped = line.lstrip()
        if not stripped.startswith("//"):
            if collecting:
                break
            continue
        body = stripped[2:]
        if body.startswith(" "):
            body = body[1:]
        if not collecting:
            if start_marker in body:
                collecting = True
                collected.append(body.rstrip())
        else:
            collected.append(body.rstrip())
            if end_marker in body:
                break
    if not collected or end_marker not in collected[-1]:
        raise RuntimeError(
            f"failed to extract notice block ({start_marker!r}..{end_marker!r}) from {path.relative_to(ROOT).as_posix()}"
        )
    return normalize_text("\n".join(collected))


def classify_notice_heading(text: str, labels: list[str]) -> str:
    first_lines = "\n".join(text.splitlines()[:8]).lower()
    if "apache license" in first_lines and "llvm exception" in text.lower():
        return "Apache-2.0 WITH LLVM-exception"
    if "apache license" in first_lines and "version 2.0" in first_lines:
        return "Apache-2.0"
    if "unicode license v3" in first_lines or "unicode, inc" in first_lines:
        return "Unicode-3.0"
    if "boost software license" in first_lines:
        return "BSL-1.0"
    if "cc0 1.0 universal" in first_lines or "creative commons legal code" in first_lines:
        return "CC0-1.0"
    if "unlicense" in first_lines or "released into the public domain" in first_lines:
        return "Unlicense / Public Domain"
    if "mit no attribution" in first_lines:
        return "MIT-0"
    if "zlib" in first_lines or "provided 'as-is'" in first_lines:
        return "Zlib"
    if "redistribution and use in source and binary forms" in text.lower():
        if "neither the name of" in text.lower():
            return "BSD-3-Clause"
        return "BSD-2-Clause"
    if "permission is hereby granted, free of charge" in text.lower():
        return "MIT"
    if any("COPYING" in label or "LICENSE" in label for label in labels):
        return "Dual-license / Pointer Notice"
    return "Third-party Notice"


def collect_packages(meta: dict, root: Path) -> list[dict]:
    workspace_ids = set(meta.get("workspace_members", []))
    root_resolved = root.resolve()
    packages = []
    for pkg in meta.get("packages", []):
        if pkg["id"] in workspace_ids:
            continue
        name = pkg["name"]
        version = pkg["version"]
        license_expr = pkg.get("license") or pkg.get("license_file") or "UNKNOWN"
        manifest_path = Path(pkg["manifest_path"])
        pkg_dir = manifest_path.parent
        source_field = pkg.get("source")
        vendored_rel: str | None = None
        if source_field is None:
            rel = pkg_dir.resolve().relative_to(root_resolved).as_posix()
            vendored_rel = rel
            source_display = f"`{rel}`"
        else:
            url = pkg.get("repository") or pkg.get("homepage") or f"https://crates.io/crates/{name}/{version}"
            source_display = url.strip()
        packages.append(
            {
                "id": pkg["id"],
                "name": name,
                "version": version,
                "license": license_expr.strip(),
                "source_display": source_display,
                "vendored_rel": vendored_rel,
                "pkg_dir": pkg_dir,
            }
        )
    packages.sort(key=lambda p: (p["name"], p["version"], p["id"]))
    return packages


def load_canonical_spdx_texts(root: Path) -> dict[str, str]:
    """Build canonical SPDX license texts from checked-in repository license files."""
    sources: dict[str, Path] = {
        "Apache-2.0 WITH LLVM-exception": root / "vendor" / "wasmtime-47.0.0" / "LICENSE",
        "Apache-2.0": root / "vendor" / "temporal_rs-0.1.0" / "LICENSE-Apache",
        "Unicode-3.0": root / "vendor" / "icu_calendar-2.0.6" / "LICENSE",
        "Unlicense": (
            root
            / "crates"
            / "scriptw-intl"
            / "data"
            / "iana-tzdb-2026a"
            / "jiff-license"
            / "UNLICENSE"
        ),
    }
    canonical: dict[str, str] = {"MIT": normalize_text(CANONICAL_MIT)}
    for spdx_id, path in sources.items():
        if not path.is_file():
            raise RuntimeError(
                f"canonical SPDX source file for `{spdx_id}` is missing: {path.relative_to(root).as_posix()}"
            )
        text = read_text_file(path)
        if not text:
            raise RuntimeError(
                f"canonical SPDX source file for `{spdx_id}` is empty: {path.relative_to(root).as_posix()}"
            )
        canonical[spdx_id] = text
    return canonical


def strip_outer_parens(expr: str) -> str:
    value = expr.strip()
    while value.startswith("(") and value.endswith(")"):
        depth = 0
        balanced = True
        for idx, ch in enumerate(value):
            if ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
                if depth == 0 and idx != len(value) - 1:
                    balanced = False
                    break
        if balanced and depth == 0:
            value = value[1:-1].strip()
        else:
            break
    return value


def resolve_spdx_license_texts(
    license_expr: str,
    canonical: dict[str, str],
    pkg_label: str,
) -> list[tuple[str, str]]:
    """Resolve an SPDX expression to canonical license text(s) for packages without LICENSE* files.

    For disjunctive (`OR` / legacy `/`) expressions, every fully-resolvable branch
    is collected (e.g. `MIT OR Apache-2.0 OR LGPL-2.1-or-later` resolves `MIT` and
    `Apache-2.0`). For conjunctive (`AND`) branches, every term in the branch must
    resolve. Raises RuntimeError if no branch resolves.
    """
    normalized = strip_outer_parens(license_expr)
    # Normalize legacy Cargo `/` disjunctive separator (e.g. `MIT/Apache-2.0`).
    normalized = re.sub(r"\s*/\s*", " OR ", normalized)
    branches = re.split(r"\s+OR\s+", normalized)
    resolved: list[tuple[str, str]] = []
    seen_ids: set[str] = set()
    for branch in branches:
        branch_clean = strip_outer_parens(branch)
        terms = [strip_outer_parens(t) for t in re.split(r"\s+AND\s+", branch_clean) if t.strip()]
        if not terms:
            continue
        if all(term in canonical for term in terms):
            for term in terms:
                if term not in seen_ids:
                    seen_ids.add(term)
                    resolved.append((term, canonical[term]))
    if not resolved:
        raise RuntimeError(
            f"package {pkg_label} has no top-level license file and its declared license "
            f"expression {license_expr!r} could not be resolved to canonical SPDX text"
        )
    return resolved


def read_cargo_manifest_license(crate_dir: Path) -> str | None:
    manifest = crate_dir / "Cargo.toml"
    if not manifest.is_file():
        return None
    raw = manifest.read_text(encoding="utf-8", errors="replace")
    if tomllib is not None:
        try:
            data = tomllib.loads(raw)
        except Exception:
            data = {}
        pkg = data.get("package", {})
        if isinstance(pkg, dict):
            lic = pkg.get("license")
            if isinstance(lic, str) and lic.strip():
                return lic.strip()
    match = re.search(r'(?m)^\s*license\s*=\s*"([^"]+)"', raw)
    return match.group(1).strip() if match else None


def collect_crate_and_vendor_notices(
    packages: list[dict],
    root: Path,
) -> list[tuple[str, str, list[str]]]:
    """Collect deduplicated license texts from resolved crates and `vendor/*`.

    Every third-party package must have its source directory present on disk;
    missing directories fail loudly rather than emitting a non-deterministic note.
    Packages published without a top-level `LICENSE*` file are resolved via their
    declared SPDX expression to canonical license text(s) from the workspace.

    Returns `groups` where each group is `(sha256, normalized_text, sorted_attributions)`.
    """
    canonical_spdx = load_canonical_spdx_texts(root)
    by_hash: dict[str, tuple[str, set[str]]] = {}
    covered_vendor_dirs: set[str] = set()
    missing_dirs: list[str] = []

    def record_notice(text: str, label: str) -> None:
        digest = sha256_text(text)
        if digest not in by_hash:
            by_hash[digest] = (text, {label})
        else:
            by_hash[digest][1].add(label)

    for pkg in packages:
        pkg_dir: Path = pkg["pkg_dir"]
        vendored_rel: str | None = pkg["vendored_rel"]
        if vendored_rel is not None:
            covered_vendor_dirs.add(vendored_rel)
        if not pkg_dir.is_dir():
            missing_dirs.append(f"{pkg['name']} {pkg['version']}")
            continue
        found_files = 0
        for entry in sorted(pkg_dir.iterdir(), key=lambda p: p.name):
            if not entry.is_file() or not is_license_filename(entry.name):
                continue
            text = read_text_file(entry)
            if not text:
                continue
            found_files += 1
            if vendored_rel is not None:
                label = f"{pkg['name']} {pkg['version']} (`{vendored_rel}/{entry.name}`)"
            else:
                label = f"{pkg['name']} {pkg['version']} ({entry.name})"
            record_notice(text, label)
        if found_files == 0:
            pkg_label = f"{pkg['name']} {pkg['version']}"
            for spdx_id, text in resolve_spdx_license_texts(
                pkg["license"], canonical_spdx, pkg_label
            ):
                if vendored_rel is not None:
                    label = f"{pkg_label} (`{vendored_rel}`, declared `{spdx_id}`)"
                else:
                    label = f"{pkg_label} (declared `{spdx_id}`)"
                record_notice(text, label)

    if missing_dirs:
        missing_sorted = sorted(missing_dirs)
        sample = ", ".join(missing_sorted[:10])
        suffix = f", ... (+{len(missing_sorted) - 10} more)" if len(missing_sorted) > 10 else ""
        noun = "directory is" if len(missing_sorted) == 1 else "directories are"
        raise RuntimeError(
            f"{len(missing_sorted)} resolved crate source {noun} missing on disk "
            f"({sample}{suffix}); run `cargo fetch --locked` so all locked crate "
            "sources are present before generating or checking THIRD-PARTY-NOTICES.md"
        )

    # Also capture any vendored crate directories outside the default feature graph
    # (e.g., optional/dev vendored crates under `vendor/*`).
    vendor_root = root / "vendor"
    if vendor_root.is_dir():
        for vdir in sorted(vendor_root.iterdir(), key=lambda p: p.name):
            if not vdir.is_dir():
                continue
            rel_dir = f"vendor/{vdir.name}"
            if rel_dir in covered_vendor_dirs:
                continue
            found_files = 0
            for entry in sorted(vdir.iterdir(), key=lambda p: p.name):
                if not entry.is_file() or not is_license_filename(entry.name):
                    continue
                text = read_text_file(entry)
                if not text:
                    continue
                found_files += 1
                record_notice(text, f"`{rel_dir}/{entry.name}`")
            if found_files == 0:
                declared = read_cargo_manifest_license(vdir)
                if declared:
                    for spdx_id, text in resolve_spdx_license_texts(
                        declared, canonical_spdx, f"`{rel_dir}`"
                    ):
                        record_notice(text, f"`{rel_dir}` (declared `{spdx_id}`)")

    groups: list[tuple[str, str, list[str]]] = []
    for digest, (text, labels) in by_hash.items():
        sorted_labels = sorted(labels)
        groups.append((digest, text, sorted_labels))

    groups.sort(
        key=lambda item: (
            classify_notice_heading(item[1], item[2]),
            item[2][0],
            item[0][:12],
        )
    )
    return groups


def collect_embedded_notices(root: Path) -> list[tuple[str, str, str, list[str]]]:
    """Collect embedded data and ported-algorithm notices from the repository.

    Returns a sorted list of `(title, license_summary, normalized_text, sources)`.
    """
    intl_root = root / "crates" / "scriptw-intl" / "data"
    intl_by_hash: dict[str, tuple[str, list[str]]] = {}
    if intl_root.is_dir():
        for path in sorted(intl_root.rglob("*"), key=lambda p: p.as_posix()):
            if not path.is_file():
                continue
            base_upper = path.name.upper()
            if not any(token in base_upper for token in ("LICEN", "COPYING", "NOTICE", "UNLICENSE")):
                continue
            if base_upper.endswith(EXCLUDED_EXTENSIONS):
                continue
            text = read_text_file(path)
            if not text:
                continue
            rel = path.relative_to(root).as_posix()
            digest = sha256_text(text)
            if digest not in intl_by_hash:
                intl_by_hash[digest] = (text, [rel])
            else:
                intl_by_hash[digest][1].append(rel)

    entries: list[tuple[str, str, str, list[str]]] = []
    for digest, (text, rels) in sorted(
        intl_by_hash.items(),
        key=lambda kv: (kv[1][1][0], kv[0][:12]),
    ):
        rels_sorted = sorted(rels)
        heading = classify_notice_heading(text, rels_sorted)
        if any("IANA-TZDB" in rel.upper() and rel.endswith("source/LICENSE") for rel in rels_sorted):
            title = "IANA Time Zone Database (public domain)"
            lic = "Public Domain"
        elif any("jiff-license" in rel for rel in rels_sorted):
            title = f"jiff-tzdb embedded time-zone data ({heading})"
            lic = "Unlicense OR MIT"
        elif any(rel.endswith("ICU-LICENSE") for rel in rels_sorted):
            title = "ICU / Unicode CLDR time-zone data (`ICU-LICENSE`)"
            lic = "Unicode-3.0"
        elif any("segmenter-icu-2" in rel for rel in rels_sorted):
            title = "ICU4X Segmenter embedded data"
            lic = "Unicode-3.0"
        else:
            title = f"Unicode CLDR embedded Intl data ({heading})"
            lic = heading
        entries.append((title, lic, text, rels_sorted))

    umalqura_path = (
        root
        / "crates"
        / "scriptw-aot-wasm"
        / "src"
        / "builtins"
        / "temporal_calendar_arithmetic"
        / "umalqura_data.rs"
    )
    umalqura_notice = extract_comment_notice(
        umalqura_path,
        "UNICODE LICENSE V3",
        "International Business Machines Corporation and others.",
    )
    entries.append(
        (
            "ICU4X Umm al-Qura calendar data (`umalqura_data.rs`)",
            "Unicode-3.0",
            umalqura_notice,
            [umalqura_path.relative_to(root).as_posix()],
        )
    )

    ryu_path = (
        root
        / "crates"
        / "scriptw-aot-wasm"
        / "src"
        / "operations"
        / "number_to_string"
        / "ryu.rs"
    )
    ryu_notice = extract_comment_notice(
        ryu_path,
        "Copyright 2018 Ulf Adams",
        "DEALINGS IN THE SOFTWARE.",
    )
    entries.append(
        (
            "Ryū / `ryu-js` 1.0.2 float-to-string port (`ryu.rs`)",
            "Apache-2.0 OR BSL-1.0",
            ryu_notice,
            [ryu_path.relative_to(root).as_posix()],
        )
    )

    return entries


def assert_no_local_paths(rendered: str, root: Path) -> None:
    forbidden = [str(root), str(root.resolve())]
    try:
        home = str(Path.home())
        if len(home) > 1:
            forbidden.append(home)
    except RuntimeError:
        pass
    cargo_home = os.environ.get("CARGO_HOME")
    if cargo_home:
        forbidden.append(cargo_home)

    for literal in forbidden:
        if literal and literal in rendered:
            raise RuntimeError(f"generated notices leaked local host path: {literal!r}")
    for pattern in LOCAL_PATH_PATTERNS:
        match = pattern.search(rendered)
        if match:
            raise RuntimeError(
                f"generated notices leaked absolute host path matching {pattern.pattern}: {match.group(0)!r}"
            )


def render_notices(meta: dict, root: Path) -> str:
    packages = collect_packages(meta, root)
    crate_groups = collect_crate_and_vendor_notices(packages, root)
    embedded_entries = collect_embedded_notices(root)
    jemalloc_alloc_ver, jemalloc_sys_ver = load_jemalloc_lock_versions(root)
    jemalloc_sys_short = jemalloc_sys_ver.split("+", 1)[0]

    lines: list[str] = [
        "# Third-party notices",
        "",
        "Scriptw's own code is under the MIT license in [LICENSE](LICENSE). This file",
        "enumerates third-party Rust dependencies, vendored crates, embedded data, ported",
        "algorithms, and optional allocators linked into Scriptw binaries, and reproduces",
        "their license and copyright notices. Ship `LICENSE` and `THIRD-PARTY-NOTICES.md`",
        "next to any distributed Scriptw binary.",
        "",
        "Generated deterministically from `Cargo.lock`, `vendor/`, embedded data notices,",
        "and resolved crate sources by `python3 scripts/generate-third-party-notices.py --write`",
        "(verify with `--check`).",
        "",
        "## Optional allocator: jemalloc (`--features jemalloc`)",
        "",
        "### jemalloc",
        "",
        "A `scriptw` binary built with `--features jemalloc` (which",
        "`scripts/build-dist.sh` enables) statically links jemalloc 5.3.1 through the",
        f"`tikv-jemalloc-sys` {jemalloc_sys_short} (`{jemalloc_sys_ver}`) crate. Its license,",
        "exactly as shipped in that crate's `jemalloc/COPYING` (BSD-2-Clause):",
        "",
        fenced_text_block(JEMALLOC_COPYING),
        "",
        "### tikv-jemallocator and tikv-jemalloc-sys",
        "",
        f"The Rust bindings `tikv-jemallocator` {jemalloc_alloc_ver} and `tikv-jemalloc-sys` {jemalloc_sys_short} are",
        "dual-licensed MIT or Apache-2.0. Their MIT license text, identical in both",
        "crates' `LICENSE-MIT`:",
        "",
        fenced_text_block(TIKV_JEMALLOC_MIT),
        "",
        "## Embedded data and ported algorithms",
        "",
        "| Component | License | Repository paths |",
        "| --- | --- | --- |",
    ]

    for title, lic, _text, rels in embedded_entries:
        paths_md = ", ".join(f"`{rel}`" for rel in rels)
        lines.append(
            f"| {escape_table_cell(title)} | {escape_table_cell(lic)} | {escape_table_cell(paths_md)} |"
        )

    lines.append("")
    for index, (title, lic, text, rels) in enumerate(embedded_entries, start=1):
        lines.append(f"### Embedded Notice {index}: {title}")
        lines.append("")
        lines.append(f"- License: `{lic}`")
        lines.append("- Paths: " + ", ".join(f"`{rel}`" for rel in rels))
        lines.append("")
        lines.append(fenced_text_block(text))
        lines.append("")

    lines.extend(
        [
            "## Third-party Rust crate inventory",
            "",
            f"Resolved from `cargo metadata --locked --format-version 1` ({len(packages)} third-party",
            "packages across the workspace lock graph, excluding local `scriptw-*` workspace crates).",
            "",
            "| Crate | Version | License | Source |",
            "| --- | --- | --- | --- |",
        ]
    )

    for pkg in packages:
        lines.append(
            "| {name} | {version} | {lic} | {src} |".format(
                name=escape_table_cell(pkg["name"]),
                version=escape_table_cell(pkg["version"]),
                lic=escape_table_cell(pkg["license"]),
                src=escape_table_cell(pkg["source_display"]),
            )
        )

    lines.extend(
        [
            "",
            "## Deduplicated crate and vendored license texts",
            "",
            f"Collected and deduplicated across `vendor/*` and resolved Cargo crate sources "
            f"({len(crate_groups)} unique license/notice texts). Every third-party crate in "
            "the inventory above is explicitly attributed below to either its shipped "
            "license/notice file(s) or, for crates published without a top-level license "
            "file, the canonical SPDX license text(s) for its declared license expression.",
            "",
        ]
    )

    for index, (digest, text, labels) in enumerate(crate_groups, start=1):
        heading = classify_notice_heading(text, labels)
        lines.append(f"### License Text {index}: {heading} (`{digest[:12]}`)")
        lines.append("")
        lines.append(f"Applies to ({len(labels)}): " + "; ".join(labels))
        lines.append("")
        lines.append(fenced_text_block(text))
        lines.append("")

    rendered = "\n".join(lines).rstrip("\n") + "\n"
    assert_no_local_paths(rendered, root)
    return rendered


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Generate or check deterministic THIRD-PARTY-NOTICES.md.",
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument(
        "--write",
        action="store_true",
        help="Write generated notices to --output (default).",
    )
    mode.add_argument(
        "--check",
        action="store_true",
        help="Exit non-zero if --output differs from generated notices.",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=DEFAULT_OUTPUT,
        help=f"Output file path (default: {DEFAULT_OUTPUT.name}).",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    try:
        meta = run_cargo_metadata(ROOT)
        expected = render_notices(meta, ROOT)
    except RuntimeError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    output_path: Path = args.output

    if args.check:
        if not output_path.is_file():
            print(
                f"error: {output_path} does not exist; run "
                "`python3 scripts/generate-third-party-notices.py --write`",
                file=sys.stderr,
            )
            return 1
        actual = output_path.read_text(encoding="utf-8")
        if actual != expected:
            diff = list(
                difflib.unified_diff(
                    actual.splitlines(keepends=True),
                    expected.splitlines(keepends=True),
                    fromfile=str(output_path),
                    tofile="generated",
                    n=2,
                )
            )
            print(
                "error: THIRD-PARTY-NOTICES.md is out of date; run "
                "`python3 scripts/generate-third-party-notices.py --write`",
                file=sys.stderr,
            )
            sys.stderr.writelines(diff[:80])
            if len(diff) > 80:
                print(f"... ({len(diff) - 80} more diff lines truncated)", file=sys.stderr)
            return 1
        print(f"third-party notices check: ok ({output_path.name})")
        return 0

    output_path.write_text(expected, encoding="utf-8")
    print(f"wrote {output_path.name} ({len(expected)} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
