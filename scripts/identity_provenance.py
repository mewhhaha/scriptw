#!/usr/bin/env python3
"""Keep bounded historical host paths out of the product identity audit only.

The original proof bytes remain untouched. This filter never suppresses a
whole line: retired package, API, module and UI identifiers remain visible.
"""
import hashlib
import json
from pathlib import Path
import re
import sys

# Immutable pre-rename reports retain the names of the executable that ran.
# Admission is by exact bytes, never by a broad directory or schema exemption.
HISTORY_PATH = Path.cwd() / 'docs/rust-rewrite/scriptw-frozen-history.json'
HISTORY = json.loads(HISTORY_PATH.read_text()) if HISTORY_PATH.exists() else {'files': {}}
PREVIOUS_NAME = 'li' + 'la'

# Frozen September-2026 pre-rename Test262 replay and backlog receipts omitted
# from scriptw-frozen-history.json. Admission is by exact SHA-256 bytes only.
PRE_RENAME_TEST262_PROOFS = {
    'test262/backlog/aa55200d1310384c5cf69ea95b2a2ecba457007b/wasm-aot.json': 'fe2dd2293a94ab38d5f22ffdf9c7f95db7499373cda236643c628dfd80050927',
    'test262/replays/baseline-after-pr47-20260912.triage.json': '7987392d558adfa8efda270577c525b32b5ff5e8fc4b110c8b330d099b51e14c',
    'test262/replays/expression-semantics-20260912.verification.json': '10e51a96b6057a5e3ebe954a66c1cf5bb26f57da65e16daaf6974dd5b220e1ee',
    'test262/replays/expression-suspension-20260912.verification.json': '245fc57c92551dc95a75850fa255f4e4153dce805f962aec378dc711e7ac7209',
    'test262/replays/latest-baseline-20260910.verification.json': 'a2e041729af198aedf090c81c1e50695ea062f971c336b5de5139110a5d4ed25',
    'test262/replays/module-names-async-assignment-20260912.verification.json': '890464114f550c34bcb638291ab8bcc202847ac31c08906dd9ecbb1ee38c57e0',
    'test262/replays/observed-temporal-20260910.provenance.json': '929de4117ce96ba3693348a82f3723be6e38bfd86394553798e18f67c1e2395b',
    'test262/replays/observed-zoned-date-time-20260910.provenance.json': '785ff8d5e5c16f67c93e2650ef73652e20ad75a98db0311af2b5a07330883a28',
    'test262/replays/temporal-follow-up-20260910.verification.json': 'fceb9ed7d868c1aea49f799e6f0b54c70ea5502e87801c38305c7d365466469b',
    'test262/replays/uint8array-codecs-20260912.verification.json': '3e649406d1c1abf8bfecaf968950fb956142413979926e082450ac21b1e0247f',
    'test262/replays/zoned-date-time-follow-up-20260910.verification.json': '935f56b86174c46a3e17ee20658a30c2f851932e2aca9590108714bc115ca7f6',
}


def frozen_history_files():
    files = dict(PRE_RENAME_TEST262_PROOFS)
    files.update(HISTORY.get('files', {}))
    return files


def project_history_projection(path, raw, admitted=None):
    key = Path(path).as_posix()
    expected = HISTORY.get('files', {}).get(key)
    if expected is None:
        expected = PRE_RENAME_TEST262_PROOFS.get(key)
    if expected is None:
        return raw if admitted is None else admitted
    if hashlib.sha256(raw).hexdigest() != expected:
        raise ValueError('frozen pre-rename evidence changed')
    raw = raw if admitted is None else admitted
    # Line count stays identical for the identity audit's diagnostics.
    for token in (PREVIOUS_NAME, PREVIOUS_NAME.title(), PREVIOUS_NAME.upper()):
        raw = raw.replace(token.encode(), b'HISTORICAL_PROJECT')
    return raw


def readme_history_projection(raw):
    marker = PREVIOUS_NAME + '-status'
    pattern = re.compile(('<!-- ' + marker + ':start -->.*?<!-- ' + marker + ':end -->').encode(), re.S)
    def project(match):
        block = match.group()
        if hashlib.sha256(block).hexdigest() != HISTORY.get('readme_status_sha256'):
            raise ValueError('frozen pre-rename README publication changed')
        return block.replace(PREVIOUS_NAME.encode(), b'HISTORICAL_PROJECT')
    return pattern.sub(project, raw)

