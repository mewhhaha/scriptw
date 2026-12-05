//! The program-independent runtime module (R) of a linked Wasm artifact.
//!
//! R holds every builtin, runtime helper and compiler-owned datum. It is
//! byte-identical for every program compiled by one compiler build and Intl
//! data selection, so hosts compile it once and link each small program
//! module (P) against it. R exports every function and global it defines
//! under a name derived from its index; P imports each of them from
//! [`RUNTIME_IMPORT_NAMESPACE`] in index order. Common host and runtime
//! function indices are identical in R and P. P then appends its declared
//! foreign imports before its own defined bodies; that application-owned
//! suffix never relocates an R function, global or export.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};

use sha2::{Digest, Sha256};
use wasm_encoder::{EntityType, ExportKind, ExportSection, GlobalType, ImportSection};

use crate::data::{CompilerOwnedPool, PoolBoundary, StringPool};
use crate::EmitError;

mod build_package;
mod cache;
mod residency;
mod source_compilation;
pub(crate) use source_compilation::SourceCompilationProfileAdmission;
pub use source_compilation::{
    RuntimeSourceCompilationProfile, RUNTIME_SOURCE_COMPILATION_PROFILE_CUSTOM_SECTION,
};
mod validated_profile;
mod validation;

/// Producer P rewriting uses the same required backend feature set as R admission.
pub(crate) fn program_validation_features() -> wasmparser::WasmFeatures {
    validation::required_features()
}

pub use build_package::{
    admit_portable_runtime_package, build_runtime_artifact,
    build_runtime_artifact_with_source_compilation_profile, encode_portable_runtime_package,
    RuntimeArtifactInputs, RuntimeBuildArtifact,
};
pub use cache::{RuntimeArtifactCache, RuntimeArtifactCacheKey};
pub use validated_profile::ValidatedRuntimeArtifact;

/// Module namespace under which a program module imports runtime exports.
pub const RUNTIME_IMPORT_NAMESPACE: &str = "scriptw_runtime";
/// Pure Wasm entry; only fully lowered static-literal proofs select this kernel.
pub const NATIVE_REGEXP_LITERAL_FACTORY_EXPORT: &str = "scriptw.native_regexp_literal";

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
const LAYOUT_VERSION: u32 = 121;

/// A checked current envelope, or the compiler's own current emission.
/// Decoding a raw payload cannot silently mint its version authority.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CurrentRuntimeLayoutVersion(u32);
impl CurrentRuntimeLayoutVersion {
    fn admit(encoded: u32) -> Option<Self> {
        (encoded == LAYOUT_VERSION).then_some(Self(encoded))
    }
    pub(crate) const fn emitted_current() -> Self {
        Self(LAYOUT_VERSION)
    }
}

fn function_export_name(index: u32) -> String {
    format!("f{index}")
}

fn global_export_name(index: u32) -> String {
    format!("g{index}")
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

/// What a program module must import from the runtime, and the data boundary
/// its own pool continues from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RuntimeLayout {
    imported_functions: u32,
    function_types: Vec<u32>,
    globals: Vec<GlobalType>,
    pool: PoolBoundary,
}

impl RuntimeLayout {
    pub(crate) fn new(
        imported_functions: u32,
        function_types: Vec<u32>,
        globals: Vec<GlobalType>,
        pool: PoolBoundary,
    ) -> Self {
        Self {
            imported_functions,
            function_types,
            globals,
            pool,
        }
    }

    /// A program's pool must continue exactly where the runtime's ended.
    pub(crate) fn require_pool(&self, pool: &StringPool) -> Result<(), EmitError> {
        if pool.compiler_owned_boundary() == self.pool {
            Ok(())
        } else {
            Err(EmitError::unsupported(
                "compiler invariant violated: the program's compiler-owned pool differs from the runtime module's",
            ))
        }
    }

    /// Declares every runtime function, then every runtime global, as imports
    /// in index order for canonical body emission. The final P pass compacts
    /// unused runtime imports after every structural reference exists.
    /// `host_imports` is the host function prefix shared with R.
    pub(crate) fn emit_runtime_imports(
        &self,
        host_imports: u32,
        imports: &mut ImportSection,
    ) -> Result<(), EmitError> {
        if host_imports != self.imported_functions {
            return Err(EmitError::unsupported(
                "compiler invariant violated: the program imports a different host function set than the runtime",
            ));
        }
        // Admit both complete index spaces before appending any import.
        if let Some(last) = self.function_types.len().checked_sub(1) {
            runtime_function_index(host_imports, last)?;
        }
        if let Some(last) = self.globals.len().checked_sub(1) {
            runtime_global_index(last)?;
        }
        for (position, type_index) in self.function_types.iter().enumerate() {
            let index = runtime_function_index(host_imports, position)?;
            imports.import(
                RUNTIME_IMPORT_NAMESPACE,
                &function_export_name(index),
                EntityType::Function(*type_index),
            );
        }
        for (index, global_type) in self.globals.iter().enumerate() {
            imports.import(
                RUNTIME_IMPORT_NAMESPACE,
                &global_export_name(runtime_global_index(index)?),
                EntityType::Global(*global_type),
            );
        }
        Ok(())
    }
}

