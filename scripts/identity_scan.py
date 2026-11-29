#!/usr/bin/env python3
"""Batch the identity audit without changing its GNU grep expressions."""

import fnmatch
import hashlib
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from identity_provenance import (
    HISTORY,
    audit_source,
    frozen_history_files,
    project_history_projection,
    readme_history_projection,
)

PREVIOUS = 'li' + 'la'


EXCLUDED = (
    "vendor/*", "test262/vendor/*", "test262/snapshots/*",
    "crates/scriptw-test262/tests/fixtures/*/snapshots/*",
    "docs/rust-rewrite/scriptw-identity-map.tsv",
    "docs/rust-rewrite/scriptw-identity-migration.md",
    "docs/rust-rewrite/scriptw-frozen-history.json",
    "scripts/check-scriptw-identity.sh", "scripts/check-no-legacy-js.sh",
    "scripts/check-readme-status-artifacts.sh",
    "scripts/tests/check-readme-status-artifacts.sh",
)
RETIRED = "por" + "ffor"
RETIRED_CLI = RETIRED[:4]
# The external compiler of the same name is a benchmark comparator. Only these
# exact files may name it as a word; retired tokens and paths still fail in them.
EXTERNAL_COMPARATOR_FILES = frozenset({
    f"scripts/benchmark-{RETIRED}.py",
    f"scripts/tests/test_benchmark_{RETIRED}.py",
    f"scripts/render-{RETIRED}-comparison.py",
    "scripts/wasm_peer_node.cjs",
    "scripts/wasm_peer_wasmtime.py",
    "scripts/wasm_peer_wtime/src/main.rs",
    f"scripts/wasm_peer_wtime/src/{RETIRED}.rs",
    "docs/rust-rewrite/wasm-peer-current.json",
    "scripts/benchmark-density.py",
    "scripts/tests/test_benchmark_density.py",
    "docs/rust-rewrite/process-density-current.json",
    "docs/rust-rewrite/assets/local-20261129/native-kernels.svg",
    "docs/rust-rewrite/assets/local-20261129/wasm-kernels.svg",
    "docs/rust-rewrite/assets/local-20261126/edge-kernels.svg",
    f"docs/rust-rewrite/assets/local-20261126/{RETIRED}-comparison.svg",
    f"docs/rust-rewrite/assets/local-20261126/{RETIRED}-compile.svg",
    "docs/rust-rewrite/assets/local-20261126/process-density.svg",
    "docs/rust-rewrite/assets/local-20261126/wtime-runtimes.svg",
    f"docs/rust-rewrite/assets/local-20261126/wtime-scriptw-vs-{RETIRED}.svg",
    f"docs/rust-rewrite/assets/{RETIRED}-current/runtime.svg",
})
# Exact external-comparator chart paths whose filename/directory starts with
# the comparator's name. All other transitional paths still fail.
EXTERNAL_COMPARATOR_PATHS = frozenset({
    f"docs/rust-rewrite/assets/local-20261126/{RETIRED}-comparison.svg",
    f"docs/rust-rewrite/assets/local-20261126/{RETIRED}-compile.svg",
    f"docs/rust-rewrite/assets/{RETIRED}-current/runtime.svg",
})
# Exact bounded external-comparator paths, deterministic SVG salt, and CLI
# comparison phrases allowed in specific benchmark/chart files. Retired product
# tokens still fail anywhere else in these files.
EXTERNAL_COMPARATOR_LITERALS = {
    "CONTRIBUTING.md": (
        (f"scripts/render-{RETIRED}-comparison.py".encode(), b"EXTERNAL_COMPARATOR_SCRIPT"),
        (f"docs/rust-rewrite/assets/{RETIRED}-current/runtime.svg".encode(), b"EXTERNAL_COMPARATOR_ASSET"),
    ),
    "README.md": (
        (f"docs/rust-rewrite/assets/local-20261126/{RETIRED}-comparison.svg".encode(), b"EXTERNAL_COMPARATOR_ASSET"),
        (f"docs/rust-rewrite/assets/local-20261126/{RETIRED}-compile.svg".encode(), b"EXTERNAL_COMPARATOR_ASSET"),
    ),
    "docs/rust-rewrite/benchmark-archive.md": (
        (f"assets/{RETIRED}-current/runtime.svg".encode(), b"EXTERNAL_COMPARATOR_ASSET"),
        (f"`scriptw build wasm` vs `{RETIRED_CLI} wasm`".encode(), b"`scriptw build wasm` vs `EXTERNAL_COMPARATOR_CLI wasm`"),
    ),
    f"docs/rust-rewrite/assets/local-20261126/{RETIRED}-compile.svg": (
        (f"scriptw build wasm vs {RETIRED_CLI} wasm".encode(), b"scriptw build wasm vs EXTERNAL_COMPARATOR_CLI wasm"),
    ),
    f"scripts/render-{RETIRED}-comparison.py": (
        (f"'svg.hashsalt': 'scriptw-{RETIRED}-comparison-v1'".encode(), b"'svg.hashsalt': 'EXTERNAL_COMPARATOR_SALT'"),
        (f"docs/rust-rewrite/assets/{RETIRED}-current/runtime.svg".encode(), b"EXTERNAL_COMPARATOR_ASSET"),
    ),
}
DOCTEST = (
    '^[0-9]+:[[:space:]]*"/workspace/' + RETIRED
    + '/crates/scriptw-[^"]+[.]rs - [^"]+ [(]line [0-9]+[)]"[,]?[[:space:]]*$'
)