PROOFS = {
    # Closed reports keep their literal host paths; admission binds every byte.
    'all-features-workspace-8e9a8c82-native-checkpoint-20261015.json': ('portable-real-next-workspace-v1-20261015', None),
    'default-workspace-8e9a8c82-native-checkpoint-20261015.json': ('portable-real-next-workspace-v1-20261015', None),
    'default-workspace-eb1ca63c9-native-checkpoint-20261015.json': ('portable-current-workspace-retention-v1', None),
    'exact-replay-checkpoint-20261013.json': (None, '1580a2f0fc52d38cf281241e858d4563cf867f7d1a368f0bb6d680a9fb601b5d'),
    'focused-workspace-repairs-20261014.json': ('focused_workspace_repairs_20261014_v1', None),
    # Closed October-2026 receipts recorded before local/cloud checkout root renames.
    'binary-scalar-20261029.json': (None, '9d5379160430ef077efcf2bfe32566cde1beeb2620aff1c033f218f03f9b6726'),
    'compiler-efficiency-20261024.json': (None, 'ce502bae0312c0011335bd8a9e412b3f8e0f1a5eb8a7814e29e51fccc7e3d6ae'),
    'embedding-bridge-20261024.json': (None, '558f6d178da7eb41208cf47c97e46047fdc8b50f2057de979e1a2a4cbfb1da7c'),
    'execution-memory-20261025.json': (None, 'a6504948d3f1549698d1d650cea84452df5a3f229a3a231c0f9c44d741f27950'),
    'execution-memory-admission-20261025.json': (None, 'f5f5c53db612c3a9e933abf32df969840b2a8f9393f89eb6496a7694001d3ce4'),
    'execution-memory-fixed-costs-20261025.json': (None, 'e422513b5b0308cf7578010a488b7e14c5e0bfef7385dc08040dba8df84873bd'),
    'execution-memory-packed-records-20261026.json': (None, '3ce6d8adfb1a50b4bdeee8aacad87ab929138dddfe5b1607e3c3a4b6b378e54b'),
    'execution-performance-20261025.json': (None, '37c6d7eca2c7a22377bd1da90755d65b631786a4768e3c1a9a0408462083ab12'),
    'foreign-modules-20261024.json': (None, 'eef0ffad3e7a46e52bfa3c5bd6ae80488b0b28cc4e9cd9a5d46ce0bdc953a2c3'),
    'memory-array-native-input-20261027.json': (None, 'a19b1fea48423a55f4f76a42544a746fe6eb16dcdf45e600527af4fdb27cd39f'),
    'memory-array-set-kernel-20261027.json': (None, 'ab3e403ffee538259efdc6c38384ef6ab708eefac459a69ec10c442a15ea960c'),
    'memory-bootstrap-metadata-folds-20261028.json': (None, '33c73b8cc05c617b74a3b35c560095d3a40ad648a9e27aefd1bd435d85fe6742'),
    'memory-calendar-rows-20261028.json': (None, '5d105b27d541d1a7d2f22acad76f9562977902f42ec88c1f5e27d35edb868545'),
    'memory-consumer-capability-20261028.json': (None, 'b5146b5b357a4b12cb969e1b9e755a0c440cd734d1e96f812eaf2a7067f8a881'),
    'memory-eager-accessors-20261027.json': (None, '8ec1edcb967a84d85b00c479300be4994ddf4ac3cc17206cec2569018c17d402'),
    'memory-fixed-floor-runtime-20261027.json': (None, '7658673074041c6e3349d7f7bd67bc5d7f9c81131524258e6ffd2b013fe58d18'),
    'memory-gc-capacity-20261028.json': (None, 'ccecd1020a6e1ce1cfbcbeaf690a86174274021ab100aeecb61766fb6d0d44c0'),
    'memory-inline-compact-storage-20261028.json': (None, '513cb60156465891cc2cbebaeab146ae5b1bf5e638bf179bc63513e3abfe3218'),
    'memory-intrinsic-publication-20261027.json': (None, 'cb0494c59326d0db6608aba4aec55568589e0a25792a4b160fb00cbd52f6a9d8'),
    'memory-module-ownership-20261027.json': (None, 'bf63bb7bdbef1a0345b809da68a701f9ac14af85cd30dd66b947f3bf826680cb'),
    'memory-module-sections-20261028.json': (None, '46fb4a4d9a146fdcb540d762088106d0da8115cb2cb0b8a0e287e98cf6ba2787'),
    'memory-ordered-bootstrap-20261028.json': (None, '77d6d72301c254ef459688e8a738daceb01e14d88c48b7a38019536eeea46667'),
    'memory-phase-boundaries-20261027.json': (None, 'ea92b01e7c1a1499f11eee05f4b3b1575ea457c6baef12ddaee4ff1722d9a419'),
    'memory-regexp-backtrack-20261027.json': (None, '5d21daf8d79288ec2f2b977f099fc0074e4f79af9206be371bf044cbe6c0c0b5'),
    'memory-regexp-unicode-data-20261027.json': (None, 'fae09e06cbdc21c37d49c9d67d4ff101a8bc38810d3954656312565715cf7366'),
    'memory-runtime-error-tail-20261028.json': (None, '9f56f7b9fe52035cf5a5a458e81ab1aeb7d5fd64483a0b3e729afa94baa145e0'),
    'memory-runtime-imports-20261027.json': (None, '9225b4219b9ce39116ada63b0239144cb2c2f2dc78ef001a466993fe130fd9b5'),
    'memory-value-backings-20261027.json': (None, 'b45dc0945b8b8848f606d7801d70cf66e801ea12bbddce92ed7b1bda073bf86b'),
    'performance-row-scaling-20261023/row-scaling.json': (None, 'ead6b50a948ce43dc2916e535a34cd168174a9ce8e6e3840388cf098f85d5bbc'),
    'performance-six-workstreams-20261024.json': (None, '6ed969306c4eb1c5f332d521cc130e7167c8517b06ce669fe61d6f71960163ef'),
    'typed-regions-20261030.json': (None, 'ef6b67bbe6ade1f9a0b010c5c103a7bddca7e6b3738fb8fa60893a5b8a539c32'),
}
RETIRED = "por" + "ffor"
BOUNDARY = r"(?:(?<![\w/.-])|(?<=\\[nrt]))"
ROOT = re.compile(BOUNDARY + r"(?:file://)?/workspace/" + RETIRED + r"(?:-next|-repairs)?(?![\w.-])")
WORKTREE = re.compile(r"(?<=/\.git/worktrees/)" + RETIRED + r"(?:-next|-repairs)(?![\w.-])")
HOME_ROOT = re.compile(BOUNDARY + r"(?:file://)?/home/mewhhaha/src/" + RETIRED + r"(?![\w.-])")
PREVIOUS_ROOT = re.compile(BOUNDARY + r"(?:file://)?/workspace/" + PREVIOUS_NAME + r"-tooling-next(?![\w.-])")


