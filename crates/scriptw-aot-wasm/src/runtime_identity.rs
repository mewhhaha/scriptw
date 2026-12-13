/// Module namespace under which a program module imports runtime exports.
pub const RUNTIME_IMPORT_NAMESPACE: &str = "scriptw_runtime";
/// Bumped when the physical or semantic R/P contract changes.
// Version 3 admits whole-Completion tail calls, Identifier PutValue and native ByteArray allocation.
// Version 4 keeps direct program-helper signatures outside the stable core GC group.
// Version 5 adds per-FunctionObject legacy-reflection ownership and its GC state record.
// Version 6 gives each P instance its own typed hook/data owner and function captures.
// Version 7 adds the distinct typed native global-Script compiler core import.
// Version 8 adds native direct eval, its caller context and instance-element hook.
// Version 9 retains the per-Realm host ModuleSource prototype in its own intrinsic slot.
// Version 10 gives native P immutable source operands in a dedicated owner field.
// Version 11 adds typed shared function naming and native RegExp literal kernels.
// Version 12 adds shared array-pattern step, elision and close kernels.
// Version 13 adds the separate shared array-accumulation step-value kernel.
// Version 17 adds complete dense indexed descriptors beside sparse storage.
// Version 18 adds sealed compact ordinary storage, ProgramInstance metadata-only
// shapes/read caches, packed Number arrays, and their typed runtime kernels.
// Its read-cache boundary carries lookup, original receiver and canonical key.
// Version 19 indexes per-program cache metadata directly and gives Map/Set
// cursors stable insertion ordinals across bounded history compaction.
// Version 20 adds the checked retained embedding call/read/checkpoint kernels.
// Version 23 stores prototypes as nullable actual object payload references.
// Version 32 adds the closed-kind throwing-error allocation/diagnostic kernel.
// Version 33 adds sealed intrinsic-installation rows and the ordered run helper.
// Version 34 shares the packed String join kernel with guarded direct callers.
// Version 35 adds the optional typed binary-Number source callback entry.
// Version 36 adds defining-Realm Temporal demand initialization and its property recipe.
// Version 37 adds the typed eager-constructor dictionary header helper and shifts
// the conditional JSON helper's runtime ordinal.
// Version 38 demand-initializes defining-Realm Intl, retains its namespace and
// state, and returns four eager namespaces from Realm initialization.
// Version 39 adds defining-Realm binary-data demand initialization, its state
// and the closed public-constructor property recipe.
// Version 41 folds indexed backing state into the actual Array record.
// Version 42 adds defining-Realm Date demand initialization, its state,
// constructor recipe and typed ensure helper.
// Version 43 adds complete intrinsic recipe storage and its observed-value cache.
// Version 44 adds defining-Realm RegExp demand initialization, its state,
// constructor recipe and typed ensure helper.
// Version 46 shares abstract equality, BigInt equality and for-in advancement
// through typed runtime kernels instead of expanding them at each source site.
// Version 47 adds native Web codecs, byte streams, abort events and host task queues.
// Version 49 gives internal OwnKeys its own typed List/completion helper,
// changing the shared runtime's function/type layout without a new heap layout.
// Version 50 shares InstanceofOperator and OrdinaryHasInstance through one
// typed helper, changing R's function/type ABI without changing the heap.
// Version 51 gives internal GetOwnProperty a typed descriptor/completion
// helper. The helper function/type ABI changes; the GC object model does not.
// Version 52 retains a canonical SetObject in the private ForIn cursor,
// replacing its visited-key array with an immutable strong Set edge.
// Version 53 stores binding values directly in their cells and adds a typed
// wide local-argument entry to the existing executable-code record.
// Version 55 appends the native @@hasInstance local-argument body to R.
// Existing executable-code fields and Narrow signature remain unchanged.
// Version 56 belonged to an excluded single-reference value experiment.
// Version 57 compiles without epoch checks. Source functions and loops store
// to the deadline poll byte; P from an older compiler has no such stores.
// The uncalled indexed element-write helper leaves R.
// Version 58 widens the per-site read record: a dictionary entry position and
// a prototype holder with its receiver rule, storage, shape, value and slot.
// Version 59 gives a String the position of the dictionary entry last found
// for it.
// Version 60 appends further native local-argument bodies to R's suffix.
// Version 61 gives JSON.stringify one shared output accumulator and cycle stack.
// Version 62 adds compact shape transitions: shape transition tables and key
// indexes, shape keys written at construction, the shared empty compact
// storage and shape budget globals, and the compact define/allocate/index helpers.
// Version 63 adds static assignment write records to the per-site record and
// the cached property-write helper.
// Version 64 flattens the per-site record table and adds cached miss kernels.
// Version 65 passes the operator's record site to the HasInstance helper.
// Version 67 adds the computed-key property-write helper.
// Version 68 adds the call-free instanceof entry in front of HasInstance.
// Version 69 keeps static property site records in P globals and passes the
// record, not the site and key, to the cached read helpers.
// Version 70 keeps instanceof site records in P globals, made by a new R helper.
// Version 71 keeps global identifier read site records in P globals, made by
// a new R helper; a dictionary entry record moves in place (its POSITION is
// mutable) and gives up its descriptor when its property is deleted.
// Version 72 chains a static read site's records: a record gains its next
// record, a receiver layout hint and a learning budget.
// Version 73 finds weak collection entries by KEY_HASH_ID identities: four
// weak entry imports replace the WeakMap and WeakSet resource imports, and
// the two objects no longer hold a host resource.
// Version 74 adds the two String concatenation helpers (two and three
// Strings) that P calls from an addition whose live operands are Strings
// and Numbers.
// Version 75 adds four leaf R helpers over code units and bytes (ASCII
// narrowing and widening, a code-unit find and JSON's plain run) and gives
// the JSON.stringify value helper a `fetched` operand.
// Version 76 gives R and P a branch hinting section, which the engine's
// required configuration now reads; helpers, types and globals are unchanged.
// Version 77 ends each intrinsic property layout in R's static data with the
// number of its rows that a Symbol keys, a word after the String index that
// the chain walk in P and R reads to prove that a layout lacks a Symbol.
// Version 78 moves DOMException's prototype and constructor into the Error
// family's demand owner: Realm creation no longer reads Error.prototype, and
// the public DOMException global becomes a deferred Error-family recipe whose
// closed constructor domain gains DOMException.
// Version 79 builds Proxy, Iterator and nineteen other layout-covered
// constructors on their first canonical read: their slots hold the Undefined
// placeholder, canonical and layout-row reads call the new typed
// realm_ensure_constructor helper, and their globals publish a
// DeferredDemandConstructor recipe.
// Version 80 adds the fresh_data_properties_publish R helper: a new global
// object receives all of its bindings in one call that sizes its dictionary
// once and inserts keys the compiler proved distinct without probing.
// Version 81 adds ShadowRealm, AbstractModuleSource, ReadableStream,
// ReadableStreamDefaultReader and ReadableByteStreamController to the demand
// constructor domain: their slots start as the Undefined placeholder and the
// DeferredDemandConstructor recipe word gains five values.
// Version 82 publishes isNaN, isFinite, the URI functions, escape and
// unescape as DeferredIntrinsicValue recipes that the method resolver
// materializes on first observation; eval and canonical-slot functions stay
// eager.
// Version 83 adds the native recursion depth global beside the source
// activation depth: guarded helper recursion (Proxy forwarding, JSON
// serialization, calls from helpers) counts its calls there and throws a
// RangeError at the bound instead of exhausting the Wasm stack.
// Version 84 re-emits every R body without an ABI change: refinements before
// consumers that trap on null are dropped, typed parameters are their own
// holders, constant stores a local already holds are elided, epilogues end
// without stores, `local.set; local.get` is one `local.tee`, constant
// indices and tag-set tests fold, and source-depth overflow is outlined.
// Images and bundles keyed by version 83 hold different R bytes.
// Version 85 is the 2026-11-22 performance batch: RealmRecord gains the
// PROTECTORS record (intrinsic prototypes and the storage they held when the
// Realm's intrinsics were complete), InstanceofSiteRecord gains TERMINAL, a
// root global caches the {value, done} iterator-result shape, and R gains the
// json_stringify_plain_value helper.
// Version 86 adds the builtin fact epoch global beside the depth globals,
// PropertyEntry.WATCHED, and the epoch's advances in R: descriptor edits
// through a watched entry, intrinsic row promotion, recipe write-back and
// the Realm's global object publication.
// Version 87 adds LegacyReflectionPropertyState.ENTRY: a sloppy source
// activation checks its legacy caller/arguments property through the entry
// record publication found, instead of an ordinary_property_find call.
// Version 88 stops writing an unread WTF-8 copy of every pooled string into
// R's static image and P's metadata image; strings keep only their UTF-16
// slices. Every later static table and P metadata span moves.
// Version 89 resolves P literals lazily: ProgramInstance gains the
// LITERAL_RESOLVE hook and LITERAL_DESCRIPTORS, its literal table starts all
// null, and FunctionObject.TO_STRING may be null beside a TO_STRING_LITERAL
// ordinal that toString resolves through the defining P.
// Version 90 makes R define its private linear memory (index 1, after the
// imported shared memory) instead of importing a host-created one, so its data
// segments become a copy-on-write memory image.
// Version 91 adds DeferredLegacyArguments (lazy sloppy-function `.arguments`
// materialization) and widens LegacyReflectionPropertyState.EXPECTED_VALUE to
// PropertyValue.
// Version 92 adds StringConcatStringNumber, moves remaining demand prototypes
// (37 plain + Number/Boolean boxed), 3 dynamic function constructors,
// Object/Function/String constructors, parseInt/parseFloat, and
// Reflect/Math/JSON/Atomics namespaces to demand initialization in
// RealmEnsureConstructor (making RealmInitializeIntrinsics return Void),
// precomputes 64-bit property key hashes for FreshDataPropertiesPublish, and
// optimizes JSON.parse, String replaceAll/replace/split, Array push/join/sort,
// and decimal integer formatting.
// Version 93 precomputes bucket positions for fresh global dictionaries.
// Version 94 publishes global dictionary rows directly and makes well-known
// symbols, Array callables, RegExp legacy state and native payloads demand-owned.
// Version 95 includes the Wave 8A layout changes and replaces eager global
// builtin publication with immutable rows, sparse original entries and an
// append dictionary. Rooted snapshots gain a typed global-row projection.
// ABI 96 invalidates older artifacts after the Wave 9 property, for-in, and
// packed array emission changes.
// ABI 97 replaces WeakMap host entry calls with in-Wasm GC ephemeron tables
// (importing weak_map_register_table), adds Stage 1 async/stream/codec fast paths,
// and adds the JSON parse plain-run and code-unit equality packed-array leaf helpers.
// ABI 98 adds inline Array.isArray and 1-probe WeakMap.get/set fast paths, 2-entry
// inline read ICs, inline compact-add transitions, direct computed array/object
// reads/writes, dead statement-list completion elimination, and try/catch cold hints.
// ABI 99 adds compact R-owned StringConcatChecked and StringAppendValue helpers and
// ScriptBodyChunk / FunctionBodyChunk signatures for statement-boundary body splitting.
// ABI 100 shares built-in Realm errors and fixed-arity continuing calls through R.
// ABI 101 shares first-use static property record construction through R.
// ABI 102 adds typed P-local Array prototype guards and argument vector helpers.
// ABI 103 adds a shared static read helper that owns its site's record lookup.
// ABI 104 combines the worker helper layout with DD live native memory views and
// the host operation for shared backing identity.
// ABI 105 adds a separate extended unboxed argument entry for source functions.
// ABI 106 adds two inline Symbol data slots to ordinary property storage.
// ABI 107 appends the packed HTTP embedding call and admission helpers.
// ABI 108 refreshes shared R with hoisted Array callback dispatch, guarded
// packed Array.prototype.slice copying, single-pass short URI decoding, shared
// R ProgramWaiterPoll and ProgramCheckpointDiagnostics helpers, and inline
// 0..=2 argument lanes on DeferredLegacyArguments.
// ABI 109 adds packed Array callback loops, in-Wasm Latin-1 toLowerCase,
// shared guarded R helpers for Array.push/String methods/URI plus-to-space
// decoding, local index/declaration packing, and shared R cold interiors for
// timer/waiter drains, literal shape resolution, and synchronous for-of abrupt
// close.
// ABI 110 canonicalizes standalone core helper signatures and retires unused
// standalone function types in P while preserving all remaining type indices.
// ABI 111 extends the shared runtime helper table.
// ABI 112 initializes eager P literal slots before source execution.
// ABI 113 adds guarded Map, Object.hasOwn and Number predicate calls.
// ABI 114 moves array iterator guards and ordinary main function setup into R.
// ABI 116 returns the declarative name table in R's global read site record.
// ABI 117 adds the guarded one-argument String.prototype.endsWith entry.
// ABI 118 adds the shared legacy activation stack and cold property resolver.
// ABI 119 adds reusable mapping-only parameter environments to depth slots.
// ABI 120 allocates legacy reflection frames and parameter records on demand.
// ABI 121 publishes a distinct counted narrow entry on executable code.
// ABI 122 makes source activation call depth runtime-configurable via an R global and setter.
// ABI 123 adds StringGuardedSplit1 and StringConcatTwoStringsNumber, moves RegExp case-folding
// and Unicode case tables to lazy passive segments, and expands cold function placement hints.
// ABI 124 adds the shared JS exception tag ($js_exn / t0) in R's TagSection and P's runtime
// imports, shifts P's foreign error tag behind imported runtime tags, and encodes R/P import
// sections using order-preserving compact-imports.
// ABI 125 introduces BoxedNumber, PackedPrimitive (+ 4 immutable singleton globals), and
// packs MapEntry, SetEntry, and PackedValueTable slots as single-word i31ref/eqref values.
// ABI 126 adds ActivationEnvironmentAllocate, LexicalBindingImmutable, FrameReattachChildEnvironment,
// FramePushPendingCompletion, FrameFinishFinallyCompletion, FrameRetireIdentifierReferences,
// AsyncAwaitFulfilled, and GlobalGetterOrMiss to shrink resumable/async/generator bodies and global
// read sites.
// ABI 127 outlines shared Temporal zone/calendar/relative-arithmetic, getter, conversion, and
// symmetric builtin-pair helpers plus IntlCreateDateTimeFormat in R.
// ABI 128 adds GlobalReadSiteMiss, CountedNarrowUnpack, LegacyActivationEnterMapped,
// LegacyActivationLeaveMapped, AsyncFromSyncIteratorMethod, and AsyncGeneratorYieldStarStep,
// plus per-name global read, per-shape CompactDataShape, and stable-global FunctionObject P globals.
// ABI 129 adds pre-classified BoundFunction fast-call metadata (FAST_CALL_KIND, DIRECT_TARGET),
// cached data/accessor property descriptor shapes, JsonParseEscapedString, JsonStringifyDynamic1..2,
// LocalCall3, BoundLocalCall0..3 helpers, and local-argument entries for DataView getUint32/getFloat64,
// TypedArray.prototype.buffer, and Object.getOwnPropertyDescriptor.
// ABI 130 migrates all 4 ordinary JS callable ABIs (JavaScriptFunction, LocalArgumentsFunction,
// WideLocalArgumentsFunction, ExtendedLocalArgumentsFunction) from 5-lane COMPLETION_TYPES to
// 3-lane VALUE_TYPES with zero-leak `throw_ref` / `try_table` native Wasm exceptions using a
// zero-payload JsExceptionTag ($t0), cached singleton signal exnref + active thrown eqref globals,
// JsThrowValue and ClearJsThrowSignal helpers, and Value-ABI SourceDepthOverflow.
// ABI 131 folds inline compact storage directly onto 64-byte OrdinaryObject (INLINE_SHAPE + SLOT0..3
// with nullable PROPERTIES), removes InlineCompactDataStorage/CompactDataStorage, packs
// ArrayCompactDataStorage onto a single PackedValueTable, packs InlineSymbolPropertyStorage to 32B,
// packs BindingCell value to a single eqref, and stores COMPACT_SHAPE on ForInEnumerationRecord.
// ABI 132 migrates all 5 ordinary JS callable ABIs (JavaScriptFunction, LocalArgumentsFunction,
// new CountedNarrowFunction, WideLocalArgumentsFunction, ExtendedLocalArgumentsFunction) plus
// ProxyCall/FunctionCall/SourceDepthOverflow/JsThrowValue/JsThrowEqRef, LocalCall0..3,
// BoundLocalCall0..3, 16 guarded builtin helpers, and property read/write ICs to single-word
// EqRef/I32 throwing ABIs, converts 12 hot operator/coercion helpers to throwing Value ABI,
// packs LegacyActivationFrame (160B -> 80B) and BoundFunction.THIS_VALUE to EqRef, and adopts
// dual-representation packed EqRef / unboxed numeric LocalBindingLocals.
// ABI 133 replaces flat UTF-16 StringValue with non-final StringValue (RAW_KEY_HASH, LENGTH,
// ENTRY_HINT) and sealed 32B subtypes Latin1String (BYTES: ByteArray, OFFSET) and Utf16String
// (UNITS: CodeUnitArray, OFFSET), adds native 1-byte Latin-1 literal pools in R/P, zero-copy
// retention-safe string slicing, dual-width Latin-1-first StringAccumulator, SIMD Latin-1 leaf
// kernels (EnsureStringCodeUnits, Latin1Widen, Latin1Equal, Latin1Find, StringRawHash,
// JsonPlainRunLatin1, JsonParsePlainRunLatin1), and offset-aware CodeUnitEqual.
// ABI 134 appends the counted Wide EmbedAsyncContext body to R's native local
// arguments suffix. Its ordinary entry forwards the original argument vector.
// ABI 135 shares JSON string quoting through a runtime helper. This shifts
// the native local argument adapters that follow the helper table.
// ABI 136 shares JSON indent/member-prefix formatting and native message-error
// construction through runtime helpers.
// ABI 137 outlines StringAccumulator growth into a conditional runtime helper.
// ABI 138 merges ValueToPrimitive hints into one helper and shares native error
// intrinsic init, iterator-result creation, and ArraySpeciesCreate helpers.
// ABI 139 shares stored property-descriptor validation and merging helpers.
// ABI 140 moves Ryū power tables into R's sealed static data image.
pub(crate) const LAYOUT_VERSION: u32 = 140;

/// Required Wasm proposal features for R and P parsing and validation.
pub(crate) fn required_wasm_features() -> wasmparser::WasmFeatures {
    use wasmparser::WasmFeatures as F;
    F::default()
        | F::THREADS
        | F::MULTI_MEMORY
        | F::REFERENCE_TYPES
        | F::FUNCTION_REFERENCES
        | F::GC
        | F::EXCEPTIONS
        | F::TAIL_CALL
        | F::COMPACT_IMPORTS
}

/// Core Wasm parser configured for R/P modules (including `compact-imports`).
pub(crate) fn wasm_parser_with_compact_imports() -> wasmparser::Parser {
    let mut parser = wasmparser::Parser::new(0);
    parser.set_features(required_wasm_features());
    parser
}

/// Current execution layout version shared by runtime receipts and linked programs.
pub const fn runtime_execution_layout_version() -> u32 {
    LAYOUT_VERSION
}

/// Identity of one runtime module: its bytes, which a compiler build and an
/// Intl data selection fully determine. Equal keys mean byte-identical modules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RuntimeArtifactKey([u8; 32]);

impl RuntimeArtifactKey {
    /// Represent a persisted identity. This neither validates runtime bytes nor
    /// grants native-code or Cargo-build admission authority.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}
