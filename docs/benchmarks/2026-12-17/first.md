# Removing an immediately discarded split array

On the router, reading only the first split field accounts for 64 temporary arrays per batch. A primitive string receiver, a literal single ASCII separator and index zero let the compiler keep only the prefix. A miss returns the original string. The guard checks the current realm's intrinsic descriptors and keeps the original operations for replaced methods, getters and other receivers. It also checks join because it shares a guard with split/join fusion. This conservative check can disable the optimization unnecessarily.

[Raw data](first.json.xz) compare e91268c39 (`audit`) with this change (`first`, including the 256-field correction). Native x64 wtime-aot v0.14.0, Ryzen 7 7800X3D, shared Linux CPU 3, Node 26.15.0, Porffor alpha 28 with Clang 23.1.5. The [peer methodology](peers.md) used four rotated executables including both Scriptw builds. Every checksum and final response matched. Each value is the median of nine processes in µs per batch after two discards, 50 warmup batches and 5,000 measured batches per process with rotating input. These rows exclude HTTP.

| Fixture | Before | First field | Node | Porffor |
| --- | ---: | ---: | ---: | ---: |
| JSON API | 79.4 | 79.0 | 105.8 | 99.0 |
| Router | 56.0 | 51.2 | 24.6 | 46.0 |
| Query | 190.6 | 192.0 | 182.6 | 152.4 |
| Middleware | 33.2 | 34.2 | 16.8 | 37.4 |
| HTML | 146.6 | 151.2 | 543.0 | 490.2 |
| Nested result | 102.0 | 104.0 | 97.4 | 174.4 |

Router's paired 95% bootstrap ratio was 0.831–0.975. A separate 13-process rotation on CPU 6 measured 47.05 → 40.81 µs child CPU including startup and output divided by 1,050 batches. Query moved 165.50 → 169.56 and middleware 29.84 → 29.95. Only the router used the first-field transformation. Embedded router CPU went from 108.56 to 96.88 µs per serialized batch across seven instances and 48 repeated calls each. These separate embedded samples have no order rotation.

## Attribution

```sh
python3 tests/profile_allocations.py --node /path/to/node --batches 1008 --out build/sites.json
python3 tests/profile_allocations.py --node /path/to/node --samples --batches 10000 --out build/samples.json
```

WABT probes count requests at each direct allocator call. Site IDs combine helper or function index and call ordinal. Subtracting a run with eight measured batches and the same final output removes initialization. The 1,000-batch difference for router dropped from 730 to 658 allocations and 43,946 to 38,667 requested bytes per batch. Array creation dropped from 115 to 51 allocations, saving 5,120 bytes. Substring allocation dropped by eight calls and 160 bytes. Collections fell from 24 to 21.

The CPU samples come from Node's profiler on uninstrumented portable Wasm over 10,000 batches. These are exclusive samples and can differ from native CPU shares. Before the change the collector took about 10% of router samples. String builtin dispatch took 523 of 2,726 query samples. URI decoding and replacement took about 6% combined. Middleware allocated 19,018 of 28,035 bytes at literal constructors. A future record optimizer would need to distinguish request lifetimes from escaping response identities. The remaining warm losses stay tracked in [#73](https://github.com/mewhhaha/scriptw/issues/73).

## Verification

The differential suite passed 333 fixtures. On December 17, 2026 the following pinned x64 wtime-aot subset ran 176 files with 352 passed, 0 failed and 0 unsupported executions. An earlier trial looked up Symbol.split on primitives as an older Node release did. The pinned cases and Node 26.15.0 both skip that lookup. The trial was discarded.

```sh
python3 -Bu scripts/run_test262.py --paths built-ins/String/prototype/split,built-ins/decodeURIComponent --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/peers/split262.json
```