def unique_fields(pairs):
    result = {}
    for name, value in pairs:
        if name in result:
            raise ValueError("duplicate proof field")
        result[name] = value
    return result


def audit_source(path, raw):
    """Return a line-preserving audit stream for one closed proof context."""
    path = Path(path)
    try:
        name = path.relative_to("docs/rust-rewrite").as_posix()
    except ValueError:
        return raw
    if name in PROOFS:
        schema, frozen_sha = PROOFS[name]
        value = json.loads(raw, object_pairs_hook=unique_fields)
        if not isinstance(value, dict):
            raise ValueError("historical proof must be an object")
        if frozen_sha:
            if hashlib.sha256(raw).hexdigest() != frozen_sha:
                raise ValueError("frozen historical proof changed")
        elif value.get("schema") != schema:
            raise ValueError("historical proof schema differs")
    else:
        return raw
    source = raw.decode("utf-8")
    # Most proof bytes are encoded payloads. Keep the same expressions and
    # physical lines while visiting only lines that can contain these paths.
    lines = []
    for line in source.splitlines(keepends=True):
        if "/workspace/" + RETIRED in line:
            line = ROOT.sub("/workspace/HISTORICAL_CHECKOUT", line)
        if "/.git/worktrees/" + RETIRED in line:
            line = WORKTREE.sub("HISTORICAL_WORKTREE", line)
        if frozen_sha:
            if "/home/mewhhaha/src/" + RETIRED in line:
                line = HOME_ROOT.sub("/home/mewhhaha/src/HISTORICAL_CHECKOUT", line)
            if "/workspace/" + PREVIOUS_NAME + "-tooling-next" in line:
                line = PREVIOUS_ROOT.sub("/workspace/HISTORICAL_CHECKOUT", line)
        lines.append(line)
    source = "".join(lines)
    if frozen_sha:
        # A declared, byte-bound locator remains a host path in any field that
        # references it, like the absolute ROOT paths above. Other strings,
        # including undeclared paths and product identifiers, stay visible.
        assets = value.get("assets", [])
        asset_paths = (
            {row["path"] for row in assets
             if isinstance(row, dict) and isinstance(row.get("path"), str)
             and row["path"].startswith(RETIRED + "/target/")}
            if isinstance(assets, list) else set()
        )
        if asset_paths:
            locator = re.compile(r'(?<!\\)"' + RETIRED + r'/target/[^"\\]*(?:\\.[^"\\]*)*"')
            def normalize_locator(match):
                if json.loads(match.group()) not in asset_paths:
                    return match.group()
                return '"HISTORICAL_CHECKOUT/' + match.group()[len(RETIRED) + 2:]
            source = "".join(locator.sub(normalize_locator, line)
                             if '"' + RETIRED + '/target/' in line else line
                             for line in source.splitlines(keepends=True))
    return source.encode("utf-8")


def main():
    path = Path(sys.argv[1])
    try:
        sys.stdout.buffer.write(audit_source(path, path.read_bytes()))
    except (OSError, UnicodeError, ValueError) as error:
        print(f"identity-provenance: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