fn runtime_function_index(host_imports: u32, position: usize) -> Result<u32, EmitError> {
    u32::try_from(position)
        .ok()
        .and_then(|position| host_imports.checked_add(position))
        .ok_or_else(|| {
            EmitError::unsupported("runtime function import index exceeds the Wasm index space")
        })
}
fn runtime_global_index(position: usize) -> Result<u32, EmitError> {
    u32::try_from(position).map_err(|_| {
        EmitError::unsupported("runtime global import index exceeds the Wasm index space")
    })
}

#[cfg(test)]
mod import_index_tests {
    use super::*;
    #[test]
    fn function_prefix_and_global_index_have_independent_checked_spaces() {
        assert_eq!(runtime_function_index(3, 2).unwrap(), 5);
        assert_eq!(runtime_global_index(2).unwrap(), 2);
        assert_eq!(runtime_function_index(u32::MAX, 0).unwrap(), u32::MAX);
        assert!(runtime_function_index(u32::MAX, 1).is_err());
        if let Ok(large) = usize::try_from(u64::from(u32::MAX) + 1) {
            assert!(runtime_function_index(0, large).is_err());
            assert!(runtime_global_index(large).is_err());
        }
    }
}

/// Exports the runtime's functions and globals under their index names.
pub(crate) fn export_runtime_symbols(
    exports: &mut ExportSection,
    functions: Range<u32>,
    globals: u32,
) {
    for index in functions {
        exports.export(&function_export_name(index), ExportKind::Func, index);
    }
    for index in 0..globals {
        exports.export(&global_export_name(index), ExportKind::Global, index);
    }
}

/// Which module of a linked artifact an emission produces.
#[derive(Clone, Copy)]
pub(crate) enum ModuleKind<'r> {
    /// A self-contained program bound to its admitted script and literal data.
    Standalone(&'r crate::emit::runtime_requirement::StandaloneAdmission<'r>),
    /// The program-independent runtime module.
    Runtime(RuntimeSourceCompilationProfile),
    /// A program module that links against exactly this runtime.
    Program(&'r Arc<RuntimeArtifact>),
}

impl ModuleKind<'_> {
    pub(crate) fn source_compilation_profile(self) -> RuntimeSourceCompilationProfile {
        match self {
            Self::Standalone(_) => RuntimeSourceCompilationProfile::Portable,
            Self::Runtime(profile) => profile,
            Self::Program(runtime) => runtime.source_compilation_profile(),
        }
    }

    pub(crate) const fn uses_heap(&self) -> bool {
        match self {
            Self::Standalone(_) => false,
            Self::Runtime(_) | Self::Program(_) => true,
        }
    }

    /// Whether this module defines the runtime half of the function space.
    pub(crate) const fn compiles_runtime(&self) -> bool {
        match self {
            Self::Runtime(_) => true,
            Self::Standalone(_) | Self::Program(_) => false,
        }
    }

    /// Whether this module defines `main` and the program's own bodies.
    pub(crate) const fn compiles_program(&self) -> bool {
        match self {
            Self::Standalone(_) | Self::Program(_) => true,
            Self::Runtime(_) => false,
        }
    }

    /// Whether the module defines the globals the host reads and carries the
    /// Intl data images.
    pub(crate) const fn owns_globals(&self) -> bool {
        match self {
            Self::Standalone(_) | Self::Runtime(_) => true,
            Self::Program(_) => false,
        }
    }
}

/// One emitted module and, for the runtime module, what programs import.
pub(crate) struct EmittedModule {
    pub(crate) artifact: crate::WasmArtifact,
    pub(crate) runtime_layout: Option<RuntimeLayout>,
    pub(crate) runtime_pool: Option<StringPool>,
}

pub struct RuntimeArtifact {
    key: RuntimeArtifactKey,
    // The artifact's outer Arc shares owned bytes. Immutable Cargo packages
    // can instead retain their validated static payload without a second R.
    bytes: Cow<'static, [u8]>,
    wasm_sha256: [u8; 32],
    layout: RuntimeLayout,
    layout_admission: Option<CurrentRuntimeLayoutVersion>,
    source_compilation_profile: RuntimeSourceCompilationProfile,
    compilation_data: Option<Arc<scriptw_intl::IntlCompilationData>>,
    compiler_owned_pool: OnceLock<Result<Arc<crate::data::CompilerOwnedPool>, EmitError>>,
    build_admission: Option<build_package::metadata::BuildAdmission>,
}

