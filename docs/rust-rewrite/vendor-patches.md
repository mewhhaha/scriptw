# Vendor patch inventory

These are applied Rust dependency patches. Cargo's `[patch.crates-io]` entries
and lockfile select the actual packages; notes alone do not enable a patch.

The Scriptw CLI and embedding library use a pinned Git revision of
`wtime-aot-host`. The vendored Wasmtime 47 crate is selected by the standalone
WASIp1 benchmark and its `wasmtime-wasi` dependency.

| Package | Applied patch notes | Contract / evidence owner |
| --- | --- | --- |
| Boa Engine 0.21.1 | [PATCHES.md](../../vendor/boa_engine-0.21.1/PATCHES.md) | Debug/differential oracle only; the patch notes bind its evidence and retained controls. |
| Boa AST 0.21.1 and Boa parser 0.21.1 | [PATCHES.md](../../vendor/boa_ast-0.21.1/PATCHES.md) | Product front end. Class static block names: engine test `a_class_static_block_declares_its_functions_as_a_function_body_does`; kept body record for direct eval: oracle only, owned by the Boa Engine notes; tree-height nesting limit, iterative operator chains, method call and optional chain charges, the formal parameter limit, regular expression nesting and `export default async`: the front, IR and engine tests named in the notes. |
| Wasmtime 47.0.0 | [PATCHES.md](../../vendor/wasmtime-47.0.0/PATCHES.md) | [Collector weak edges](contracts/collector-weak-edges.md); byte-array fill: [host-boundary screen](benchmark-archive.md#host-boundary-screen-2026-11-11); Store interrupt handle: [execution deadlines](contracts/execution-deadlines.md); per-operation host costs: [host-side costs](benchmark-archive.md#host-side-costs-2026-11-13); GC heap null guard: [GC access code](benchmark-archive.md#gc-access-code-2026-11-14); global roots and young generation: [young generation](benchmark-archive.md#young-generation-2026-11-14); funcref intern cache with the null funcref at id zero: [branch hints and async reductions](benchmark-archive.md#branch-hints-the-async-requests-extra-work-and-node-2026-11-16) |
| Wasmtime Cranelift translator 47.0.0 | [PATCHES.md](../../vendor/wasmtime-internal-cranelift-47.0.0/PATCHES.md) | Idle compiler scratch bound; funcref reads and short array fills: [host-side costs](benchmark-archive.md#host-side-costs-2026-11-13); GC access code: [GC access code](benchmark-archive.md#gc-access-code-2026-11-14); generational write barrier: [young generation](benchmark-archive.md#young-generation-2026-11-14); frame reloads, proven references, threaded branches and set tests: [translation](benchmark-archive.md#frame-reloads-proven-references-and-threaded-branches-2026-11-16); branch hints at every two-way branch, cold paths and funcref stores without a call: [branch hints and async reductions](benchmark-archive.md#branch-hints-the-async-requests-extra-work-and-node-2026-11-16); frame-reload memory budget: the Cranelift frontend notes' byte-identity check; alias regions capped at 256 per function; conjunction proofs for `ref.test`; null-test facts on `if`/`else`/`br_if`, `ref.as_non_null` deferred to the next access, cast null checks in the null guard and the type-id array home (`compiler::translation_tests`) |
| Cranelift frontend 0.134.0 | [PATCHES.md](../../vendor/cranelift-frontend-0.134.0/PATCHES.md) | Dense safepoint liveness; sparse variable definitions (byte-identical native code on the fixtures the notes list); null reference constants left out of stack maps; joins of one repeated constant (null only for stack-map variables) become a fresh constant instead of a block parameter |
| Cranelift codegen 0.134.0 | [PATCHES.md](../../vendor/cranelift-codegen-0.134.0/PATCHES.md) | x64: no second zero-extension after 32-bit i32 loads, sshr and select (codegen unit tests named in the notes) |
| regalloc2 0.15.2 | [PATCHES.md](../../vendor/regalloc2-0.15.2/PATCHES.md) | Allocator scratch sets without whole-capacity clears |
| Wasmtime cache 47.0.0 | [Original patch notes](../../vendor/wasmtime-internal-cache-47.0.0/LILA-PATCH.md) | [Runtime artifact persistence](contracts/runtime-artifact-persistence.md) |
| Timezone provider 0.1.2 | [Original patch notes](../../vendor/timezone_provider-0.1.2/LILA-PATCH.md) | [Named-zone data image](contracts/intl-named-time-zone-data-image.md), [named-zone projection](contracts/intl-named-zone-projection.md) |

The two original note filenames retain the historical project identity. Commands
inside those historical notes may use retired package names; use current Cargo
metadata and the maintained workflow when replaying them.

[Test262 proposals](../../test262/errata/proposals/README.md) are separate,
unapplied reports. The four tracked upstream disagreements remain ordinary
failures against the original pinned suite. Do not apply proposal patches to
produce published conformance numbers.
