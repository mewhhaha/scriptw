# Current work

[README](../../README.md) owns published product, benchmark and Test262 status.
Each measurement belongs to its recorded compiler and settings; later source
changes do not refresh it. [Contributing](../../CONTRIBUTING.md) owns development
commands and resource policy. [Acceptance](conformance-acceptance.md) and
[ownership](conformance-ownership.md) define durable completion requirements.

## Next work

- Resolve the [additional Test262 failures](test262-current.md#remaining-failures).
  The Test262 worker owner needs to isolate the four exits seen with reuse.
  Fresh workers passed those cases. The GC owner needs to profile the deep
  WeakMap chain in both modes. The wtime x64 and AOT codegen owners need to
  reduce the control-flow graph for the function-name assignment test.
  Both the timeout and block limit reproduce on the previous build.

The [performance roadmap](performance-roadmap.md) covers default runner startup,
standalone executable size and the experiments that will guide both changes.

Use the [21 focused programs and scores](benchmark-archive.md#focused-performance-situations)
to measure these hills individually; [the runner](../../CONTRIBUTING.md#focused-performance-situations)
accepts `--case <file.js>`.

- Builtin entry guards (landed 2026-11-23; follow-ups, correctness first):
  - **What landed:** an ordinary function body is lowered twice, from the
    builtin facts of the state it is lowered in and from none. When the two
    lowerings differ, both are emitted: the first checks at entry, by reads
    alone, the builtin globals its lowering consulted and tail-calls the
    second on a miss
    ([IR](../../crates/scriptw-ir/src/lowering/builtin_entry_guard.rs),
    [entry](../../crates/scriptw-aot-wasm/src/functions/builtin_entry_guard.rs)).
    A fact holds while the binding is an own data property of the global
    object that no global lexical declaration shadows, its value is the
    Realm's own intrinsic, and the intrinsic objects the fact reads through
    keep their intrinsic rows: `Math`, `JSON`, `Reflect` and `Atomics`
    themselves, a constructor allocated with a complete layout,
    %Object.prototype%, %Function.prototype%, %String.prototype% and
    %Array.prototype%
    ([Realm protectors](../../crates/scriptw-aot-wasm/src/objects/realm_protectors.rs)).
    Generators, async bodies and class elements have no guard and assume no
    builtin fact. `Math.imul(2,3)+1` after
    `globalThis["Ma"+"th"] = {imul(){return "x"}}` is `x1`.
  - **Landed in ABI 99:** extended Realm protectors to cover all remaining
    intrinsic prototypes and demand-built constructors (`Number`, `Boolean`,
    `Symbol`, `BigInt`, `Promise`, `Map`, `Set`, Error family, `Date`,
    `RegExp`, `ArrayBuffer`, typed arrays), advanced the builtin fact epoch on
    `Object.setPrototypeOf` mutations of intrinsics, and propagated builtin
    entry-guard requirements through cross-body summaries and captured `const`
    initializers.
  - **Still open (follow-ups):**
    - an own property of a builtin method's function object (`length`,
      `name`, an added `call`);
    - prepared `eval`/`Function` units and `array_prototype_mutated`-style
      flags, which are not global property facts.
  - **Never assumed (exact, at a precision cost):** a body that consults
    `Intl`, `Temporal` or a host namespace such as `$262` is lowered
    proof-free.
  - **Whole proofs (same day):** an entry that proved every fact keeps the
    proof for one builtin fact epoch, with the Environment, the Realm and
    the Environment's declarative name table it ran for, and the next entry
    compares those four instead of reading the facts. The epoch is one
    counter shared by R and P; it advances on a write through a dictionary
    entry a proof was read from (in-place Set, redefinition, replaced
    descriptor, deletion), on the promotion of intrinsic rows, when a
    deferred recipe is written back and when a Realm's global object is
    published
    ([writers](../../crates/scriptw-aot-wasm/src/objects/builtin_fact_epoch.rs)).
    A write to any other global, a script's own `var` included, leaves every
    proof standing.
  - **Cost, measured on 2026-11-23 against the same day's baseline host:**
    the retained RSC request is 2,339,863 Callgrind instructions sync
    without guards, 2,449,457 with per-fact entries (+4.7%) and 2,359,531
    with whole proofs (+0.8%), and 2,541,177, 2,657,029 (+4.6%) and
    2,562,007 (+0.8%) async; Flight's serializer `vn` is entered 276 times
    a request and its entry fell from about 400 to about 75 instructions.
    P is 3,820,278 bytes without guards and 4,138,051 with them (+8.3%):
    the second bodies, which whole proofs do not change. P grows where
    guarded bodies dominate (`edge-router.js` 157,523 to 200,292 bytes,
    `edge-html.js` 140,285 to 192,967, `integer.js` 67,089 to 86,915,
    `client.js` about 18.8 MB to 20.7 MB, measured before whole proofs) and
    not at all without one (`hello.js`, `objects.js`). Lowering runs twice
    per ordinary body.
  - **Follow-ups for the cost:** one fallback per source function instead of
    one per exact-context copy; a guard hoisted to the caller for an inlined
    captured call, a numeric leaf and a constant leaf, which a guarded body
    currently gives up; guards for class elements; the facts' proving code
    shared by a module's guards instead of repeated in each. Facts narrowed
    from "consulted by name" to "became a proof" need a lowering without
    side effects first: lowering a body again without each fact in turn
    took the RSC bundle's guards from 17 facts to 6 and P down 15 KB, but a
    body's lowering adds to the lowerer's finite-source candidates each
    time it runs, and `private_get_value_effects/optional_tails.js`
    exhausted 13 GB.

  Owner: IR lowering (global property facts) with the emitter.
- Speed versus V8: the [2026-11-22 deep dive](performance-deep-dive-20261122.md)
  attributes the situation, RSC, SSR and edge-kernel gaps and ranks five waves of
  fixes.
  - **Landed:** its waves 1 to 3 (protectors, plain `JSON.stringify`, fresh
    builtin results, `instanceof`/`typeof` chains, captured loop snapshots)
    and wave 4 (int32 domain for bitwise results, the direct `JSON.parse`
    builder, guarded routes such as `Math.imul` in tail position).
  - **Measured:** the RSC request is 13% fewer Callgrind instructions, and 20 of
    the 21 situations are faster in a local A/B
    ([batch results](benchmark-archive.md#performance-batch-2026-11-23)).
  - **Landed since (ABI 95–99):** GC pretenure window, cached funcref code
    addresses, SIMD GC leaf kernels, 8-register Tail ABI, in-Wasm `WeakMap`,
    `SCRWEP05` BLAKE3 cold load, copying-GC first-nursery watermark fast reset,
    2-entry polymorphic read IC, inline `Array.isArray`/`WeakMap.get`/`set`,
    `StrictArgumentsProjection` activation-cell elimination, deferred
    `ForInEnumerationRecord`, zero-alloc packed-Array attribute queries,
    Cranelift `translate_read_interned_func_ref` null short-circuit, and
    minor-GC `WeakArrays::prepare` fast-skip. On ABI 99 (`bac35c4b8`), React
    19.3.1 Sync Flight (`SCRWEP05` Speed) beats Node 24 / V8 JIT (`0.156` vs
    `0.163 ms`, `0.96×`), Async Flight is `1.02×` (`0.176` vs `0.174 ms`),
    React SSR is `0.592` vs `0.406 ms` (`1.46×` V8), and Focused Situations
    win `9/21` (`1.16×` geomean; `args-observed` `9.87 µs` / `6.39×`, matching
    `args-unused` `9.81 µs`; `for-in-wide` `0.40×` V8).
  - **Next:**
    - stack-map store placement;
    - shared call-site machinery;
    - preshaped sloppy ArgumentsObject;
    - the 128-body recursion limit.

  Owner: RSC compiler/runtime.
- Process startup and density: the 2026-11-25
  [density panel](benchmark-archive.md#process-density) adds 1.7 MiB of PSS per
  print-only Scriptw process (5.2× as many processes as Node 24 in 16 GiB) and
  measures a warm `scriptw run` at 7.1–8.2 ms against 24–29 ms for Node 24.
  Porffor native stays at 0.3 MiB and 2.6–3.0 ms: it has no engine, runtime
  library or collector, so per-process parity is not reachable here; many
  Stores per process or a fork server would share the engine instead.
  Remaining per-process private memory, largest first (2026-11-24, smaps and
  massif of held host processes): Wasmtime module
  metadata and type registry for R and P (about 0.75 MiB), P's native code
  copied by the precompiled host (about 0.28 MiB; `scriptw run` maps it),
  thread stacks, Store and instance structures. Of the 24.8M instructions of
  a warm start, 9.4M are SHA-256 as Valgrind runs it and 4.6M register the two
  modules' types. Keep the rule that no pre-existing, cache-directory or
  digest-selected native file is admitted.

  Owner: CLI and engine embedding.
- Retained RSC requests: the 1 ms goal is met, and against Node 24
  `--jitless` the sync request is ahead and the async request level
  ([runs](benchmark-archive.md#branch-hints-the-async-requests-extra-work-and-node-2026-11-16)).
  The published 2026-11-17 panel has Speed at 0.269/0.294 ms sync/async, Fast
  at 0.675/0.777 ms and Node 24 with its JIT at 0.166/0.178 ms (Speed 1.6×
  Node; [panel](benchmark-archive.md#react-server-components)). Remaining per-request
  cost, largest first, on the last attributed request (2,815,221 sync and
  3,046,837 async Callgrind instructions): register allocator spills and
  reloads (about 490K), read record hits (`cached_property_read`, 224K, now led
  by its frame prologue), the general Get (118K async),
  `computed_property_write` (113K), `for_in_advance` (45K), `hasOwnProperty.call`
  (34K), Promise species and construction in the async request (37K),
  `createElement`'s `arguments` cell (30K), about 440 runtime-builtin sites
  that copy a result into the completion before testing it, function
  environments at six objects each, and the `proxy_call` builtin call site
  (40K over 160 calls). Decide whether static read sites keep their inline
  own-slot read (about 17K instructions saved for 272 KB of P and 1.6 s of
  native preparation). The panel has no hardware counters or CPU isolation; a
  quiet-machine campaign would tighten it. The single-reference value ABI
  experiment stays rejected
  ([results](benchmark-archive.md#single-reference-value-experiment-2026-11-10)):
  measure conversion, classification and transport together before another
  representation change. Owner: RSC compiler/runtime.
- Profile-guided compilation: collection, the `.swprof` codec, admission and
  application are in and off by default
  ([contract](contracts/profile-guided-compilation.md)). Its first
  specialisation, inline read proofs at hot single-kind sites (S1), measured
  no-go on 2026-11-20: 37.7K of 2.79M sync and 38.5K of 3.02M async Callgrind
  instructions saved, against a threshold of 80K. Each inline guard costs
  nearly as much as the R entry proof it skips, and the 583 entry calls left
  are at mixed-kind sites. Computed appends (S2), profiled call targets (S3),
  arm hints (S4) and computed reads (S5) are unbuilt; cut the guard's own cost
  before building on S1. Owner: RSC compiler.
- Native preparation dominates a cold start (6.9 s for the RSC program under
  Speed on a busy machine; the backtracking allocator and the e-graph pass are
  the largest parts). The embedding API compiles serially although two jobs
  measured 1.7× faster: decide whether to enable parallel compilation and
  bound its memory. Fast's request-time deficit is its allocator (Fast about
  0.75 ms and 6.6 s to compile; optimization `None` with the backtracking
  allocator 0.33 ms and 8.7 s; Speed 0.31 to 0.39 ms and 9.5 s); the embedding
  API defaults to Speed while the CLI and Test262 keep Fast. Decide whether
  the CPU baseline stays x86-64 without SSE4.1. Owner: Engine native policy.
- Fresh entries cost about 0.05 ms before the program runs (Scriptc 0.03 ms;
  `integer.js` 135,512 instructions after ABI 82). Left: the pooled funcref
  table fill (about 31,000 instructions; decide between a chunked table and a
  faster null fill in the vendored runtime), Realm creation's remaining 7
  eager constructors and 39 prototypes, and the host's per-Store
  instantiation and Linker registration outside the timer (about 2.3M
  instructions) ([measurement](benchmark-archive.md#fresh-entries-and-compile-time-2026-11-17)).
  Owner: AOT runtime bootstrap.
- Runtime ABI 112 resolved the lazy P literal read overhead by publishing a
  contiguous eager prefix of code-read literals up to 256 UTF-16 units each,
  capped at 2,048 slots and 32,768 units in total. React Flight resolver call
  sites fell from 1,021 to 4 (3 to 0 in `js::ft`), with 97.0% of UTF-16
  units still lazy.
- Automatic builtin pruning retains all methods in selected families when
  callback argument types cannot rule out computed method names. Recover the
  numeric key proof through array callbacks on the stdin sorting fixture
  without losing dynamically named methods. [Sizes and controls](benchmarks.md#method-and-reproduction).
  Owner is WASI code generation.
- The WASI linker needs math host support for `build wasi --pruning full`.
  Full retention includes `Math.pow`, so even `const b=2; const a={get x(){return b;}}; print(a.x)`
  reaches the unsupported `scriptw_host.number_pow` import. Automatic and
  family pruning print `2`. Preserve the explicit rejection until every
  reachable operation can run. Owner is WASI code generation.
- The engine's `aot_gc_virtual_reservation` tests expose two differences
  with wtime at `dd42e74`. A null array access reports `BadSignature`
  instead of `NullReference`, and the default engine admits an image
  produced with a 1 GiB GC reservation. Both failures reproduce with the
  engine sources from `999ae6f23` linked against the current compiler
  dependencies. Owners are wtime trap reporting and image admission.
- Program size and compile time: program Wasm is about 68 bytes per source
  byte, the inference prepass lowers every body twice, and the lowering maps
  use `String` keys. Owner: AOT codegen and IR lowering.
- Focused situations (ABI 99, 2026-11-28): Speed is faster than V8 in 9 of 21
  (`1.16×` geomean) and behind in 12, led by `global-bound-deep` (`9.65×`),
  `frame-branches32`/`512` (`7.52×`/`5.89×`), `args-observed` (`6.39×`, down
  from `29×` and matching `args-unused` at `9.87` vs `9.81 µs`),
  `singleton-dispatch` (`5.21×`), `control-empty` (`1.04 µs` vs `0.22 µs`), and
  `typeof-dispatch` (`4.17×`); `for-in-wide` is `2.51×` faster than V8
  (`0.40×`) and React SSR is `0.592 ms` vs V8 `0.406 ms` (`1.46×`)
  ([situations](benchmark-archive.md#focused-performance-situations)). Owner: RSC
  compiler/runtime.
- Extend execution-deadline delivery beyond Linux x86-64 and rerun full
  pinned Test262 with deadlines enabled. Runtime ABI 111 added the
  [wasmparser loop classifier](../../crates/scriptw-aot-wasm/tests/structure_async/deadline_runtime_loops.rs),
  which checks that pure scalar loops in R have an audited owner, a conditional
  exit and a local update. [Deadline contract](contracts/execution-deadlines.md).
  Owner: Engine native policy.
- The active `wtime-aot` backend (`8029f2709`, `v0.1.20` + AArch64 GC/cdylib
  parity and Spectre teardown scrubbing) supersedes the proposed
  `call_indirect` table. A typed funcref `struct.get` compiles to one `mov`
  and `call_ref` dispatches in four instructions without an interned-table
  lookup or type check. `call_indirect` adds five memory loads, two `lfence`
  barriers and a canonical type check.
- Remeasure copying-collection cost on retained RSC Realms. The pinned
  `wtime-aot-host` (`8029f2709`) has a nursery, a card table, a minor collector,
  and persistent Old/Young WeakMap splitting. Repeat the
  [older host-side measurements](benchmark-archive.md#host-side-costs-2026-11-13)
  before estimating further collector gains.
  That host pools concurrency slots. The linear-memory virtual-address reuse
  assumed by [pooled_private_memory](../../crates/scriptw-engine/src/embedding/tests/pooled_private_memory.rs)
  requires host allocator support beyond that pool. Shared R/P canonical type
  metadata in `.swep` images likewise depends on `wtime-aot-host`. Owner:
  runtime value/storage representation and host collector.
- Adopting `wtime v0.1.21` (`3a91d069`, commits `2e2e7606b`–`3a91d069`) is
  blocked upstream because `2e2e7606b` rejects `StoreSnapshot` capture and
  `instantiate_prepared` whenever a Store contains a `SharedMemory` (breaking
  `EmbeddedRuntime::capture_snapshot` / `instantiate_from_snapshot` for all
  linked Scriptw runtimes, which import `scriptw.shared_memory`) and counts
  imported + defined memories against `max_memories_per_module(1)`. Upstream
  host support is needed for snapshots of Stores with exclusively-owned shared
  memory and for reporting null GC field access as `NullReference`.
- Standalone `scriptw-run` (`portable-native-only`) omits both raw packages,
  skips NativeHost emission and native compilation, and deduplicates all nine
  host Intl blobs (`9 → 0` duplicate host copies, Minimal Intl digest
  unchanged). Its stripped x86-64 release binary is ~53.2 MB (`.rodata`
  ~45.1 MB, including `SCRIPTW_RUNTIME_PORTABLE_NATIVE` at ~22.5 MB and
  ~22 MB of single-copy host Intl provider assets). Further runner size work
  requires compacting or lazily loading host Intl provider data while
  preserving the Minimal Intl identity. Owner: engine/Intl packaging.
- Reduce the current Fast gaps on `args-unused.js` and `frame-compact.js`. Measure remaining full Number conversions, classify rows during projection, preserve original payloads, and branch once to integer or existing Number loops. Carry conditional domains through call slots and exact Add/Sub bounds; retain fractions, negative zero, nonfinite values, overflow and fallback. Owner: scalar-call planning.
- Test amortizing `frame-compact.js` projection across its closed outer loop. Recount projection allocations and own-data probes on the current source, then prove intervening effects cannot invalidate rows before hoisting. Owner: scalar-call planning.
- Reduce cross-block value transport or establish a stronger spill-home compaction hypothesis. The isolated block-local prototype reduces current Fast `vn`/`ft` fixed frames 213,856→200,864 B / 85,664→81,696 B, but request medians move only −0.35% / −0.97% (sync/async). Keep the fork outside the product. The anonymous static census lacks named-function/module and dynamic-frequency attribution; precompiled Backtracking R is outside it. Preserve CFG lifetimes, explicit GC roots, debug locations, argument slots, alignment and move order. [Evidence](react-architecture-current.json). Owner: compiler backend/spill homes.
- Measure a guarded dictionary Set region for the same ordinary target/receiver. Existing own-data updates perform three lookups and construct four records after descriptor-edge reuse; these are source-path counts, not measured frequency. Reuse PreparedOrdinaryDefinition for one lookup and a live VALUE-edge update. Creation still needs its key/value, descriptor and entry records; admit it only after proving prototype absence. Preserve accessor/readonly/exotic fallback, snapshots, insertion order and deferred values. Measure eligible updates and creates separately before changing dictionary storage. Owner: ordinary object storage.

- Measure type classification and singleton dispatch after strict-pair period
  projection. Prefer private binding facts and existing semantic kernels before
  adding a general Value region. Preserve arithmetic order, input effects,
  invalidation, zero-trip state and complete fallback.
  Owner: AOT scalar-loop planning and value refinement.
- Measure Script function storage caused by analysis-wide arguments visibility.
  Establish a passing current SSR baseline before changing recovery. Preserve
  global records, eval/prelude modes, captures and arguments; Module-only lookup
  and cell authorities must remain scoped to Modules. Owner: IR storage planning.
- Expand strict read-only arguments snapshots only with complete observer proofs
  and measured gains. Length and index reads answer from the argument vector,
  the object is built when another use needs it, method calls on other
  receivers are admitted, and ABI 99 eliminates the 6-object activation cell on
  admitted `StrictArgumentsProjection` bodies via `captured_binding_hops`
  ([measurement](benchmark-archive.md#arguments-reads-and-instruction-attribution-2026-11-15)).
  Still refused: passing `arguments` to `apply`, and a `try` statement.
  Preserve actual count, the unchanged vector and complete fallback.
  Owner: arguments binding and source-call planning.
- Classify property-cache fallback families before widening coverage. Current source `9f2788b4af9f` request windows still count 2,548/2,698 cached-helper entries and 1,275/1,362 generic fallbacks (sync/async); other exits are not a hit count. Separate eligibility, cold/evicted sites, compact/dictionary receivers, computed/static keys, inherited and absent results. Preserve live guards and the complete exotic fallback. [Counters](react-architecture-current.json). Owner: ordinary object storage.
- Attribute StoredValue decoding and binding writes before another list-storage
  rewrite. Current sync requests still allocate 12,625 physical StoredValue records;
  the census does not identify origins or prove a representation change wins. Preserve deferred recipes, descriptor ownership
  tokens and full numeric semantics; measure total request time and allocation.
  Owner: runtime value/storage representation.
- Re-run fixed-yield width controls on the current source before attributing
  remaining for-in OwnKeys, descriptor and value-read costs. The existing width
  table and SVGs retain source `0ca455c47636` and are historical. Investigate a
  closed scalar loop region with actual ordinary/null-prototype guards before
  omitting visited tracking. Preserve Number arithmetic, head bindings, fallback
  progress, live descriptors, Proxy ordering and suspended cursors.
  Owner: AOT loop lowering and IR facts.
- Reduce duplicate descriptor snapshots on read-only packed-Array queries.
  Keep backing storage, values, attributes, holes and prototype behavior intact,
  with materialization retained for real writes. Measure repeated queries as well
  as isolated reads. The current physical census records 3,728 descriptor
  allocations per synchronous request; it does not attribute them to this path. Owner: AOT Array internal methods.
- Attribute the three remaining async Reflect definitions and remaining descriptor
  snapshots, name-to-slot selection and executed allocation after direct internal
  definition and private `[[GetOwnProperty]]` transport. Use the matched
  ordinary/JavaScript-function/native-constructor read situations and
  [sampled callers](react-attribution-current.json); preserve Proxy ordering,
  namespace TDZ, mapped arguments, typed arrays and execution Realm.
  Owner: AOT object operations.
- The Runtime ABI 112 audit found that hot literal and global read helpers
  already avoid unnecessary Completion packing. Both x86-64 `wtime` and
  Wasmtime Tail pass all five Completion lanes in registers. Measure repeated
  normal kind/target transport across Get, conversion and callbacks before
  testing a connected NormalValue/Throw region. Preserve StatementList,
  finally and resumable completions, Realm, activation, invocation-depth
  cleanup and arbitrary thrown values. Owner: AOT operation/call lowering.

- Move embedding-only benchmark hosts to Engine examples so emitter iterations
  do not rebuild the Test262-linked CLI library. Reuse native producer/consumer
  runs for retained RSC requests while measuring cold setup separately. Prefer
  the existing external emission target for public artifact acceptance checks;
  keep private unit checks at frozen qualification. Measure identical edits
  before claiming build savings. Owner: benchmark tools/runtime-image build.
- Reduce [current RSC Wasm and native expansion](react-architecture-current.json) and cold setup. Measure code, data and reachable-helper contribution to P and R separately; the [older encoded-byte breakdown](rsc-wasm-size-current.json) retains its recorded source. Keep raw Wasm, native image size, resident memory and request time separate. Owner: AOT codegen/native compilation.

- V8 execution and process-memory parity remain open. On 2026-11-17 Scriptw
  is faster than V8 in 7 of the 17 kernels and than Scriptc in 15
  ([panel](benchmark-archive.md#runtime-comparison)). The 2026-11-01 calibrated
  30-case [screen](performance-gaps-20261101.json) has no repeated wall/worker-CPU flags, but all
  30 peak-RSS checks regress by roughly 4.25–5.28 MiB. A zero-trip probe locates
  4.39 MiB of extra clean host-executable residency; anonymous memory differs
  by 2 KiB and native R backing residency is unchanged. On ABI 111, a live
  precompiled `scriptw run` reached 15,876 KiB VmHWM (5,664 KiB anonymous
  and 10,212 KiB file-backed). Matching `/proc/<pid>/smaps` and
  `/proc/<pid>/pagemap` to ELF symbols attributed the 5,992 KiB of resident
  `r-xp` pages to embedded precompiled R mapped from `.rodata` (1,860 KiB)
  and host `.text` (4,132 KiB). Fault-around brought in cold neighboring
  `scriptw_ir`, `scriptw_test262`, `wtime_validate` and `gimli` code.
  Measure linker section ordering or a separate lean runner on the original
  workloads. Owner: unassigned.
- Attribute remaining cold compiler emission before changing P type generation.
  The [catalog checkpoint](regexp-catalog-20261101.json) removes repeated ICU
  Script-range enumeration after the earlier executable-identity removal.
  An intrusive diagnostic still places about 55 ms in catalog construction
  inside about 75 ms of emission; those spans overlap. Ordinary P still collects
  its roughly 2-MiB compiler-owned pool. Exact-R sharing is a warm multi-program
  hypothesis; first population still admits and freezes that prefix.
  Owner: unassigned.
- Profile the remaining cold `run` cost for
  [runtime-free primitive programs](standalone-pool-20261101.json). The
  [literal checkpoint](literal-admission-20261101.json) uses passive UTF-16 data
  and 204–205-byte main bodies on its seven literal inputs, without compiler
  pools or linear memory. Exact completions retain the existing WasmGC representation.
  The [cache-identity checkpoint](cache-image-20261101.json) promoted full-image
  BLAKE3 after an ordinary CLI-only comparison; the default is now the loaded
  image's linker build ID, which reads no executable bytes (see process startup
  above). Attribute P lookup and Wasmtime loading before changing cache policy
  further; never substitute a source-only key. Measure cheap P
  regeneration separately: bypassing native caches can activate Cranelift and
  increase RSS. Earlier retained-object RSS rises and slow wall outliers still
  need attribution within their original cohorts.
  Broader programs and rooted snapshots still require R. Extending admission is
  separate correctness work, including numeric relation lowering distinctions.
  Owner: unassigned.
- Isolate dependency-heavy CLI benchmark examples from the product's Cargo graph.
  A combined CLI/example build activated Wasmtime async/component features and
  failed the RSS gate; the ordinary CLI passed with matching dependency features.
  Preserve host/target feature checks and source-bound native-scope reuse while
  measuring whether a separate benchmark crate reduces build duplication.
  Owner: unassigned.
- Reduce repeated Rust compilation across Cargo graphs using the
  [source-bound unit timings](regexp-catalog-20261101.json). The IR unit-test
  target took about 204 seconds, and its separate ordinary library took about
  149 seconds before integration linking. Measure feature/host-role duplication
  before choosing a smaller crate or different build invocation. Preserve
  complete current-source receipts and bounded verification. Owner: unassigned.
- Attribute the roughly 2.45 ms P loading span: cache lookup/read/digest,
  deserialization and type registration. Preserve the one-Module/64-MiB cap;
  counting two Modules as one bundle would bypass it. Measure precompiled R
  decode/digest and private-file writes separately from ordinary P loading.
  Intrinsic descriptor templates are a later hypothesis for the roughly 0.22 ms
  fresh-entry floor; the Realm share is not isolated;
  the [namespace experiment](deferred-namespaces-20261101.json) remains rejected.
  Owner: unassigned.
- Expand Module storage admission only with evidence. Real captures, observed
  arguments, lexical bindings, arrows, eval and non-simple/resumable protocols
  retain required storage. Preserve live exports, Realm-relative lookup,
  arguments snapshots, capture hops and source-name collisions. Owner: IR
  environment planning; measure each expansion with the focused programs.
- Host type metadata remains a separate hypothesis: demonstrate at least
  **256 KiB of avoidable retained ownership** before changing its decoding or
  registration. Phase deltas do not prove duplication or fault-around behavior.
  Preserve reflection, later programs and retained embedding access. Warm
  before-Store endpoints include prior executions and are not cold floors.
  Require a different measured hypothesis before revisiting the
  [8-MiB GC capacity probe](memory-gc-capacity-20261028.md); ordinary execution
  remains at 16 MiB. Owner: unassigned.
- Complete current-source default and optimized release acceptance. Historical
  complete all-feature coverage and later affected-target checkpoints establish
  only their recorded scopes and sources. Owner: unassigned.
- Finish retention, real serial/shard/resume checks, debug/release differential
  and robustness campaigns, supported-host reproducibility and calibrated
  performance acceptance. Preserve original IDs, budgets and failed receipts.
  Owner: unassigned.
- Complete the release gate's two fresh current-pin Wasm-AOT families and
  deterministic backlog generation. The [published full run](test262-current.md)
  is a complete measured baseline, not green acceptance or acceptance of every
  later compiler change. Owner: unassigned.
- The historical 5,365-case failure replay lacks its original aggregate input.
  Keep that replay blocked until the genuine input is available; do not synthesize
  a substitute or infer its results from newer runs. Owner: unassigned.
- Repair four pre-existing AOT bootstrap assertions: compact native metadata,
  deferred Error demand, intrinsic property-layout allocation and eager layout
  ownership. Three eager-inventory checks predate the Web API constructors
  (34 versus 24 constructors; 81 versus 61 layouts). Eager DOMException prototype
  initialization reads Error.prototype and forces the Error graph. Preserve
  DOMException inheritance while repairing that demand boundary and the inventory
  checks. All four remain failures. Owner: AOT runtime bootstrap recipes and
  their encoded-allocation assertions.
- Repair pinned Wasmtime's owned-reference downcast: `AnyRef::as_struct` can
  construct a LIFO `Rooted` from an `OwnedRooted` index. Collector tests use a
  scoped view after collection; that preserves their coverage without repairing
  the separate public API defect. Owner: unassigned.
- Five vendored `pagemap::tests::*` unit tests were reported failing on the
  cloud machine. No repository command runs them: Cargo refuses
  `cargo test -p wasmtime` because the vendored crate is not a workspace
  member and has dev-dependencies, so they cannot enter the
  `known-failures.tsv` ledger, whose rows libtest enforces. Cause: the tests
  expect never-populated pages to be reported unwritten, and the cloud
  machine's 6.18 kernel reports them `WRITTEN` (a `PAGEMAP_SCAN` probe of an
  anonymous mapping returns category `0x2` for its holes); the product scan
  does not depend on it (see the pagemap entry in the Wasmtime
  [patch notes](../../vendor/wasmtime-47.0.0/PATCHES.md#pooled-gc-heaps)).
  Owner: vendored Wasmtime patches (make the tests kernel-independent and
  runnable from the repository).
- The swapped-page reset of pooled Stores has no end-to-end run:
  `a_swapped_out_dirty_page_reads_zero_in_the_next_store` is `#[ignore]`d
  because it needs an active swap device, and the cloud machine has none and
  the verification wrapper requires `memory.swap.max = 0`. The reset's
  classification and region handling do run, on modelled kernel categories
  (`the_reset_releases_swapped_dirty_pages_and_zeroes_present_ones`); what
  only the ignored test covers is the kernel reporting a real swapped page as
  the model says. Owner: pooled-store runtime (a CI runner with a swap device
  or zram running this test).
- On an on-demand Engine, a Store's GC heap is bounded only by its 4 GiB
  reservation unless the embedder attaches a limiter (`limits_mut` holds the
  1 GiB cap); the private and shared memories carry the cap in their types and
  a pooled Engine caps the heap. Wasmtime has no on-demand GC heap maximum
  and the embedder owns the Store's limiter, so closing it needs either
  Scriptw-owned limiting in the embedding API or a vendored heap maximum.
  Owner: embedding API.
- String length limit residuals (`MAX_STRING_LENGTH`, [implementation
  limits](runtime-requirements.md#implementation-limits)): ABI 99 added
  `RangeError` guards to `JSON.stringify`, case mapping, `normalize`, URI /
  `escape`, `RegExp.escape`, `String.raw`, `TextDecoder.prototype.decode`,
  `Uint8Array` hex/base64, `Iterator.prototype.join`, `RegExp.prototype.toString`,
  and `Error.prototype.toString`. Remaining edge cases: `Array.prototype.join`
  keeps element Strings live beside the growing result (~6 B/unit), Intl
  formatting has no explicit pre-allocation length check, and the 1 GiB premise
  still requires an attached Store limiter on an on-demand Engine. Owner: string
  built-ins.
- Compile memory has no internal budget API yet, so an embedder compiling
  untrusted source must still run compilation under an OS memory limit (cgroup,
  `ulimit -v`, container). ABI 99 landed major compile-scalability fixes:
  O(1) lazy `FxHashMap` scope indexing and 3× compact boxed AST in vendored
  `boa_ast`/`boa_parser`, linear `regalloc2` `fastalloc`, COW/O(1) IR lowering
  flow-fact maps (`VarBindings`, `GlobalProperties`, `SharedScope`,
  `SharedValueMap`), upfront `lower_call` receiver materialization and
  `Arc`-backed `FiniteSourceValue` caching, compact R-owned template
  concatenation helpers (`StringConcatChecked` / `StringAppendValue`) with
  pure-String `ToString` omission, and statement-boundary function splitting
  (`emit/body_chunks.rs`). Still open: explicit compile memory budget API with
  typed error, backtracking-allocator peak memory on single un-splittable
  expressions, deep conditional (`? :`) nesting, and parser chain weights for
  remaining unsplit expression shapes. Owner: AOT codegen and native
  compilation.
- The frame-reload pass's budget is 64 known entries per reachable block on
  average; a function over it keeps all its loads, deterministically, and its
  Speed-policy cost is unmeasured (for example few blocks and many stack-map
  slots). Measure such a function and consider a debug-build record when the
  budget fires. Owner: native compilation (vendored Wasmtime translator).
- `annexB/language/function-code/block-decl-func-skip-arguments.js` (sloppy)
  fails in every Test262 run: it expects the implicit Arguments object after
  the block, while the pinned FunctionDeclarationInstantiation tests formal
  `paramNames` only, so the Annex B function copy replaces `arguments`; the
  unchanged staging test `block-scoped-functions-annex-b-arguments.js`
  expects that replacement and passes
  ([replay](failed-case-replay-20261021.md); Test262 #5113 and PR #5112,
  [status](../../test262/errata/proposals/upstream-status-20261021.md)). It
  is one of the four tracked disagreements. Resolve it with the Test262 pin
  that settles which reading the suite keeps. Owner: front end and lowering
  (Annex B function declarations).
- Correctness-batch review items left open, each with its reason: the cost of
  the native recursion guard on the hot path (an entry test in `proxy_call` and
  an eight-instruction bracket around each counted call) has no Callgrind or
  P/R size measurement yet, and the entry test could move to the native-call
  arm so that `return_call` entries into source bodies skip it (owner: emitter,
  measured with the RSC Callgrind tooling); `open_counted_calls` takes a raw
  global index rather than the `NativeRecursionDepthGlobal` newtype, which
  prevents no mistake while its one caller passes the schema's own global
  (the scope is now closed on an error return too); the bind limit counts
  bound functions and callable Proxies, but a user function whose `name`
  getter returns its target's name can still forward a growing name between
  binds, which is ordinary user allocation bounded by the String limit and the
  heap; and regular expressions nest at most 1,000 groups (and `v`-mode classes)
  where V8 compiles about 10,000 (the pattern parsers recurse per level; a
  deeper literal is a SyntaxError, a deeper pattern from any other source is
  left to the runtime compiler). The earlier
  compile memory figures of 9 to 14 GB were taken above the 4 GiB
  verification cap; the figures in the compile memory item were taken under
  it. Owners: emitter (first two), runtime built-ins (bind), front end
  (pattern nesting).
- BigInt multiplication, division and radix conversion are quadratic
  (schoolbook digits; conversion divides by the largest radix power per
  pass). Values near `MAX_BIGINT_BITS` are bounded but slow: squaring a
  2^26-bit value takes hours. `**` throws at once when its result provably
  exceeds the limit (the bound is at most e / 2^20 + e / 2^30 + 1 bits below
  the true size, and exact for a power-of-two base), so
  only a power whose result fits, or comes within that margin, computes for
  long; a work budget that refused a fitting result would be a RangeError the
  spec does not allow, so an embedder bounds the time with its execution
  deadline. V8 uses Karatsuba/Toom/FFT and divide-and-conquer conversion.
  Owner: BigInt arithmetic (performance, not correctness).
- The BigInt limit is counted in 32-bit digits (3,997,695) while values are
  stored in 64-bit limbs, so the limit is not one exact size: `1n << 127926238n`
  throws though its result fits, a value with an odd number of digits at the
  limit decodes to one digit more than the limit, so `x > 0n` and `-x` of
  `(1n << 63n) << 127926175n` throw, and working buffers reserve a digit of
  slack. Fix: define the limit once in limbs, size buffers by what the
  normalized result can reach and check the normalized length. Owner: BigInt
  arithmetic.
- Smaller runtime review items left open, each with its reason: an
  embedder's own `Module::new` on a parallel Engine still compiles on Rayon's
  global pool (Scriptw cannot route it; foreign-modules.md says so);
  `compilation_pool` caches a failed Rayon pool build for the process (the
  failure is a thread spawn refused by the OS, which a retry in the same
  process would most likely meet again, while retrying would let two callers
  race to build two pools; the cached error names the cause on every use);
  `EngineError` keeps `store_pool_limit_reached: bool` beside mutually
  exclusive `Option` fields (part of the typed error kinds decision);
  `default_compilation_jobs` keeps a `cfg!(test)` branch (the library's unit
  tests share one process and most configure one job explicitly; without it
  an unconfigured test would fix a CPU-derived count first and every later
  one-job request would be refused; integration tests use `SCRIPTW_JOBS`
  instead, and removing the branch waits on the test-harness change that
  gives every engine unit test an explicit job count); no test drops a pooled Store while a panic or trap
  unwinds out of a host call (the drop path is the same `Drop` that ordinary
  Store teardown runs and the pooled-store tests cover, and the trap case is
  covered by the interrupted-Store test; a panic through a host call needs a
  panicking host import that the product does not define, so the test needs
  a test-only import first); a killed `scriptw precompile`
  leaves its transaction file (removing files by a dead PID is not safe across
  PID namespaces). Owner: embedding API.
- Compiler review refactors not taken, each because it prevents no current
  mistake: `SpecOperationResultLocals::{Expression, Call}` as one struct,
  `ArgumentsProjectionRead::Index` carrying its key (26 sites), and an
  `Option<(projection, positional)>` pairing in the captured-call proof.
  Owner: emitter.
- The function completion kind is Normal at every normal program point, which
  is what licensed dropping the `set_completion_kind(Normal)` writes in
  `a9c732611`; it is still unchecked. A debug-only trap at `project` and at
  ExpressionStatement would change the bytes every debug build emits (and the
  exact emission fixtures CI runs in debug). An opt-in emission mode would
  change no default bytes, but it must reach the compiler as a compile option
  that the program cache key, the runtime-image build (R is emitted at build
  time) and the CLI cache all see, or a cached artifact silently drops or
  carries the checks; an environment switch read by the emitter does not.
  The better path is static: the code sink's GC local check shows a
  trace-based dataflow over a finished body is cheap, and the i32 fact flow
  already proves `Is(const)` for `i32.const; local.set`, so a completion-kind
  variant needs value sets through completion copies. Revisit when the next
  change removes completion writes. Owner: emitter completion protocol.
- Emitter batch E-2 carries over from E-1, each needing an R layout bump:
  E3c (release an `eqref` value local without its null store; the GC local
  write check must then cover `eqref`, so it lands after a debug-verifier
  Test262 sweep has run over E-1), E4 (bind immutable struct fields read in
  dominated blocks once: P about 6K and R about 11K reads, `StringValue`
  code units the largest), R hot-callee renumbering below index 128 (about
  80 KB) and R's 15 duplicate bodies (14.9 KB, needs index aliasing in
  `function_layout.rs`). Measured E-1 results are in
  [benchmarks](benchmark-archive.md#emitter-batch-e-1-2026-11-21). Owner: emitter.
- E-1 verification scope (the batch review's M2). Before E-1 landed, the
  debug-verifier Test262 run covered 30 directories through
  `built-ins/Proxy` (12,267 cases, no Bug or Crash). Not yet run with the
  verifier: `built-ins/{TypedArray, TypedArrayConstructors, Array, Object,
  Promise, RegExp, String, DataView, Function}` and
  `language/{statements,expressions}/class`; precompiled-consumer
  `end_to_end`; a full release `report-all` compared per case with the
  2026-11-18 publication. Owner: emitter (batch E-1 follow-up).
- Dist recipe residuals, each with its reason: no committed command compares a
  dist binary's outputs with release (the identity gate; until one exists,
  CONTRIBUTING asks for a manual comparison); the committed `pgo` mode has not
  completed end to end (the measured binary came from hand-resumed scripts);
  no CI job builds `--features jemalloc` or `--profile dist` (the recipe is
  local-only); `SCRIPTW_DIST_TARGET_DIR` refuses only this checkout's paths,
  not another checkout's target or an inherited `CARGO_TARGET_DIR` (the only
  deletion there is that directory's `--target` units); the lock descriptors
  are inherited by daemons a build starts (an sccache server would hold the
  lock after the run); `--check` creates the directories and lock files it
  validates and checks none of the pgo training inputs but `rsc.js`;
  `CARGO_PROFILE_*` overrides are neither refused nor recorded; and in a
  shared checkout `target/release/examples/compiler_precompiled_baseline`
  may still be the jemalloc build verification left there on 2026-11-20
  (`rsc_baseline` was rebuilt with default features on 2026-11-21): check
  for `_rjem_malloc` and rebuild with default features before a
  measurement. Owner: release engineering (dist recipe).

## Conformance boundaries

Keep the four original upstream disagreements counted as failures. Their exact
cases and reasons remain in [the failure record](failed-case-replay-20261021.md)
and [upstream tracking](../../test262/errata/proposals/upstream-status-20261021.md).
Local fixture/specification proposals do not alter original results or authorize
upstream posting. Fake suites, selected replays and full pinned families remain
separate evidence.

Wasm is the sole product compilation target. Dynamic source cases requiring a
parser/interpreter inside emitted Wasm remain explicit unsupported AOT cases;
the native-host path does not establish standalone support. See
[runtime requirements](runtime-requirements.md).

Completed maintenance work and dated implementation receipts remain evidence,
not additional release gates. Open acceptance criteria survive removal of old
handoff documents and speculative checklists.