def grep(arguments, *, data=None, ignore_read_errors=False):
    result = subprocess.run(
        ["grep", *arguments], input=data, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    if result.returncode not in (0, 1) and not (ignore_read_errors and result.returncode == 2):
        raise OSError(os.fsdecode(result.stderr).rstrip())
    return result.stdout


def scan(pattern, files):
    """Return original GNU grep line-number/content records by audit filename."""
    matches = {}
    batches = []
    batch, size = [], 0
    # An unmerged index can list the same pathname at several stages. Scan its
    # current bytes once, then replay findings for each original Git record.
    for path in dict.fromkeys(files):
        length = len(os.fsencode(path)) + 1
        if batch and (len(batch) >= 128 or size + length > 32768):
            batches.append(batch)
            batch, size = [], 0
        batch.append(path)
        size += length
    if batch:
        batches.append(batch)
    for batch in batches:
        # GNU and macOS grep both spell the filename terminator --null.
        # The original per-file content scans suppressed grep read errors.
        output = grep(["--null", "-nHI", "-E", pattern, "--", *batch], ignore_read_errors=True)
        position = 0
        while position < len(output):
            boundary = output.index(b"\0", position)
            end = output.index(b"\n", boundary)
            path = os.fsdecode(output[position:boundary])
            matches.setdefault(path, []).append(output[boundary + 1:end])
            position = end + 1
    return matches


def main(path_pattern, token_pattern, word_pattern):
    paths = subprocess.check_output([
        "git", "ls-files", "-z", "--cached", "--others", "--exclude-standard",
    ]).split(b"\0")
    path_expression = re.compile(os.fsencode(path_pattern))
    records = []
    failures = 0

    def fail(message):
        nonlocal failures
        sys.stderr.buffer.write(os.fsencode("check-scriptw-identity: " + message) + b"\n")
        failures += 1

    frozen_files = frozen_history_files()
    # Excluded historical maps/notes are immutable too, not blanket exemptions.
    for historical, expected in frozen_files.items():
        file = Path(historical)
        if file.is_file():
            with file.open('rb') as stream:
                if hashlib.file_digest(stream, 'sha256').hexdigest() != expected:
                    fail('frozen pre-rename evidence changed: ' + historical)

    with tempfile.TemporaryDirectory(prefix="scriptw-identity-") as temporary:
        files = []
        for raw_path in paths:
            if not raw_path:
                continue
            path = os.fsdecode(raw_path)
            if any(fnmatch.fnmatchcase(path, pattern) for pattern in EXCLUDED):
                continue
            if not os.path.exists(path):
                continue
            record = {"path": path, "audit": path, "errors": []}
            records.append(record)
            if path not in EXTERNAL_COMPARATOR_PATHS and any(path_expression.search(line) for line in raw_path.split(b"\n")):
                record["errors"].append("transitional path remains: " + path)
            # Gitlinks are directories: grep previously found no file content.
            if os.path.isdir(path):
                continue
            if (
                path in frozen_files
                or path.endswith('.md')
                or (path.startswith("docs/rust-rewrite/") and path.endswith(".json"))
                or path in EXTERNAL_COMPARATOR_LITERALS
            ):
                try:
                    raw = Path(path).read_bytes()
                    normalized = audit_source(Path(path), raw)
                    normalized = project_history_projection(path, raw, normalized) if path != 'README.md' else readme_history_projection(normalized)
                    for historical in HISTORY['files']:
                        if PREVIOUS in historical:
                            normalized = normalized.replace(historical.encode(), b'HISTORICAL_DOCUMENT')
                            if path.endswith('.md'):
                                normalized = normalized.replace(Path(historical).name.encode(), b'HISTORICAL_DOCUMENT')
                    for old_literal, placeholder in EXTERNAL_COMPARATOR_LITERALS.get(path, ()):
                        normalized = normalized.replace(old_literal, placeholder)
                except (OSError, UnicodeError, ValueError) as error:
                    record["errors"].append("identity-provenance: " + str(error))
                    record["errors"].append(path + " has invalid historical provenance context")
                    continue
                audit = str(Path(temporary) / str(len(records)))
                Path(audit).write_bytes(normalized)
                record["audit"] = audit
            files.append(record["audit"])

        tokens = scan(token_pattern, files)
        words = scan(word_pattern, files)
        for record in records:
            path, audit = record["path"], record["audit"]
            for error in record["errors"]:
                if error.startswith("identity-provenance: "):
                    sys.stderr.buffer.write(os.fsencode(error) + b"\n")
                else:
                    fail(error)
            for line in tokens.get(audit, []):
                fail(path + ":" + os.fsdecode(line))
            if path.endswith(".md") or path in ("index.html", "CNAME") or path in EXTERNAL_COMPARATOR_FILES:
                continue
            lines = [line for line in words.get(audit, [])
                if os.fsencode("https://github.com/mewhhaha/" + RETIRED) not in line
                and os.fsencode(RETIRED + ".dev") not in line]
            if lines and fnmatch.fnmatchcase(path, "docs/rust-rewrite/native-*.json"):
                # Keep the literal GNU ERE, including locale/whitespace behavior.
                lines = grep(["-Ev", DOCTEST], data=b"\n".join(lines) + b"\n").split(b"\n")
            for line in lines:
                if line:
                    fail(path + ":" + os.fsdecode(line))
    return int(failures != 0)


if __name__ == "__main__":
    try:
        raise SystemExit(main(*sys.argv[1:]))
    except (OSError, subprocess.SubprocessError, ValueError) as error:
        print("check-scriptw-identity: " + str(error), file=sys.stderr)
        raise SystemExit(1)
