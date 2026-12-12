# Declared foreign modules and retained embedding

The initial numerical milestone of [issue #54](https://github.com/mewhhaha/scriptw/issues/54) has the
[historical verified checkpoint below](#verified-checkpoint-2026-10-24). ABI v2 extends
that boundary with lossless transfer, retained exports and async host settlement.
This boundary targets the pinned experimental
Wasmtime GC/reference/EH capability set used by Scriptw's single Wasm backend.

An embedder can declare `dd:host` as a JavaScript module exporting `add`, backed
by a Wasm import `dd` / `add` with `(f64, f64) -> f64`. The JavaScript program is
ordinary module source:

```js
import { add } from "dd:host";
print(add(20, 22));
```

The compiler does not discover functions from a Linker, filesystem, global
object or closure table. Compilation receives a validated
`CompileOptions::foreign_modules` registry, separate from `HostSurfacePolicy`
and the closed builtin catalog. An empty registry preserves the ordinary
compiler and module-loading behavior.

## Declarations and transfer ABI v2

`scriptw_ir::foreign` exposes the validated declaration types:

```rust
let registry = ForeignModuleRegistry::new(vec![
    ForeignModuleDeclaration::new("dd:host", vec![
        ForeignFunctionDeclaration::new(
            "add", "dd", "add",
            vec![ForeignValueType::Number, ForeignValueType::Number],
            ForeignResultType::Number,
        )?,
    ])?,
])?;
```

Parameters accept strict JavaScript Numbers. Each wrapper evaluates its
parameter reads in order, validates every required argument before entering
the host, and passes the exact Number payload as Wasm `f64`. Missing arguments
and non-Numbers throw `TypeError`; no `ToNumber`, `valueOf` or `toString` runs.
Extra JavaScript arguments retain their normal evaluation and abrupt effects,
then are ignored by the declared native signature. The receiver is ignored.
`NaN`, infinities and negative zero remain Numbers rather than sentinel values.
Results may be Number, StringUtf16, Bytes, or `ForeignResultType::Void` (`undefined`). Synchronous functions can also return a `SharedBuffer` backed by a native shared Wasm memory, or a `MemoryBuffer` backed by a private Wasm memory view. JavaScript and Wasm see each other's writes. On successful growth a private view detaches, while a shared view retains its original byte length. Native views require the wtime host on Linux.
String and byte arguments follow the strict contracts below.

Registry construction rejects duplicate module specifiers, duplicate export
names and duplicate or conflicting native module/name pairs. Names must be
nonempty and contain no NUL. A module declares at least one function. Native
namespaces `scriptw_host`, `scriptw_runtime` and `scriptw_foreign` are reserved.
The closed enums represent supported value types and synchronous/asynchronous
mode. Unsupported types, modes and ABI versions are rejected at admission.

`to_normalized_json` emits deterministic, sorted declaration bytes carrying ABI
version 2 and optional expected-error authority. `from_normalized_json` validates
the closed schema and requires those exact canonical bytes, including rejecting
unknown fields and noncanonical duplicate-key spellings. This API decodes
artifact requirements; it is not a permissive JSON configuration loader.

Foreign ABI v2 and private runtime ABI 37 are checked at artifact admission.
Older Portable bundles and native images must be rebuilt. Runtime ABI 37 adds
an eager-constructor allocation helper; foreign call signatures follow ABI v2.

## Reuse compiled functions in fresh Stores

A Cargo NativeHost embedder can keep a deployment's compiled dynamic
functions in a `NativeFunctionArtifacts` collection. Create a collection
with `NativeFunctionArtifacts::default()` for each deployment generation.
After initializing the validation Store, call
`WasmStoreState::use_native_function_artifacts(artifacts.clone())` before
loading the worker. Loading the worker fills the collection through ordinary
native `Function` and `AsyncFunction` compilation. Seal it with
`artifacts.seal()` after successful validation.

Keep the sealed collection with the deployment. Initialize each fresh
NativeHost Store on the same Engine and admitted runtime, then attach the
same collection before loading the worker in that Store. A matching request
uses the retained native module and initializer data. The Store binds its
own imports and evaluates the worker with its own Realm, closures and
heap. Exact constructor arguments, policy and runtime ownership determine
matches. Callers with different source or with an entry outside the collection's
budget follow ordinary compilation.

The collection currently charges up to 32 MiB per deployment and
128 MiB across deployments. It stays live as long as the application owns
it. Drop the generation's collection when the deployment retires. A new
process needs to collect artifacts again.

DD's measured raw-source integration is commit
`3e954a69f591e6f85241976c86f73697a19d1132`. It carries the collection from
the validation Store through the worker pool to each isolate launch. Enable
`SCRIPTW_LOWER_TRACE=1` and `SCRIPTW_NATIVE_SOURCE_TRACE=1` to verify a fresh
isolate. For the worker's function constructor, its request trace should show
`deployment_compiled_module=hit` and omit the `parse_lower` phase.
[Revisions and Flight benchmark](../benchmarks.md#dd-react-flight-deployment-and-first-request)

DD's `dd deploy <name> <file>` command now packages JavaScript as a precompiled
worker by default. DD prepares that bundle on the server and loads its compiled
modules into each isolate. Use the collection API in raw-source embeddings
that still load their workers through a function constructor.

## Precompiled execution

`EmbeddedRuntime::precompile` prepares an opaque `PrecompiledEmbeddedProgram`
from Portable P compiled by wtime. It retains the raw Wasm for inspection, the
serialized native program, and the optional Cargo Minimal Portable R key.
`EmbeddedRuntime::precompile_native_only` performs the same producer checks and
omits raw Wasm from the persisted image. Its `program_wasm()` accessor returns an
empty slice. Both formats load without a source compiler. Both require the same
compiler build, runtime identity, and CPU features as their producer.
Linked custom profiles and NativeHost programs are rejected.

`precompile --policy size` emits compact Portable Wasm using the shared ECMAScript
runtime for generic static property access paths outside loops. Loop accesses and
profile-guided read specializations can still use inline fast paths. Worker source
and its JavaScript dependencies compile together as one program. The size policy
uses the normal speed-oriented native compiler and can also use build-time
`wasm-opt`. Embedders can request the same emission with `Engine::emit_wasm_compact`.

`precompile --size-optimizer PATH` opts in to Binaryen's build-time Wasm size
passes. Use a trusted Binaryen `wasm-opt` executable with the Wasm GC and
exception handling features. The current benchmark uses Binaryen 133. Scriptw
validates the optimizer's output and checks its typed exports, surviving imports,
and deployment metadata before compiling it. The separate compiler input omits
sections keyed to the original instruction layout. A full precompiled image
retains the canonical portable Wasm and its literal relocations for inspection
or template extraction. `--native-only` omits that portable view.

Persist `PrecompiledEmbeddedProgram::as_bytes()` only with a trusted native-image
producer. `PrecompiledEmbeddedProgram::from_bytes` is unsafe: the native payload
must be the unchanged native serialization produced from the validated canonical P
or its checked size-optimized view, with matching compiler/runtime identity.
Bounded framing, source fingerprints and checksums
detect damage; they do not establish native-code provenance.

The CLI reads a trusted image into one owned allocation. The native module
shares that allocation with `PrecompiledEmbeddedProgram::from_vec` for its
lifetime, including the raw P and envelope. File-backed embedders can use
`from_file` on an immutable deployed inode. The wtime Store ABI 3 calling
convention requires rebuilding native images produced with Store ABI 2.

For deployments that authenticate images before starting workers, Linux embedders
can also use `PrecompiledEmbeddedProgram::from_fs_verity`. The deployment
authority enables SHA-256 fs-verity, verifies the exact sealed file as trusted
producer output, and publishes its fs-verity digest in authenticated deployment
metadata. The worker passes that digest and the open file. Scriptw checks the
digest on the retained descriptor and applies its normal framing and compatibility
checks. Linux verifies file pages when they are read. This avoids a full-file
BLAKE3 scan in each worker process. [Linux fs-verity documentation](https://docs.kernel.org/filesystems/fsverity.html)

On Btrfs with Linux 6.15 or later, a deployment can compress the native file
before sealing it. Stage a fresh copy on the deployment filesystem and apply
the level to that copy. The commands below write an uncompressed staging copy
first so that the defragment pass can apply the selected level.

```sh
staged=$(mktemp ./worker.XXXXXXXX)
chattr +m "$staged"
cat app.swep >"$staged"
sync -d "$staged"
chattr -m "$staged"
btrfs filesystem defragment -f -czstd --level 15 "$staged"
cmp app.swep "$staged"
```

Enable fs-verity and authenticate the staged inode before publishing it. The
file's logical bytes and the Scriptw loader are the same. Btrfs decompresses
file extents as they are read, and the OS can share the decoded pages between
processes. [Btrfs defragment options](https://btrfs.readthedocs.io/en/stable/btrfs-filesystem.html#man-filesystem-cmd-defragment)

### Prefetch a sealed native image

Profile file offsets in the executable and read-only data mappings of the
final native image. Use representative startup and first requests. Group the
sampled offsets into ranges of bytes relative to the start of the file. Bind
the ranges to the expected fs-verity digest in trusted deployment metadata.
Cap the end of the last range at the logical file length when it comes from
a page trace. A new image has a new layout and needs its own profile.

Use `NativeImagePrefetch::new(expected_digest, ranges)` with a vector of
`Range<u64>` values, then pass the plan and the deployment file to
`PrecompiledEmbeddedProgram::from_fs_verity_with_prefetch`. Scriptw verifies
the descriptor's digest and bounds before asking Linux to read those
ranges. Usual verified demand paging serves pages reached on other requests.

### Attach and run the image

Configure a fresh Wasmtime Engine with `configure_precompiled_wasm_runtime`,
then attach the admitted image using `EmbeddedRuntime::from_precompiled`.
For standard host bindings, call `EmbeddedRuntime::prepare_standard` once and
reuse its plan to instantiate fresh Stores created with that runtime's
`new_state`. The Store owns its memory, guest instances and execution controls.
Use the caller-owned Linker flow for foreign imports.

**Precompile first in production.** Compiling at boot spends seconds of
Cranelift time and the compiler's peak memory in every server process; a
precompiled image moves both to deployment. Produce the image once with the
same Scriptw build the server links:

```sh
scriptw [--jobs N] precompile [--policy speed|fast|size] [--native-only] [--module] \
  [--size-optimizer PATH] app.mjs -o app.swep
scriptw run app.swep
```

It compiles the JavaScript to Portable Wasm and calls `EmbeddedRuntime::precompile`
on an Engine from `configure_wasm_runtime` (default policy `speed`; `.mjs` or
`--module` selects the module goal, as for `run`). `scriptw run app.swep` executes a
trusted `.swep` image directly through the compiler-disabled Wasmtime path
(`PrecompiledEmbeddedProgram::from_file`, `configure_precompiled_wasm_runtime`,
`EmbeddedRuntime::from_precompiled`, with the 1 GiB Store memory limiter attached),
rejecting compile-time options (`--execution-backend spec`, `--module`, `--intl-*`,
and non-default `--host-surface`) that were baked at `scriptw precompile` time. It writes a synced temporary
sibling (named with the process id and a random suffix, so one a killed run
left never blocks a later run) without write bits, as readable as the umask
allows (0444 under umask 022, 0400 under 077), and renames it over the output,
so a reader sees the old or the complete new image, never a partial one. The server reads the file, calls
the unsafe `PrecompiledEmbeddedProgram::from_bytes`, configures its Engine with
`configure_precompiled_wasm_runtime` and calls `EmbeddedRuntime::from_precompiled`;
it needs no JavaScript or Wasm compiler. An image loads only under the same
Scriptw build: the Cargo Minimal Portable runtime key, the compiler source
fingerprint and the Wasmtime configuration must match, and the server's CPU must
support every CPU feature the producing host enabled (produce on the deployment
CPU type). Minimal Intl is required. Loading stays `unsafe`: the SHA-256 and
framing checks detect damage, not tampering, so let only the deployment principal
write the image and the server principal only read it. The file mode does not
stop replacement: renaming over the image needs only write access to its
directory, so the directory, not the mode, is the trust boundary.

On the RSC bundle (`rsc_baseline`, two CPUs, medians of three), loading a Speed
image and serving the first request took 0.142 s and peaked at 45 MiB, against
7.47 s and 259 MiB when the process compiled the emitted Wasm at boot with one
job; under Fast, 0.189 s and 74 MiB against 4.61 s and 248 MiB. Precompiling
the Speed image took 4.9 s with two jobs and produced 16.5 MB.

The opaque precompiled owner reuses its actual producer's successful Wasm body
validation. Recovery from external bytes is unsafe and requires the unchanged
precompile output with exact raw/native correspondence; checksums alone do not
establish that provenance. Consumers still admit Portable, linkage and foreign
ABI metadata and check native compatibility with the destination Engine. Safe
raw-Wasm compilation retains complete validation.
The native compiler stays disabled. P requirements, Portable capability, inert
initialization, runtime key and Wasmtime native compatibility are checked before
instantiation. R uses this Cargo build's admitted image; missing or incompatible
native images fail without compiling a replacement. The normal embedding
Store, Linker, foreign calls, retained roots and async settlement remain in use.
These images are host-specific Wasmtime caches of compiled Wasm; Portable Wasm
bundles retain their existing format and role.

The opt-in `runtime_precompiled` CLI example separates a producer process from
one fresh execution process per workload. Its record retains load/decode costs,
sampled load RSS, fresh-Store execution endpoints and GC capacity. It is a
separate diagnostic and contributes no cases to the ordinary Scriptw/V8 graph.

## Modules and first-class functions

The registry loader resolves exact declared specifiers before its fallback
loader, including when filesystem loading is disabled. Foreign modules accept
unattributed ordinary module requests. Missing modules or exports retain clear
compile/link rejections. A complete embedded catalog can add declared native
targets without filesystem access; conflicting explicit embedded resolutions
are rejected rather than silently changing authority.

Foreign modules use normal module environments, namespace bindings and
evaluation. Their compiler-owned scaffold goes through parsing, module linking
and lowering. Retained provenance replaces only the declared wrappers' exact
return operations with `ForeignCall` IR. Matching user identifiers or source
text cannot mint that operation or authorize a native import.

Each export is a strict, nonconstructable ordinary callable. Its `name` is the
declared JavaScript export and its `length` is the required parameter count.
`Function.prototype.toString` reports a native function representation, not the
private scaffold. Imports and aliases remain first-class function values:
closures, regular function arguments, `call`, `apply` and `bind` follow the
existing JavaScript call machinery. `new` rejects the call-only wrapper.

Compilation declarations are available authority. P retains only linked
foreign modules, so an unrelated declaration does not force a native import.
The normalized available registry participates in compilation cache identity;
the normalized linked requirements and ABI version persist in P metadata and
portable bundles. Source-free artifact loading validates those requirements
and actual import signatures without retaining compiler-process Rust closures.

Foreign imports, signatures and wrappers belong to P. The program index plan
places native imports after common host and imported R functions, before
program definitions. R's bytes, own indices and export names do not acquire an
application's foreign capabilities. Distinct function-index types prevent a
native import rank from being used as a runtime or program definition index.

## Embedder-owned Wasmtime instances

Rust callers must resolve the same Wasmtime crate instance as Scriptw. The
workspace pins version 47.0.0 and supplies its checked dependency patches in
[Cargo.toml](../../../Cargo.toml). An external Cargo workspace must apply that
patch set with paths pointing to this checkout; dependency patches are owned
by the top-level Cargo workspace. The runnable example uses that pinned setup.

`configure_wasm_runtime(&mut Config, NativeCompilationPolicy, CompilationJobs)`
replaces the supplied configuration with Scriptw's required capabilities and the chosen
native policy, which always sets Cranelift's optimization level and register
allocator together. `NativeCompilationPolicy::default()` is `Speed`
(`OptLevel::Speed`, backtracking allocator): a program compiled once and run
many times in retained Realms. `Fast` (`OptLevel::None`, single-pass) compiles
quickest and suits one-shot runs. In the README's dated RSC panel
(2026-11-17, [details](../benchmark-archive.md#react-server-components)) a retained
sync request took 0.269 ms under `Speed` against 0.675 ms under `Fast`, for
6.7 s of native preparation against 4.2 s. Apply fuel and interruption
settings **after** this call. The embedder then creates its
Wasmtime `Engine` and calls
`EmbeddedRuntime::compile(&engine, &artifact)` to admit Portable P and R plus
their persisted foreign requirements.

Native compilation runs on one bounded, process-wide pool of `CompilationJobs`
threads. `configure_compilation_jobs(n)` chooses the count before the first
compilation and returns the validated `CompilationJobs`; the first choice in a
process wins, and a later different request is refused. Without it,
`CompilationJobs::current()` fixes the default: a positive `SCRIPTW_JOBS`,
otherwise two jobs (one on a single-CPU machine, counting affinity and CPU
quotas). The Scriptw CLI keeps its own default of half the CPUs.
`configure_wasm_runtime` turns Wasmtime's parallel compilation on exactly when
the count exceeds one, and `EmbeddedRuntime::compile` and `precompile` refuse an
Engine whose flag disagrees: a parallel Engine compiling outside the pool would
use Rayon's global pool, one thread per CPU. The embedder's own
`wasmtime::Module::new` on such an Engine (a WASI adapter, a foreign Wasm
module) does compile on that global pool; Scriptw cannot route it. Each extra
job costs memory, and there is no byte-valued cap because Cranelift cannot
enforce one. On the RSC
bundle with two CPUs (medians of three), a second job cut native preparation
from 7.61 to 4.07 s under `Speed` and from 4.77 to 2.42 s under `Fast`, and
raised the compiling process's peak from 257 to 415 MiB and from 250 to 361
MiB. Bound memory with the job count and the process's cgroup or resource
limit. Serial and parallel compilation produce byte-identical precompiled
images.

`EmbeddedRuntime::new_state(realm, user_data)` creates opaque Scriptw state with
typed embedder data. The caller owns the `Store`, `Linker`, resource limiter,
fuel policy and any [execution deadline](execution-deadlines.md). The state
carries `StoreLimits` at the 1 GiB Store cap; attach them with
`store.limiter(|state| state.limits_mut())` or install another limiter.
Scriptw's private and shared memories carry the cap in their types, but on an
on-demand Engine without a limiter the Store's GC heap is bounded only by its
4 GiB reservation (a pooled Engine caps it at 1 GiB). `register` installs the
checked Scriptw host functions/resources and any explicitly declared error
tag. The embedder adds
its own ordinary `linker.func_wrap("dd", "add", ...)` implementation.
`instantiate` checks required native function types before R/P initialization.
`EmbeddedInstance::initialize(&mut self, store)` executes entry once and retains
the instance. It returns `EmbeddedEvaluation::Pending` for suspended top-level
await, or `Settled(JsCompletion)` for a normal completion or JavaScript throw.
Repeating initialization is rejected. `evaluate` remains a consuming convenience
for synchronously completing entry and diagnostic output.

Synchronous operations temporarily borrow the Store on Scriptw's scoped stack
thread and join before returning. Host callbacks execute there; Store data is
owned and `Send`. Async workers carry owned data and a completion handle only.
The embedder borrows the Store again to pump settlements; no Store borrow or GC
reference crosses an await, and Scriptw does not impose an async executor.

Host closures can use checked `user_data::<T>()` and `user_data_mut::<T>()`
downcasts on the current Store's state. Separate Stores retain separate host
data and Wasm Realms. Immutable compiled modules can be reused without pooling
mutable Stores or exposing Scriptw's private GC object layout. The runnable
examples are [foreign_modules.rs](../../../crates/scriptw-engine/examples/foreign_modules.rs)
and [retained_embedding.rs](../../../crates/scriptw-engine/examples/retained_embedding.rs).

Expected host-operation failures require explicit registry-global authority:
`registry.with_error_tag(ForeignErrorTag::code_v1())`. The `code_v1` error protocol imports only the
fixed `scriptw_foreign` / `error_v1` Wasm exception tag with one `i32` payload.
`throw_foreign_error(caller, code)` throws that actual declared exception. The
wrapper catches only that tag and produces a catchable JavaScript `Error` with
the numerical `.code`. Ordinary host errors and Wasm traps remain fatal traps;
they are not converted into successful results or catchable operation errors.
Without the tag declaration, no expected-error tag is imported or registered.

## Pooled stores

An embedder that creates a fresh Store per request can make its Engine take
GC heaps from a pool: `pool.engine(&config)` creates the Engine from a
complete Config (after `configure_wasm_runtime` or
`configure_precompiled_wasm_runtime`, which replace the whole configuration,
and any later settings). The pool is applied as the Engine is created, so no
configuration call can drop it. `PooledStores::new(max_concurrent, keep_resident_bytes)`
validates the policy once: 1 to 1,024 concurrent Stores, and up to 16 MiB (the
GC heap's initial size, in 64 KiB units) of each returned heap's dirty pages
kept resident and zeroed for the next Store; `PooledStores::sequential()` is
one Store at a time keeping 16 MiB. Pooling is off unless configured. Each first
touch of an on-demand heap page faults (about 1–1.4 µs on the measured host),
so a pooled heap removes most of a short entry's faults; see the
[measurements](../benchmark-archive.md#pooled-gc-heaps-2026-11-19).

The call also returns how the host resets a heap (`pool.reset()` says the
same). With Linux's `PAGEMAP_SCAN` (6.7 and later) only dirty pages are
zeroed (`KeepDirtyPagesResident`); a dirty page that is swapped out or being
migrated when its Store drops is released instead, so the next Store reads
zeros either way. Without it,
keeping 16 MiB would zero all of it at every drop, so the pool releases every
page instead (`ReleaseAll`) and only reuses mappings. Creating a Store beyond
the pool's capacity fails at `instantiate` with an error whose
`is_store_pool_limit_reached()` is true; nothing falls back to on-demand
allocation, and dropping a Store frees its slot. The same error reports a
Store that needs more than its share of the pool (2 core instances, 3
memories with its GC heap, 2 tables, one GC heap and one stack) while the
others use theirs. It succeeds while enough other Stores leave room, and a
drop can make that room; it fails even alone only when it needs more than the
whole pool (with `max_concurrent = 1`, more than its share). Each pooled
memory and GC heap is also capped by the pool's `max_memory_size` (the 1 GiB
Store cap). At most `max_concurrent ×
keep_resident_bytes` stay resident, and each concurrent Store reserves about
12 GiB of address space while the Engine lives. Store limits, the null guard
and [execution deadlines](execution-deadlines.md) apply unchanged on a reused
heap. Scriptw state, Realms and host data are never pooled; only Wasmtime's
heap memory is. Scriptw's own `run`, Test262 workers and retained hosts use
on-demand allocation; the precompiled panel consumers use
`PooledStores::sequential()`, and so does their benchmark-only WASI adapter,
whose non-GC program takes one slot for the linear memory it defines, under the
same keep-resident reset.

## Lossless string and byte transfer

`ForeignValueType::StringUtf16` accepts primitive JavaScript strings and transfers
all UTF-16 units, including NUL, astral pairs and lone surrogates. Wasm imports
receive a non-null packed-u16 GC array. The compiler widens
Latin-1 strings and copies UTF-16 slices directly into that array, avoiding
an intermediate array. Each direction takes a private copy so a retained or
mutable transfer array cannot change a JavaScript string. Owned Rust callbacks
receive a separate `ForeignValue::StringUtf16(Vec<u16>)`. The embedder decides
whether to convert it to a UTF-8 `String`.

`ForeignValueType::Bytes` accepts attached, in-bounds Uint8Array values. It
respects subarray offsets and current fixed/tracking lengths, including
resizable and shared backing. Shared memory is read element by element; the
copy is not an atomic snapshot of concurrent writes. Detached/out-of-bounds
views, proxies and other element types reject without coercion or host entry.
Wasm imports receive non-null packed-u8 GC arrays. Returned bytes become fresh,
mutable, fixed Uint8Array values in the execution Realm.

`EmbeddedRuntime::register_foreign` adapts callbacks over owned `ForeignValue`s
using the compiled import's exact canonical GC types. The callback receives
`&mut Caller<WasmStoreState>` and owned arguments; its result must match the
declaration or execution fails with a host error. Allocation sizes are checked
against Wasm32 and use fallible host allocation. Numeric-only imports can still
use ordinary `Linker::func_wrap`.

`EmbeddedRuntime::register_foreign_borrowed` uses the same declaration and Store
authority. Its `ForeignArguments` can inspect string and byte lengths before
allocating host storage. `with_utf16` lends a string's exact code units only
for the duration of the reader callback. `copy_bytes` takes an owned copy
on demand. Release the borrowed code units before executing guest code or
changing the caller's Store.

## Retained exports and invocation

After successful entry, `get_export(store, name)` reads the live module binding.
`get_export_utf16` accepts a UTF-16 lookup key; module export names follow the
ECMAScript requirement for well-formed Unicode.
`get_property(store, target, utf16_key)` performs ordinary JavaScript Get,
including getters and Proxy traps. `call(store, callable, receiver, arguments)`
uses the compiler runtime's ordinary callable/Proxy dispatch, preserving bound
functions, receivers, Realm entry, source-depth checks and exceptions. Omit the
receiver for `undefined`; pass the default exported object when calling one of
its methods.

`call_with_host_arguments` applies the same invocation rules. It constructs
scalars, strings, and mutable byte arrays from borrowed host data in the
call's guarded stack and root scope. A retained `HostArgument::Value` keeps
its JavaScript identity and must belong to the caller's Store. Current
program images copy the bytes into the final private ArrayBuffer backing
and keep its logical length separate from zeroed allocator padding.

`JsValue` retains exact GC identity using RAII roots. Cloning a handle retains
the same object. Every reference operation checks Store authority before any
Wasmtime access, so values/instances cannot cross Stores accidentally. Dropping
handles releases roots. `JsCompletion::{Normal,Throw}` preserves JavaScript
exceptions as retained values; unrelated host failures and native traps remain
`EngineError`s. `value` creates numbers, undefined, strings and bytes from owned
host data; `to_utf16` and `to_bytes` copy data back without JS coercion.

For a Portable application using Scriptw's standard imports, an embedder can
initialize one instance and pass retained request handlers to `capture_snapshot`.
`EmbeddedRuntime::instantiate_from_snapshot(realm, user_data, &snapshot)`
creates a fresh Store and returns its instance and restored handlers. Request
handlers use that Store's host hooks, clock and user data. Guest state starts
at the capture point, including timestamps, random values and other data
already computed by top-level JavaScript. Choose a capture point with state
appropriate to every recipient of the snapshot. Embedders with custom Linker
definitions or dynamic modules can use `EmbeddedInstance::restore_snapshot`
after constructing their destination linkage.

## Asynchronous host settlement

Declare a function with `ForeignFunctionDeclaration::new_async`; its declared
result is the eventual fulfillment type. The wrapper first evaluates and
strictly validates arguments, creates an intrinsic Promise capability, and
passes its resolving functions as two additional non-null eqref Wasm imports.
The host import itself returns no Wasm result. The JavaScript call returns an
actual Promise, with the existing runtime's resolving and reaction semantics.

`register_async_foreign` supplies owned arguments and a nonclone
`ForeignCompleter`. Move that handle into host work; `resolve`, `reject` or
`cancel` consumes it. Dropping it schedules cancellation. Fulfillment validates
the declared type; rejection can carry any supported owned foreign value.
No GC references enter the worker. Pending resolver roots stay in the Store;
a completion after Store drop reports closed authority. Cancellation rejects
with an ordinary JavaScript Error whose message is `Host operation cancelled`.
Async byte values and cancellation errors use the operation's defining Realm,
including operations originating in a ShadowRealm.

`instance.pump(store)` delivers a finite FIFO batch without waiting for I/O,
invokes the real resolving functions, drains JavaScript jobs, and updates the
entry top-level-await checkpoint. Work started by those jobs belongs to a later
pump. `pending_host_operations` exposes outstanding host requests. The host
controls scheduling, deadlines and resource limits. A pump failure makes the
Store unusable for further execution rather than losing detached settlements
and leaving a reusable instance with permanently pending Promises.
`promise_state` adopts and
inspects a returned intrinsic Promise as Pending, Fulfilled or Rejected; exact
settled values remain retained. Ordinary JavaScript rejection handling and
unhandled-rejection policy still apply at checkpoints. Checkpoints also poll
ready `Atomics.waitAsync` notifications and timeouts without waiting for a
pending waiter.

This supplies the Scriptw-side gates for replacing a V8 embedding. The
consumer still needs integration tests for its particular Wasmtime configuration,
web APIs, I/O cancellation and request lifecycle; it does not imply that every
V8 or web-platform API exists in Scriptw.

## Retained-embedding checkpoint, 2026-10-25

The [verified retained-embedding checkpoint](../embedding-bridge-20261024.md)
records **5,700 native checks across 23 complete targets**, both standalone
examples, and **980 successes / 984 selected pinned Test262 executions** with
the same four known failures. It includes exact inventories, refresh commands,
source and executable identities, and resource receipts. This extends the
historical numeric-only checkpoint below; full-suite and performance charts
keep their original measured compilers.

## Verified checkpoint, 2026-10-24

Source `559151e323dfba7a85d046dc0e1394d83798df69` passed **5,662 native checks** across 23 complete
affected targets. The **102 focused checks** overlap those targets and
are not additional tests. No tests were ignored. The standalone
`foreign_modules` example printed `42` after loading its Portable bundle and
linking `dd.add` through the embedder's own Wasmtime Engine, Store and Linker.

The complete pinned `language/module-code` and Function `apply`/`bind`/`call`
subsets, plus the four known failures, ran as **984 exact execution
IDs: 980 successes and the same four failures**, with zero crashes,
unsupported cases or timeouts. The actual suite exit remains 1. This is a
selected conformance checkpoint; the full 102,994-execution README chart remains
bound to historical compiler `b9ecfe64b`.

[Machine-readable verification](../foreign-modules-20261024.json) retains the
complete native inventories, commands, terminal counts, exact conformance IDs,
native snapshot, executable identity and resource receipts. Every substantial
step ran under the local kernel-enforced 4-GiB process-tree cap, zero swap, one
CPU and serial workers; no OOM kill occurred in the accepted checkpoint.
The selected replay used a payload-only 2-entry/128-MiB module retention limit
inside that unchanged kernel cap, without inferring cache-hit or live-byte counts.

[The product patch](../foreign-modules-20261024.patch) contains Cargo, Rust and
tooling changes against performance source `31c5958d2`; its checksum is in the
verification JSON. Restore that source using the
[performance evidence instructions](../performance-six-workstreams-20261024.md#evidence-and-refresh),
then apply this patch in a clean detached worktree. Documentation and evidence
are excluded from the patch. Performance timings remain bound to the earlier
frozen compiler; these checks do not retime the FFI compiler.

Focused refresh commands, run from the workspace root:

```sh
python3 scripts/limited_verification.py -- cargo test --locked --release --jobs 1 -p scriptw-ir --lib foreign::tests:: -- --test-threads=1
python3 scripts/limited_verification.py -- cargo test --locked --release --jobs 1 -p scriptw-aot-wasm --lib foreign::tests:: -- --test-threads=1
python3 scripts/limited_verification.py -- cargo test --locked --release --jobs 1 -p scriptw-aot-wasm --test emission foreign_functions:: -- --test-threads=1
python3 scripts/limited_verification.py -- cargo test --locked --release --jobs 1 -p scriptw-engine --lib module_loader::foreign_tests:: -- --test-threads=1
python3 scripts/limited_verification.py -- cargo test --locked --release --jobs 1 -p scriptw-engine --lib embedding::tests:: -- --test-threads=1
python3 scripts/limited_verification.py -- cargo test --locked --release --jobs 1 -p scriptw-engine --lib tests::foreign_capabilities:: -- --test-threads=1
python3 scripts/limited_verification.py -- cargo run --locked --release --jobs 1 -p scriptw-engine --example foreign_modules
```

For conformance, regenerate the four complete inventories with
`scriptw test262 list-all FILTER --suite-root test262/vendor/test262`, union
those IDs with the JSON's four known failures, and use
`scripts/replay-test262-executions.py` with `--workers 1 --reuse-case-workers`
under the limiter. Preserve the nonzero known-failure exit and verify the exact
ID set and native snapshot, including timeouts. Full affected native commands
and all selected IDs are retained in the JSON rather than a permissive filter
or expected-failure suppression.

Precompiled native program frames use `SCRWEP05` (native-first with a fixed
126-byte footer). Native P starts at byte offset zero so Wasmtime can map the
native range directly from an open file (`PrecompiledEmbeddedProgram::from_file`
on Unix via `Module::deserialize_open_file_range`) without copying the native
image into anonymous heap memory, followed by raw P, private binary execution
facts, and the fixed footer (magic, compiler source fingerprint, linked flag,
runtime key, compilation mode, program/native/facts lengths, and BLAKE3 digest
of all preceding bytes). The private binary execution facts are minted after successful
Portable compilation, including inert initialization, foreign declarations and
the exact Cargo Minimal Portable runtime requirement.
Facts carry the foreign ABI, optional error tag, ordered modules/functions,
explicit value/mode tags and length-prefixed UTF-8 names. Counts are bounded
before allocation, and existing declaration constructors validate each entry.
Strict ordering and exact EOF establish canonical encoding. Public foreign JSON
and Wasm metadata retain their format.
Consumers decode these bounded facts without parsing raw P again or
reconstructing compiler planning data for R. Actual deserialized foreign function
types, exception Tag identity, Engine/Store ownership and lifecycle checks remain.
The unsafe recovery contract requires the whole unchanged producer envelope,
including execution facts and raw/native correspondence; file-backed loading
additionally requires the underlying inode to remain immutable for the lifetime
of the loaded module. Checksums and decoded
facts grant no authority to deserialize caller-supplied native code. Rebuild
older native frames; the read-only benchmark evidence reader retains historical
SW01/SW02/SW03 support independently of the product loader.

Canonical foreign execution facts are bounded at 1 MiB, and the complete native
program envelope at 256 MiB. Oversized or noncanonical facts are rejected.

## Portable consumer build capability

`scriptw-engine` enables `native-source-compiler` by default. A Portable embedder
can use `default-features = false` to exclude native Function/eval/Script callback
modules, their per-Store compiler context and native-template cache, and the
source-compiling agent-start operation. Native-source imports and agent starts
fail explicitly in that build. The existing precompiled owner, foreign calls,
UTF-16/byte transfer, retained exports and asynchronous settlement API remain.

This feature controls runtime source-compilation authority. Static compiler APIs,
frontend/IR/AOT dependencies and Wasmtime Cranelift remain available for producers;
it is not a promise of a compiler-free dependency graph. Build a dedicated
consumer package separately: Cargo feature unification can re-enable the default
capability when a producer/CLI package is selected in the same build.
`NATIVE_SOURCE_COMPILER_ENABLED` reports the actual engine capability after that
unification. Full native
source-driven verification must explicitly enable the default capability when
using `--no-default-features`.