impl RuntimeArtifact {
    pub(crate) fn new(
        bytes: Cow<'static, [u8]>,
        layout: RuntimeLayout,
        version: CurrentRuntimeLayoutVersion,
        source_compilation_profile: RuntimeSourceCompilationProfile,
        compilation_data: Arc<scriptw_intl::IntlCompilationData>,
    ) -> Self {
        Self {
            key: runtime_key(&bytes),
            wasm_sha256: Sha256::digest(&bytes).into(),
            bytes,
            layout,
            layout_admission: Some(version),
            source_compilation_profile,
            compilation_data: Some(compilation_data),
            compiler_owned_pool: OnceLock::new(),
            build_admission: None,
        }
    }

    /// Synthetic cache/residency fixtures carry no product layout authority.
    #[cfg(test)]
    fn unadmitted_fixture(bytes: Vec<u8>, layout: RuntimeLayout) -> Self {
        Self {
            key: runtime_key(&bytes),
            wasm_sha256: Sha256::digest(&bytes).into(),
            bytes: Cow::Owned(bytes),
            layout,
            layout_admission: None,
            source_compilation_profile: RuntimeSourceCompilationProfile::Portable,
            compilation_data: None,
            compiler_owned_pool: OnceLock::new(),
            build_admission: None,
        }
    }

    pub const fn source_compilation_profile(&self) -> RuntimeSourceCompilationProfile {
        self.source_compilation_profile
    }

    /// Compiler metadata whose exact physical frames passed this R's admission.
    pub fn intl_compilation_data(&self) -> Option<&Arc<scriptw_intl::IntlCompilationData>> {
        self.compilation_data.as_ref()
    }

    pub fn key(&self) -> RuntimeArtifactKey {
        self.key
    }

    /// Exact admitted immutable Wasm, shared through this runtime's owner.
    pub fn bytes(&self) -> &[u8] {
        self.bytes.as_ref()
    }

    /// SHA-256 of the exact immutable Wasm bytes, without the layout-key prefix.
    /// Computed once when runtime bytes are emitted or fully admitted.
    pub fn wasm_sha256(&self) -> [u8; 32] {
        self.wasm_sha256
    }

    /// Digest of this exact immutable Cargo package, previously checked by
    /// its producer. Another slice, even with equal length, grants no proof.
    pub fn immutable_build_package_digest(&self, package: &[u8]) -> Option<[u8; 32]> {
        self.build_admission.as_ref()?.package_digest(package)
    }

    /// Producer-admitted body extent for native planning without paging R in.
    pub fn immutable_build_largest_body_bytes(&self) -> Option<usize> {
        Some(self.build_admission.as_ref()?.largest_body)
    }

    pub(crate) fn admitted_compiler_pool_matches(&self, utf16: &[u8], data: &[u8]) -> Option<bool> {
        Some(self.build_admission.as_ref()?.matches_pool(utf16, data))
    }

    /// The immutable Cargo receipt binds the pool to this exact R, layout and
    /// admitted Intl compilation data.
    pub(crate) fn precomputed_compiler_owned_pool(
        &self,
        functions: &std::collections::BTreeMap<scriptw_ir::FunctionId, crate::WasmFunctionMeta>,
        selection: &scriptw_intl::IntlDataSelection,
    ) -> Result<Option<&Arc<CompilerOwnedPool>>, EmitError> {
        let Some(build) = &self.build_admission else {
            return Ok(None);
        };
        let Some(prefix) = build.compiler_prefix else {
            return Ok(None);
        };
        let selected = selection
            .compilation_data()
            .map_err(|error| EmitError::unsupported(error.to_string()))?;
        if !self
            .compilation_data
            .as_ref()
            .is_some_and(|data| Arc::ptr_eq(data, selected))
        {
            return Ok(None);
        }
        self.compiler_owned_pool
            .get_or_init(|| {
                let (utf16, static_parts) = build.pool_segments();
                CompilerOwnedPool::from_build_prefix(
                    prefix,
                    utf16,
                    static_parts,
                    self.layout.pool,
                    functions,
                    selection,
                )
                .map(Arc::new)
            })
            .as_ref()
            .map(Some)
            .map_err(Clone::clone)
    }

    fn require_intl_profile(
        &self,
        selection: &scriptw_intl::IntlDataSelection,
    ) -> Result<(), EmitError> {
        let selected = selection
            .compilation_data()
            .map_err(|error| EmitError::unsupported(error.to_string()))?;
        if self.build_admission.is_some()
            && self
                .compilation_data
                .as_ref()
                .is_some_and(|data| Arc::ptr_eq(data, selected))
        {
            return Ok(());
        }
        crate::runtime_function::runtime_profile::require_runtime_profile(self.bytes(), selection)
    }

    pub(crate) fn layout(&self) -> &RuntimeLayout {
        &self.layout
    }
}

impl core::fmt::Debug for RuntimeArtifact {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RuntimeArtifact")
            .field("key", &self.key)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

impl PartialEq for RuntimeArtifact {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for RuntimeArtifact {}

/// The runtime module for `selection`, shared while resident in the bounded
/// process cache or while an emission for that selection is in flight.
pub fn runtime_artifact(
    selection: &scriptw_intl::IntlDataSelection,
) -> Result<Arc<RuntimeArtifact>, EmitError> {
    runtime_artifact_with_inputs(selection, RuntimeArtifactInputs::new(None))
}

/// Reuses a validated raw runtime artifact before falling back to emission.
/// Intl selection/admission always precedes either memory or disk cache lookup.
pub fn runtime_artifact_with_cache(
    selection: &scriptw_intl::IntlDataSelection,
    cache: Option<&dyn RuntimeArtifactCache>,
) -> Result<Arc<RuntimeArtifact>, EmitError> {
    runtime_artifact_with_inputs(selection, RuntimeArtifactInputs::new(cache))
}

/// Admit the current Intl selection before consulting either an untrusted raw
/// build-package candidate or the ordinary compiler/executable-bound cache.
pub fn runtime_artifact_with_inputs(
    selection: &scriptw_intl::IntlDataSelection,
    inputs: RuntimeArtifactInputs<'_>,
) -> Result<Arc<RuntimeArtifact>, EmitError> {
    static RUNTIMES: OnceLock<Mutex<residency::RuntimeResidency>> = OnceLock::new();
    let admission_started = std::time::Instant::now();
    let identity = inputs.admit_identity(selection)?;
    if std::env::var_os("SCRIPTW_WASM_TRACE").is_some() {
        eprintln!(
            "scriptw wasm trace: runtime-data admission: {:?}",
            admission_started.elapsed()
        );
    }
    let runtimes = RUNTIMES.get_or_init(Default::default);
    let digest = identity.digest();
    let slot = runtimes
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .slot(digest);
    // Initialization can compile a large module. Other profiles must not wait
    // for it under the cache lock; concurrent callers of this profile share it.
    let result = slot
        .get_or_init(|| {
            inputs.load_or_emit(&identity, || {
                emit_runtime_artifact(selection, inputs.source_compilation_profile())
            })
        })
        .clone();
    runtimes
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retain(digest, &slot);
    result
}

fn emit_runtime_artifact(
    selection: &scriptw_intl::IntlDataSelection,
    source_compilation_profile: RuntimeSourceCompilationProfile,
) -> Result<Arc<RuntimeArtifact>, EmitError> {
    emit_runtime_artifact_with_pool(selection, source_compilation_profile)
        .map(|(artifact, _)| artifact)
}

fn emit_runtime_artifact_with_pool(
    selection: &scriptw_intl::IntlDataSelection,
    source_compilation_profile: RuntimeSourceCompilationProfile,
) -> Result<(Arc<RuntimeArtifact>, StringPool), EmitError> {
    let parsed = scriptw_front::parse(";", scriptw_front::ParseOptions::script())
        .map_err(|_| EmitError::unsupported("the empty runtime script must parse"))?;
    let script = scriptw_ir::lower(&parsed)
        .script
        .ok_or_else(|| EmitError::unsupported("the empty runtime script must lower"))?;
    let module = crate::emit::emit_runtime_module(&script, selection, source_compilation_profile)?;
    let layout = module
        .runtime_layout
        .ok_or_else(|| EmitError::unsupported("the runtime module must describe its layout"))?;
    let pool = module.runtime_pool.ok_or_else(|| {
        EmitError::unsupported("the runtime module must retain its compiler pool")
    })?;
    let compilation = selection
        .compilation_data()
        .map_err(|error| EmitError::unsupported(error.to_string()))?;
    Ok((
        Arc::new(RuntimeArtifact::new(
            Cow::Owned(module.artifact.bytes),
            layout,
            CurrentRuntimeLayoutVersion::emitted_current(),
            source_compilation_profile,
            Arc::clone(compilation),
        )),
        pool,
    ))
}

fn runtime_key(bytes: &[u8]) -> RuntimeArtifactKey {
    let mut hasher = Sha256::new();
    hasher.update(LAYOUT_VERSION.to_le_bytes());
    hasher.update(bytes);
    RuntimeArtifactKey(hasher.finalize().into())
}
