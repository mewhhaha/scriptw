//! The declaration shared by the compiler's GC encoder and host projections.

macro_rules! with_gc_layout_schema {
    ($consumer:ident) => {
        $consumer! {
        struct JavaScriptObject => JavaScriptObjectSchema {}
        struct PropertyValue => PropertyValueSchema {}
        struct StoredValue: PropertyValue => StoredValueSchema {
            // Keep the 64-bit payload first: the copying collector can then
            // fit all fields after its header without an extra alignment unit.
            SCALAR: I64Value, Immutable, NonNullable;
            TAG: I32Value, Immutable, NonNullable;
            REFERENCE: AnyGcRef, Immutable, Nullable;
        }
        struct DeferredIntrinsicValue: PropertyValue => DeferredIntrinsicValueSchema {
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            BUILTIN: scriptw_ir::StandardBuiltinId, Immutable, NonNullable;
            CACHED: GcRef<StoredValue>, Mutable, Nullable;
        }
        struct DeferredTemporalNamespace: PropertyValue => DeferredTemporalNamespaceSchema {
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
        }
        struct DeferredIntlNamespace: PropertyValue => DeferredIntlNamespaceSchema {
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
        }
        struct DeferredErrorConstructor: PropertyValue => DeferredErrorConstructorSchema {
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            CONSTRUCTOR: crate::heap::ErrorIntrinsicConstructor, Immutable, NonNullable;
        }
        struct DeferredDateConstructor: PropertyValue => DeferredDateConstructorSchema {
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
        }
        struct DeferredRegExpConstructor: PropertyValue => DeferredRegExpConstructorSchema {
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
        }
        struct DeferredDemandConstructor: PropertyValue => DeferredDemandConstructorSchema {
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            CONSTRUCTOR: crate::heap::DemandGlobalRecipe, Immutable, NonNullable;
        }
        struct DeferredBinaryDataConstructor: PropertyValue => DeferredBinaryDataConstructorSchema {
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            CONSTRUCTOR: crate::heap::BinaryDataConstructor, Immutable, NonNullable;
        }
        // Cold arguments materialization inputs. A nonzero REFLECTION_KIND
        // instead denotes a live descriptor for CALLABLE, resolved against
        // the source activation stack. Both forms must bypass descriptor
        // writeback in the shared property-value reader.
        struct DeferredLegacyArguments: PropertyValue => DeferredLegacyArgumentsSchema {
            REFLECTION_KIND: I32Value, Immutable, NonNullable;
            CALLABLE: GcRef<FunctionObject>, Mutable, Nullable;
            ARGUMENTS: GcRef<ValueArray>, Mutable, Nullable;
            ENVIRONMENT: GcRef<Environment>, Mutable, Nullable;
            MAPPED_PACKED: I64Value, Immutable, NonNullable;
            MAPPED_COUNT: I32Value, Immutable, NonNullable;
            MATERIALIZED: GcRef<StoredValue>, Mutable, Nullable;
            // A null vector on a fresh token selects these original lanes.
            ARGC: I32Value, Immutable, NonNullable;
            ARG0_TAG: I32Value, Immutable, NonNullable;
            ARG0_SCALAR: I64Value, Immutable, NonNullable;
            ARG0_REF: AnyGcRef, Mutable, Nullable;
            ARG1_TAG: I32Value, Immutable, NonNullable;
            ARG1_SCALAR: I64Value, Immutable, NonNullable;
            ARG1_REF: AnyGcRef, Mutable, Nullable;
        }
        // A sloppy source depth allocates a frame on first use and reuses it.
        // The deferred arguments recipe materializes only on observation.
        struct LegacyActivationFrame => LegacyActivationFrameSchema {
            CALLEE: GcRef<FunctionObject>, Mutable, Nullable;
            CALLER: GcRef<FunctionObject>, Mutable, Nullable;
            MATERIALIZED: GcRef<ArgumentsObject>, Mutable, Nullable;
            VECTOR: GcRef<ValueArray>, Mutable, Nullable;
            ENVIRONMENT: GcRef<Environment>, Mutable, Nullable;
            // The pool owns this record only until its cells are exposed.
            REUSABLE_PARAMETER_ENVIRONMENT: GcRef<Environment>, Mutable, Nullable;
            MAPPED_PACKED: I64Value, Mutable, NonNullable;
            HAS_RECIPE: bool, Mutable, NonNullable;
            ARGC: I32Value, Mutable, NonNullable;
            ARG0_TAG: I32Value, Mutable, NonNullable;
            ARG0_SCALAR: I64Value, Mutable, NonNullable;
            ARG0_REF: AnyGcRef, Mutable, Nullable;
            ARG1_TAG: I32Value, Mutable, NonNullable;
            ARG1_SCALAR: I64Value, Mutable, NonNullable;
            ARG1_REF: AnyGcRef, Mutable, Nullable;
            ARG2_TAG: I32Value, Mutable, NonNullable;
            ARG2_SCALAR: I64Value, Mutable, NonNullable;
            ARG2_REF: AnyGcRef, Mutable, Nullable;
            ARG3_TAG: I32Value, Mutable, NonNullable;
            ARG3_SCALAR: I64Value, Mutable, NonNullable;
            ARG3_REF: AnyGcRef, Mutable, Nullable;
            ARG4_TAG: I32Value, Mutable, NonNullable;
            ARG4_SCALAR: I64Value, Mutable, NonNullable;
            ARG4_REF: AnyGcRef, Mutable, Nullable;
            ARG5_TAG: I32Value, Mutable, NonNullable;
            ARG5_SCALAR: I64Value, Mutable, NonNullable;
            ARG5_REF: AnyGcRef, Mutable, Nullable;
        }
        array LegacyActivationStack => LegacyActivationStackSchema {
            ELEMENT: GcRef<LegacyActivationFrame>, Mutable, Nullable;
        }
        struct OrdinaryObject: JavaScriptObject => OrdinaryObjectSchema {
            PROTOTYPE: GcRef<JavaScriptObject>, Mutable, Nullable;
            PROPERTIES: GcRef<ObjectPropertyStorage>, Mutable, NonNullable;
            PRIVATE_ELEMENTS: GcRef<PrivateElementTable>, Mutable, NonNullable;
            EXTENSIBLE: bool, Mutable, NonNullable;
            IMMUTABLE_PROTOTYPE: bool, Immutable, NonNullable;
            KEY_HASH_ID: I64Value, Mutable, NonNullable;
        }
        struct PropertyDescriptor => PropertyDescriptorSchema {
            FLAGS: crate::heap::DescriptorWord, Mutable, NonNullable;
            VALUE: GcRef<PropertyValue>, Mutable, NonNullable;
            GETTER: GcRef<StoredValue>, Mutable, NonNullable;
            SETTER: GcRef<StoredValue>, Mutable, NonNullable;
        }
        // Native DefineProperties retains converted partial descriptors until
        // every enumerable bag entry has completed conversion.
        struct PartialPropertyDescriptor => PartialPropertyDescriptorSchema {
            VALUE_PRESENT: bool, Immutable, NonNullable;
            WRITABLE_PRESENT: bool, Immutable, NonNullable;
            GETTER_PRESENT: bool, Immutable, NonNullable;
            SETTER_PRESENT: bool, Immutable, NonNullable;
            ENUMERABLE_PRESENT: bool, Immutable, NonNullable;
            CONFIGURABLE_PRESENT: bool, Immutable, NonNullable;
            VALUE: GcRef<StoredValue>, Immutable, NonNullable;
            GETTER: GcRef<StoredValue>, Immutable, NonNullable;
            SETTER: GcRef<StoredValue>, Immutable, NonNullable;
            WRITABLE: bool, Immutable, NonNullable;
            ENUMERABLE: bool, Immutable, NonNullable;
            CONFIGURABLE: bool, Immutable, NonNullable;
        }
        struct PropertyDefinition => PropertyDefinitionSchema {
            KEY: GcRef<StoredValue>, Immutable, NonNullable;
            DESCRIPTOR: GcRef<PartialPropertyDescriptor>, Immutable, NonNullable;
        }
        array PropertyDefinitionTable => PropertyDefinitionTableSchema { ELEMENT: GcRef<PropertyDefinition>, Mutable, Nullable; }
        struct PropertyEntry => PropertyEntrySchema {
            KEY: GcRef<StoredValue>, Immutable, NonNullable;
            DESCRIPTOR: GcRef<PropertyDescriptor>, Mutable, NonNullable;
            HASH: I64Value, Immutable, NonNullable;
            // Compaction moves a live entry record; nothing else writes this.
            POSITION: I32Value, Mutable, NonNullable;
            // Set, never cleared, once a builtin entry proof was read from
            // this entry's descriptor: every later write of that descriptor,
            // and its replacement in this entry, advances the builtin fact
            // epoch. See `objects/builtin_fact_epoch.rs`.
            WATCHED: bool, Mutable, NonNullable;
        }
        array PropertyTable => PropertyTableSchema { ELEMENT: GcRef<PropertyEntry>, Mutable, Nullable; }
        // Logical insertion extent is independent of spare capacity and holes.
        // Existing descriptors stay in place; deletion never rewinds LENGTH.
        // One object model: these sealed GC subtypes are alternate storage
        // states of the same ordinary header. The base cannot be allocated.
        struct ObjectPropertyStorage => ObjectPropertyStorageSchema {}
        // Complete immutable R recipes replace eager intrinsic descriptor
        // graphs. Only observed values are retained in the defining Realm.
        struct IntrinsicPropertyStorage: ObjectPropertyStorage => IntrinsicPropertyStorageSchema {
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            ADDRESS: I32Value, Immutable, NonNullable;
            COUNT: I32Value, Immutable, NonNullable;
            GROUP_COUNT: I32Value, Immutable, NonNullable;
            INDEX_ADDRESS: I32Value, Immutable, NonNullable;
            INDEX_MASK: I32Value, Immutable, NonNullable;
            CACHE: GcRef<IntrinsicPropertyValueCache>, Mutable, Nullable;
        }
        // Live original rows keep table order. Deleted originals never return;
        // a later definition of the same key belongs to the append dictionary.
        struct GlobalBuiltinBacking: ObjectPropertyStorage => GlobalBuiltinBackingSchema {
            ROWS: GcRef<IntrinsicPropertyStorage>, Immutable, NonNullable;
            ENTRIES: GcRef<PropertyTable>, Mutable, Nullable;
            DELETED_LOW: I64Value, Mutable, NonNullable;
            DELETED_HIGH: I64Value, Mutable, NonNullable;
            APPEND: GcRef<OrdinaryPropertyStorage>, Mutable, Nullable;
        }
        array IntrinsicPropertyValueCache => IntrinsicPropertyValueCacheSchema {
            ELEMENT: GcRef<PropertyValue>, Mutable, Nullable;
        }
        // A fresh ordinary object may hold one or two default data Symbol keys.
        // Slot zero is always present. Slot one becomes visible after its value is initialized.
        struct InlineSymbolPropertyStorage: ObjectPropertyStorage => InlineSymbolPropertyStorageSchema {
            KEY0: GcRef<SymbolValue>, Immutable, NonNullable;
            KEY1: GcRef<SymbolValue>, Mutable, Nullable;
            SCALAR0: I64Value, Immutable, NonNullable;
            SCALAR1: I64Value, Mutable, NonNullable;
            REFERENCE0: AnyGcRef, Immutable, Nullable;
            REFERENCE1: AnyGcRef, Mutable, Nullable;
            TAG0: I32Value, Immutable, NonNullable;
            TAG1: I32Value, Mutable, NonNullable;
        }
        struct CompactDataStorage: ObjectPropertyStorage => CompactDataStorageSchema {
            SHAPE: GcRef<CompactDataShape>, Immutable, NonNullable;
        }
        // Concrete subtypes repeat the inherited prefix in their physical layout.
        struct ArrayCompactDataStorage: CompactDataStorage => ArrayCompactDataStorageSchema {
            SHAPE: GcRef<CompactDataShape>, Immutable, NonNullable;
            TAGS: GcRef<CompactTagArray>, Immutable, NonNullable;
            SCALARS: GcRef<CompactScalarArray>, Mutable, Nullable;
            // Null backing means every slot has a null reference payload.
            REFERENCES: GcRef<CompactReferenceArray>, Mutable, Nullable;
        }
        struct InlineCompactDataStorage: CompactDataStorage => InlineCompactDataStorageSchema {
            SHAPE: GcRef<CompactDataShape>, Immutable, NonNullable;
            PACKED_TAGS: I32Value, Mutable, NonNullable;
            SCALAR0: I64Value, Mutable, NonNullable;
            SCALAR1: I64Value, Mutable, NonNullable;
            SCALAR2: I64Value, Mutable, NonNullable;
            SCALAR3: I64Value, Mutable, NonNullable;
            REFERENCE0: AnyGcRef, Mutable, Nullable;
            REFERENCE1: AnyGcRef, Mutable, Nullable;
            REFERENCE2: AnyGcRef, Mutable, Nullable;
            REFERENCE3: AnyGcRef, Mutable, Nullable;
        }
        // Shape graphs retain only immutable primitive string metadata.
        struct CompactDataShape => CompactDataShapeSchema {
            KEYS: GcRef<CompactShapeKeys>, Immutable, NonNullable;
            ATTRIBUTES: crate::heap::DescriptorWord, Immutable, NonNullable;
            // No canonical Array-index key: physical insertion order is OwnKeys order.
            OWN_KEYS_ORDERED: bool, Immutable, NonNullable;
            // No key equals "toJSON": plain JSON.stringify skips own-key probing.
            LACKS_TO_JSON: bool, Immutable, NonNullable;
            // Canonical one-key extensions in creation order, null-terminated
            // and bounded. A cache of further shapes only; never values.
            TRANSITIONS: GcRef<CompactShapeTable>, Mutable, Nullable;
            // Lazily derived open-addressing index of KEYS by raw key hash:
            // zero is empty, other buckets are slots plus one. Never values.
            INDEX: GcRef<OrdinaryPropertyIndex>, Mutable, Nullable;
            // Packed, quoted UTF-16 member fragments for these immutable keys.
            JSON_KEY_CACHE: GcRef<CompactScalarArray>, Mutable, Nullable;
        }
        array CompactShapeTable => CompactShapeTableSchema { ELEMENT: GcRef<CompactDataShape>, Mutable, Nullable; }
        array CompactShapePageTable => CompactShapePageTableSchema { ELEMENT: GcRef<CompactShapeTable>, Mutable, Nullable; }
        // Written only by private construction before the owning shape exists.
        array CompactShapeKeys => CompactShapeKeysSchema { ELEMENT: GcRef<StringValue>, Mutable, NonNullable; }
        array CompactTagArray => CompactTagArraySchema { ELEMENT: I8Value, Mutable, NonNullable; }
        array CompactScalarArray => CompactScalarArraySchema { ELEMENT: I64Value, Mutable, NonNullable; }
        array CompactReferenceArray => CompactReferenceArraySchema { ELEMENT: AnyGcRef, Mutable, Nullable; }
        struct OwnDataReadCache => OwnDataReadCacheSchema {
            KEY: GcRef<StringValue>, Immutable, NonNullable;
            SHAPE: GcRef<CompactDataShape>, Mutable, Nullable;
            SLOT: I32Value, Mutable, NonNullable;
            // An own data property of a dictionary receiver: its entry
            // position, checked against the key at every use.
            DICTIONARY_POSITION: I32Value, Mutable, NonNullable;
            // An own data property of a receiver on intrinsic storage: the
            // immutable layout's address and the row's value group.
            LAYOUT: I32Value, Mutable, NonNullable;
            GROUP: I32Value, Mutable, NonNullable;
            // A data property on the receiver's direct prototype. The record
            // retains no object or value, only where the property lives: an
            // intrinsic layout address, a compact shape or a dictionary
            // position. A use re-proves the receiver's absence rule and
            // that place on the live prototype; see `cache/holder.rs`.
            RECEIVER_KIND: I32Value, Mutable, NonNullable;
            RECEIVER_SHAPE: GcRef<CompactDataShape>, Mutable, Nullable;
            HOLDER_LAYOUT: I32Value, Mutable, NonNullable;
            HOLDER_SHAPE: GcRef<CompactDataShape>, Mutable, Nullable;
            HOLDER_SLOT: I32Value, Mutable, NonNullable;
            // An assignment site's record. An existing writable own data
            // property uses SHAPE and SLOT. An add by shape transition names
            // the parent shape, which lacks the key, and its canonical child
            // for the key; then how the receiver's prototype is proved to
            // lack the key: as the closed tail itself, or as one ordinary
            // holder (its compact shape, or a live dictionary lookup) whose
            // own chain is that tail. The tail word is a negative read's.
            // See `cache/write.rs`.
            ADD_PARENT: GcRef<CompactDataShape>, Mutable, Nullable;
            ADD_CHILD: GcRef<CompactDataShape>, Mutable, Nullable;
            ADD_HOLDER: I32Value, Mutable, NonNullable;
            ADD_HOLDER_SHAPE: GcRef<CompactDataShape>, Mutable, Nullable;
            ADD_TAIL: I32Value, Mutable, NonNullable;
            // A read site that meets several receivers keeps a bounded
            // chain of records from the one in its global, each a complete
            // set of proofs for the site's key. On that first record, HINT
            // is the receiver layout the miss kernel last met, which the
            // hit entry tests first, and BUDGET counts the visits the miss
            // kernel may still spend learning nothing before the entry
            // answers unrecorded receivers through the call-free walk.
            // Neither word proves anything. See `cache/entry.rs`.
            NEXT: GcRef<OwnDataReadCache>, Mutable, Nullable;
            HINT: I32Value, Mutable, NonNullable;
            BUDGET: I32Value, Mutable, NonNullable;
        }
        // One flat table per ProgramInstance, indexed by site.
        array OwnDataReadCacheTable => OwnDataReadCacheTableSchema { ELEMENT: GcRef<OwnDataReadCache>, Mutable, Nullable; }
        // An instanceof site's record, made once for the first right-hand
        // side the site meets. A usable record names a function whose own
        // "prototype" is a non-writable, non-configurable data property
        // holding an object, and whose [[Prototype]] EDGE was a Realm's
        // %Function.prototype%, or a function object (EDGE_HEADER its
        // header) whose [[Prototype]] was: its header, those edges and that
        // value. A direct edge repeats C's header as EDGE_HEADER, so a usable
        // record has both headers. HAS_INSTANCE is the well-known Symbol,
        // whose hash identity the site reads. TERMINAL, when present, is
        // that Realm's %Object.prototype%, read as an ordinary object with an
        // immutable null [[Prototype]]: a chain that reaches it ends there.
        // A declined record names no CONSTRUCTOR and holds nothing else. See
        // `operations/has_instance/site.rs`.
        struct InstanceofSiteRecord => InstanceofSiteRecordSchema {
            CONSTRUCTOR: AnyGcRef, Immutable, Nullable;
            HEADER: GcRef<OrdinaryObject>, Immutable, Nullable;
            EDGE: GcRef<JavaScriptObject>, Immutable, Nullable;
            EDGE_HEADER: GcRef<OrdinaryObject>, Immutable, Nullable;
            FUNCTION_PROTOTYPE: GcRef<JavaScriptObject>, Immutable, Nullable;
            PROTOTYPE: GcRef<JavaScriptObject>, Immutable, Nullable;
            HAS_INSTANCE: GcRef<SymbolValue>, Immutable, Nullable;
            TERMINAL: GcRef<JavaScriptObject>, Immutable, Nullable;
        }
        struct OrdinaryPropertyStorage: ObjectPropertyStorage => OrdinaryPropertyStorageSchema {
            ENTRIES: GcRef<PropertyTable>, Mutable, NonNullable;
            LENGTH: I32Value, Mutable, NonNullable;
            INDEX: GcRef<OrdinaryPropertyIndex>, Mutable, NonNullable;
        }
        // Zero is empty; other buckets are ordered entry positions plus one.
        array OrdinaryPropertyIndex => OrdinaryPropertyIndexSchema { ELEMENT: I32Value, Mutable, NonNullable; }
        array IndexedTable => IndexedTableSchema { ELEMENT: GcRef<PropertyDescriptor>, Mutable, Nullable; }
        array PackedValueTable => PackedValueTableSchema { ELEMENT: AnyGcRef, Mutable, Nullable; }
        array NumberBitsI64Array => NumberBitsI64ArraySchema { ELEMENT: I64Value, Mutable, NonNullable; }
        array NumberPresenceU64Array => NumberPresenceU64ArraySchema { ELEMENT: I64Value, Mutable, NonNullable; }
        struct ArrayIndexEntry => ArrayIndexEntrySchema {
            INDEX: I64Value, Immutable, NonNullable;
            DESCRIPTOR: GcRef<PropertyDescriptor>, Mutable, NonNullable;
            NEXT: GcRef<ArrayIndexEntry>, Mutable, Nullable;
        }
        array ArrayIndexBucketTable => ArrayIndexBucketTableSchema { ELEMENT: GcRef<ArrayIndexEntry>, Mutable, Nullable; }
        // Private mutable construction; published snapshots expose reads only.
        array ArrayIndexKeyTable => ArrayIndexKeyTableSchema { ELEMENT: I64Value, Mutable, NonNullable; }

        array ValueArray => ValueArraySchema { ELEMENT: GcRef<StoredValue>, Mutable, NonNullable; }
        // Compiler-owned exact-sum scratch; never a JavaScript value or a
        // published BigInt magnitude.
        array MathSumPreciseLimbArray => MathSumPreciseLimbArraySchema { ELEMENT: I64Value, Mutable, NonNullable; }
        struct ArrayFlattenFrame => ArrayFlattenFrameSchema {
            SOURCE: GcRef<StoredValue>, Immutable, NonNullable;
            INDEX: I64Value, Mutable, NonNullable;
            LENGTH: I64Value, Immutable, NonNullable;
            DEPTH: F64Value, Immutable, NonNullable;
            MAPPING: bool, Immutable, NonNullable;
            PARENT: GcRef<ArrayFlattenFrame>, Immutable, Nullable;
        }
        // Private argument vectors retained by suspended source temporaries.
        array PrivateArgumentListTable => PrivateArgumentListTableSchema { ELEMENT: GcRef<ValueArray>, Mutable, Nullable; }
        // Internal ArgumentListEvaluation construction; never a JS value.
        struct ArgumentListNode => ArgumentListNodeSchema {
            VALUE: GcRef<StoredValue>, Immutable, NonNullable;
            NEXT: GcRef<ArgumentListNode>, Mutable, Nullable;
        }
        struct PrivateElement => PrivateElementSchema {
            NAME: GcRef<PrivateName>, Immutable, NonNullable;
            KIND: PrivateElementKind, Immutable, NonNullable;
            FIELD_VALUE: GcRef<StoredValue>, Mutable, Nullable;
            METHOD: GcRef<StoredValue>, Immutable, Nullable;
            GETTER: GcRef<StoredValue>, Immutable, Nullable;
            SETTER: GcRef<StoredValue>, Immutable, Nullable;
        }
        array PrivateElementTable => PrivateElementTableSchema { ELEMENT: GcRef<PrivateElement>, Mutable, Nullable; }
        struct ExecutableCode => ExecutableCodeSchema {
            SOURCE_ID: I64Value, Immutable, NonNullable;
            KIND: ExecutableCodeKind, Immutable, NonNullable;
            STANDARD_BUILTIN: Option<scriptw_ir::StandardBuiltinId>, Immutable, NonNullable;
            HOST_BUILTIN: Option<scriptw_ir::HostBuiltinId>, Immutable, NonNullable;
            PROTOCOL: scriptw_ir::FunctionProtocolIr, Immutable, NonNullable;
            CLASS_ELEMENT_EXECUTION: scriptw_ir::ClassElementExecutionKind, Immutable, NonNullable;
            ORDINARY_ENTRY: GcFunctionRef<OrdinaryCallable>, Immutable, Nullable;
            GENERATOR_ENTRY: GcFunctionRef<GeneratorCallable>, Immutable, Nullable;
            ASYNC_ENTRY: GcFunctionRef<AsyncCallable>, Immutable, Nullable;
            ASYNC_GENERATOR_ENTRY: GcFunctionRef<AsyncGeneratorCallable>, Immutable, Nullable;
            BINARY_NUMERIC_ENTRY: GcFunctionRef<BinaryNumericCallback>, Immutable, Nullable;
            LOCAL_ARGUMENTS_ENTRY: GcFunctionRef<LocalArgumentsCallable>, Immutable, Nullable;
            WIDE_LOCAL_ARGUMENTS_ENTRY: GcFunctionRef<WideLocalArgumentsCallable>, Immutable, Nullable;
            EXTENDED_LOCAL_ARGUMENTS_ENTRY: GcFunctionRef<ExtendedLocalArgumentsCallable>, Immutable, Nullable;
            COUNTED_NARROW_ENTRY: GcFunctionRef<CountedNarrowCallable>, Immutable, Nullable;
            COUNTED_NARROW_FORMALS: I32Value, Immutable, NonNullable;
        }
        struct FunctionObject: JavaScriptObject => FunctionObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            CODE: GcRef<ExecutableCode>, Immutable, NonNullable;
            CONTEXT: GcRef<FunctionContext>, Immutable, NonNullable;
            // Null only for a source function whose text is still its
            // defining P's unresolved literal TO_STRING_LITERAL (a P-local
            // ordinal, read only then); toString resolves it through that P.
            TO_STRING: GcRef<StringValue>, Immutable, Nullable;
            TO_STRING_LITERAL: I32Value, Immutable, NonNullable;
            PUBLIC_PROTOTYPE_CACHE: GcRef<StoredValue>, Mutable, NonNullable;
            STRICT: bool, Immutable, NonNullable;
            CLASS_HERITAGE: scriptw_ir::ClassHeritageKind, Immutable, NonNullable;
            DERIVED_CONSTRUCTOR: bool, Immutable, NonNullable;
            SYNTHETIC_DEFAULT_DERIVED: bool, Immutable, NonNullable;
            USES_SUPER: bool, Immutable, NonNullable;
            THIS_BEFORE_SUPER: bool, Immutable, NonNullable;
            IS_HTMLDDA: bool, Immutable, NonNullable;
            TYPED_ARRAY_ELEMENT_KIND: Option<crate::module::TypedArrayElementKind>, Immutable, NonNullable;
            LEGACY_CALLER: GcRef<LegacyReflectionPropertyState>, Mutable, Nullable;
            LEGACY_ARGUMENTS: GcRef<LegacyReflectionPropertyState>, Mutable, Nullable;
        }
        // A callable owns its original marker identity for each optional
        // legacy data property. Definition snapshots the marker if its
        // value is retained. The state owns no descriptor or JS snapshot.
        struct LegacyReflectionPropertyState => LegacyReflectionPropertyStateSchema {
            MARKER: GcRef<PropertyValue>, Immutable, NonNullable;
        }
        // One physical P instance's code/data owner. These references are never
        // published through the shared runtime's mutable program globals.
        struct ProgramInstance => ProgramInstanceSchema {
            PREPARED_DYNAMIC_FUNCTION: GcFunctionRef<PreparedDynamicFunctionHook>, Immutable, Nullable;
            PREPARED_SCRIPT: GcFunctionRef<PreparedScriptHook>, Immutable, Nullable;
            REALM_MODULE_IMPORT: GcFunctionRef<RealmModuleImportHook>, Immutable, Nullable;
            MODULE_BODY_REACTION: GcFunctionRef<ModuleBodyReactionHook>, Immutable, Nullable;
            REGEXP_PROGRAM_CANDIDATE: GcFunctionRef<RegExpProgramCandidateHook>, Immutable, Nullable;
            LITERAL_RESOLVE: GcFunctionRef<ProgramLiteralResolveHook>, Immutable, Nullable;
            // Each slot stays null until its literal's first use; only this
            // P's LITERAL_RESOLVE publishes it, from LITERAL_DESCRIPTORS' row.
            LITERAL_STRINGS: GcRef<PooledStringTable>, Immutable, NonNullable;
            LITERAL_DESCRIPTORS: GcRef<ImmutableByteArray>, Immutable, NonNullable;
            LITERAL_BASE: I32Value, Immutable, NonNullable;
            LITERAL_COUNT: I32Value, Immutable, NonNullable;
            METADATA: GcRef<ImmutableByteArray>, Immutable, NonNullable;
            LANGUAGE_FEATURE_POLICY: scriptw_ir::LanguageFeaturePolicy, Immutable, NonNullable;
            NATIVE_SOURCE_PAYLOAD: GcRef<NativeSourcePayloadArray>, Immutable, Nullable;
            COMPACT_SHAPES: GcRef<CompactShapePageTable>, Mutable, Nullable;
            OWN_DATA_READ_CACHES: GcRef<OwnDataReadCacheTable>, Mutable, Nullable;
            SPLIT_JOIN_PLANS: GcRef<SplitJoinPlanPageTable>, Mutable, Nullable;
        }
        // Completed captures are immutable. The actual function/context cycle
        // is closed only after function allocation, so its back edge is mutable.
        struct FunctionContext => FunctionContextSchema {
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            LEXICAL_ENVIRONMENT: GcRef<Environment>, Immutable, Nullable;
            PRIVATE_ENVIRONMENT: GcRef<PrivateEnvironment>, Immutable, Nullable;
            ACTIVE_FUNCTION: GcRef<FunctionObject>, Mutable, Nullable;
            HOME_OBJECT: GcRef<StoredValue>, Immutable, NonNullable;
            FIELD_KEYS: GcRef<ValueArray>, Immutable, Nullable;
            TEMPLATE_SOURCE: GcRef<TemplateSource>, Immutable, Nullable;
            BUILTIN_CAPTURE: GcRef<BuiltinClosureCapture>, Immutable, Nullable;
            INSTANCE_PRIVATE_METHODS: GcRef<PrivateElementTable>, Immutable, Nullable;
            // JavaScript captures Some(defining P); R-native code explicitly
            // inherits the caller's effective program operand on each entry.
            DEFINING_PROGRAM: GcRef<ProgramInstance>, Immutable, Nullable;
            INSTANCE_ELEMENTS_INITIALIZER: GcFunctionRef<InitializeInstanceElementsHook>, Immutable, Nullable;
        }
        struct BoundFunction: JavaScriptObject => BoundFunctionSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            TARGET: GcRef<StoredValue>, Immutable, NonNullable;
            THIS_VALUE: GcRef<StoredValue>, Immutable, NonNullable;
            ARGUMENTS: GcRef<ValueArray>, Immutable, NonNullable;
            CONSTRUCTABLE: bool, Immutable, NonNullable;
            FAST_CALL_KIND: I32Value, Immutable, NonNullable;
            DIRECT_TARGET: GcRef<FunctionObject>, Immutable, Nullable;
        }
        struct ProxyObject: JavaScriptObject => ProxyObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            TARGET: GcRef<StoredValue>, Mutable, NonNullable;
            HANDLER: GcRef<StoredValue>, Mutable, NonNullable;
            CALL_CAPABILITY: ProxyCallCapability, Immutable, NonNullable;
        }
        struct PrimitiveBox: JavaScriptObject => PrimitiveBoxSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            PRIMITIVE: GcRef<StoredValue>, Immutable, NonNullable;
        }
        struct ArgumentsObject: JavaScriptObject => ArgumentsObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            INDEXED: GcRef<IndexedTable>, Mutable, NonNullable;
            PARAMETER_MAP: GcRef<ArgumentsParameterMap>, Immutable, Nullable;
        }
        struct DateObject: JavaScriptObject => DateObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            TIME_VALUE: F64Value, Mutable, NonNullable;
        }
        // Byte-stream state, queues and callbacks are collector-owned. No host
        // object proxy or JS evaluator participates in stream algorithms.
        struct ReadableStreamObject: JavaScriptObject => ReadableStreamObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            STATE: ReadableStreamState, Mutable, NonNullable;
            STORED_ERROR: GcRef<StoredValue>, Mutable, NonNullable;
            READER: GcRef<ReadableStreamDefaultReaderObject>, Mutable, Nullable;
            CONTROLLER: GcRef<ReadableByteStreamControllerObject>, Mutable, Nullable;
        }
        struct ReadableStreamDefaultReaderObject: JavaScriptObject => ReadableStreamDefaultReaderObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            STREAM: GcRef<ReadableStreamObject>, Mutable, Nullable;
            CLOSED: GcRef<PromiseObject>, Mutable, NonNullable;
            READ_HEAD: GcRef<StreamReadRequest>, Mutable, Nullable;
            READ_TAIL: GcRef<StreamReadRequest>, Mutable, Nullable;
        }
        struct ReadableByteStreamControllerObject: JavaScriptObject => ReadableByteStreamControllerObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            STREAM: GcRef<ReadableStreamObject>, Immutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            SOURCE: GcRef<StoredValue>, Mutable, NonNullable;
            PULL: GcRef<StoredValue>, Mutable, NonNullable;
            CANCEL: GcRef<StoredValue>, Mutable, NonNullable;
            QUEUE_HEAD: GcRef<StreamByteChunk>, Mutable, Nullable;
            QUEUE_TAIL: GcRef<StreamByteChunk>, Mutable, Nullable;
            QUEUE_BYTES: I64Value, Mutable, NonNullable;
            HIGH_WATER_MARK: F64Value, Immutable, NonNullable;
            STARTED: bool, Mutable, NonNullable;
            CLOSE_REQUESTED: bool, Mutable, NonNullable;
            PULLING: bool, Mutable, NonNullable;
            PULL_AGAIN: bool, Mutable, NonNullable;
        }
        struct StreamByteChunk => StreamByteChunkSchema {
            VALUE: GcRef<TypedArrayObject>, Immutable, NonNullable;
            BYTE_LENGTH: I64Value, Immutable, NonNullable;
            NEXT: GcRef<StreamByteChunk>, Mutable, Nullable;
        }
        struct StreamReadRequest => StreamReadRequestSchema {
            PROMISE: GcRef<PromiseObject>, Immutable, NonNullable;
            NEXT: GcRef<StreamReadRequest>, Mutable, Nullable;
        }
        struct EventTargetObject: JavaScriptObject => EventTargetObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            HEAD: GcRef<WebEventListener>, Mutable, Nullable;
            TAIL: GcRef<WebEventListener>, Mutable, Nullable;
            ONABORT: GcRef<WebEventListener>, Mutable, Nullable;
        }
        struct AbortControllerObject: JavaScriptObject => AbortControllerObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            SIGNAL: GcRef<AbortSignalObject>, Immutable, NonNullable;
        }
        struct AbortSignalObject: JavaScriptObject => AbortSignalObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            TARGET: GcRef<EventTargetObject>, Immutable, NonNullable;
            ABORTED: bool, Mutable, NonNullable;
            REASON: GcRef<StoredValue>, Mutable, NonNullable;
            REGISTRATIONS: GcRef<AbortListenerRegistration>, Mutable, Nullable;
        }
        struct AbortListenerRegistration => AbortListenerRegistrationSchema {
            TARGET: GcRef<EventTargetObject>, Immutable, NonNullable;
            LISTENER: GcRef<WebEventListener>, Immutable, NonNullable;
            NEXT: GcRef<AbortListenerRegistration>, Mutable, Nullable;
        }
        struct WebEventListener => WebEventListenerSchema {
            TYPE: GcRef<StringValue>, Immutable, NonNullable;
            CALLBACK: GcRef<StoredValue>, Mutable, NonNullable;
            CAPTURE: bool, Immutable, NonNullable;
            ONCE: bool, Immutable, NonNullable;
            PASSIVE: bool, Immutable, NonNullable;
            REMOVED: bool, Mutable, NonNullable;
            SIGNAL: GcRef<AbortSignalObject>, Immutable, Nullable;
            NEXT: GcRef<WebEventListener>, Mutable, Nullable;
        }
        array WebEventListenerTable => WebEventListenerTableSchema { ELEMENT: GcRef<WebEventListener>, Mutable, Nullable; }
        struct WebEventObject: JavaScriptObject => WebEventObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            TYPE: GcRef<StringValue>, Immutable, NonNullable;
            TARGET: GcRef<StoredValue>, Mutable, NonNullable;
            CURRENT_TARGET: GcRef<StoredValue>, Mutable, NonNullable;
            BUBBLES: bool, Immutable, NonNullable;
            CANCELABLE: bool, Immutable, NonNullable;
            COMPOSED: bool, Immutable, NonNullable;
            TRUSTED: bool, Mutable, NonNullable;
            DISPATCHING: bool, Mutable, NonNullable;
            CANCELED: bool, Mutable, NonNullable;
            PASSIVE: bool, Mutable, NonNullable;
            STOP_IMMEDIATE: bool, Mutable, NonNullable;
        }
        struct DOMExceptionObject: JavaScriptObject => DOMExceptionObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            NAME: GcRef<StringValue>, Immutable, NonNullable;
            MESSAGE: GcRef<StringValue>, Immutable, NonNullable;
        }
        struct ShadowRealmObject: JavaScriptObject => ShadowRealmObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
        }
        struct RegExpObject: JavaScriptObject => RegExpObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            SOURCE: GcRef<StringValue>, Mutable, NonNullable;
            ORIGINAL_FLAGS: GcRef<StringValue>, Mutable, NonNullable;
            PROGRAM: GcRef<RegExpProgram>, Mutable, Nullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            LEGACY_FEATURES_ENABLED: bool, Immutable, NonNullable;
        }
        // Each nullable String is either an available value (including empty)
        // or the proposal's invalidated empty internal-slot marker.
        struct RegExpLegacyState => RegExpLegacyStateSchema {
            INPUT: GcRef<StringValue>, Mutable, Nullable;
            LAST_MATCH: GcRef<StringValue>, Mutable, Nullable;
            LAST_PAREN: GcRef<StringValue>, Mutable, Nullable;
            LEFT_CONTEXT: GcRef<StringValue>, Mutable, Nullable;
            RIGHT_CONTEXT: GcRef<StringValue>, Mutable, Nullable;
            PAREN1: GcRef<StringValue>, Mutable, Nullable;
            PAREN2: GcRef<StringValue>, Mutable, Nullable;
            PAREN3: GcRef<StringValue>, Mutable, Nullable;
            PAREN4: GcRef<StringValue>, Mutable, Nullable;
            PAREN5: GcRef<StringValue>, Mutable, Nullable;
            PAREN6: GcRef<StringValue>, Mutable, Nullable;
            PAREN7: GcRef<StringValue>, Mutable, Nullable;
            PAREN8: GcRef<StringValue>, Mutable, Nullable;
            PAREN9: GcRef<StringValue>, Mutable, Nullable;
        }
        struct RegExpLegacyAccessorContext => RegExpLegacyAccessorContextSchema {
            SLOT: RegExpLegacySlot, Immutable, NonNullable;
        }
        struct Environment => EnvironmentSchema {
            // The Global Environment sets this edge and child Environments
            // inherit it. Reusable mapped parameter records install these
            // two edges on admission and clear them when returned to the pool.
            DEFINING_REALM: GcRef<RealmRecord>, Mutable, Nullable;
            NAMED_BINDINGS: GcRef<NamedBindingTable>, Mutable, Nullable;
            KIND: I32Value, Immutable, NonNullable;
            PARENT: GcRef<Environment>, Mutable, Nullable;
            // Parameter initialization precedes publication of the resumable
            // function-body environment. This strong edge starts absent and is
            // filled once the actual body record exists; ordinary scopes keep null.
            FUNCTION_BODY: GcRef<Environment>, Mutable, Nullable;
            DECLARATIVE: GcRef<DeclarativeEnvironment>, Immutable, Nullable;
            OBJECT: GcRef<ObjectEnvironment>, Immutable, Nullable;
            MODULE: GcRef<ModuleEnvironment>, Immutable, Nullable;
            // A direct Script publishes its caller context after allocating
            // this activation. Capturing arrows retain this exact Environment
            // through their recorded lexical hops; other scopes keep null.
            DIRECT_EVAL_CONTEXT: GcRef<DirectEvalExecutionContext>, Mutable, Nullable;
        }
        struct DeclarativeEnvironment => DeclarativeEnvironmentSchema { CELLS: GcRef<BindingCellTable>, Immutable, NonNullable; }
        struct ObjectEnvironment => ObjectEnvironmentSchema {
            BINDING_OBJECT_CELL: GcRef<BindingCell>, Immutable, NonNullable;
            IS_WITH: bool, Immutable, NonNullable;
        }
        struct ModuleEnvironment => ModuleEnvironmentSchema {
            LOCAL_CELLS: GcRef<BindingCellTable>, Immutable, NonNullable;
            IMPORT_CELLS: GcRef<BindingCellTable>, Immutable, NonNullable;
        }
        struct BindingCell => BindingCellSchema {
            VALUE_SCALAR: I64Value, Mutable, NonNullable;
            VALUE_TAG: I32Value, Mutable, NonNullable;
            VALUE_REFERENCE: AnyGcRef, Mutable, Nullable;
            INITIALIZED: bool, Mutable, NonNullable;
            MUTABLE: bool, Immutable, NonNullable;
            IMMUTABLE_STRICT: bool, Immutable, NonNullable;
            // Module linking fills this edge after named entries have already
            // retained the importing cell. Own initialization/const metadata
            // remains distinct from the ultimate exporter's TDZ/value state.
            TARGET: GcRef<BindingCell>, Mutable, Nullable;
            // Compiler-private ArgumentListEvaluation output, never a JS value.
            ARGUMENT_LIST: GcRef<ValueArray>, Mutable, Nullable;
            CAPTURED_ENVIRONMENT: GcRef<Environment>, Mutable, Nullable;
            SYNC_DISPOSE_CAPABILITY: GcRef<ActivationSyncDisposeCapability>, Mutable, Nullable;
            ASYNC_DISPOSE_CAPABILITY: GcRef<ActivationAsyncDisposeCapability>, Mutable, Nullable;
            // Validated ArrayAccumulatorU64NextIndexSlot state; never a JS Number.
            ARRAY_ACCUMULATION_INDEX: I64Value, Mutable, NonNullable;
            // Compiler-private suspended Reference Record, never a JS value.
            CAPTURED_IDENTIFIER_REFERENCE: GcRef<EnvironmentIdentifierReferenceRecord>, Mutable, Nullable;
            // Actual suspended array-pattern IteratorRecord, never a JS value.
            DESTRUCTURING_ITERATOR_RECORD: GcRef<IteratorRecord>, Mutable, Nullable;
            FOR_IN_ENUMERATION_RECORD: GcRef<ForInEnumerationRecord>, Mutable, Nullable;
        }
        // Capture the exact selected record or cell before the RHS suspends.
        // Resumption restores this record without traversing an altered chain.
        struct EnvironmentIdentifierReferenceRecord => EnvironmentIdentifierReferenceRecordSchema {
            KEY: GcRef<StringValue>, Immutable, NonNullable;
            KIND: I32Value, Immutable, NonNullable;
            RECORD: GcRef<Environment>, Immutable, Nullable;
            ENTRY: GcRef<NamedBinding>, Immutable, Nullable;
            CELL: GcRef<BindingCell>, Immutable, Nullable;
            BASE: GcRef<StoredValue>, Immutable, NonNullable;
        }
        // Local binding metadata never travels with an aliased import cell.
        struct NamedBinding => NamedBindingSchema {
            NAME: GcRef<StringValue>, Immutable, NonNullable;
            CELL: GcRef<BindingCell>, Immutable, NonNullable;
            DELETABLE: bool, Immutable, NonNullable;
            PRESENT: bool, Mutable, NonNullable;
            LEXICAL_CONFLICT: bool, Immutable, NonNullable;
        }
        array NamedBindingTable => NamedBindingTableSchema { ELEMENT: GcRef<NamedBinding>, Mutable, Nullable; }
        array BindingCellTable => BindingCellTableSchema { ELEMENT: GcRef<BindingCell>, Mutable, NonNullable; }
        array ArgumentsParameterMap => ArgumentsParameterMapSchema { ELEMENT: GcRef<BindingCell>, Mutable, Nullable; }
        struct PrivateEnvironment => PrivateEnvironmentSchema {
            PARENT: GcRef<PrivateEnvironment>, Immutable, Nullable;
            CLASS_SCOPE: I64Value, Immutable, NonNullable;
            NAMES: GcRef<PrivateNameTable>, Immutable, NonNullable;
        }
        struct StringValue => StringValueSchema {
            // Raw UTF-16 hash, before the property/collection key tag mix.
            // Zero is unprepared; a real zero hash is safely recomputed.
            // Keep the 8-byte field first to avoid copying-GC padding.
            RAW_KEY_HASH: I64Value, Mutable, NonNullable;
            CODE_UNITS: GcRef<CodeUnitArray>, Immutable, NonNullable;
            // Where a dictionary last held an entry keyed by this very String
            // object. Only a guess: a lookup uses it after finding this
            // object as the key of the live entry at that position.
            ENTRY_HINT: I32Value, Mutable, NonNullable;
        }
        array CodeUnitArray => CodeUnitArraySchema { ELEMENT: I16Value, Mutable, NonNullable; }
        struct BigIntValue => BigIntValueSchema {
            NEGATIVE: bool, Immutable, NonNullable;
            LIMBS: GcRef<BigIntLimbArray>, Immutable, NonNullable;
        }
        array SplitJoinPlanTable => SplitJoinPlanTableSchema { ELEMENT: GcRef<PooledStringTable>, Mutable, Nullable; }
        array SplitJoinPlanPageTable => SplitJoinPlanPageTableSchema { ELEMENT: GcRef<SplitJoinPlanTable>, Mutable, Nullable; }
        array PooledStringTable => PooledStringTableSchema { ELEMENT: GcRef<StringValue>, Mutable, Nullable; }
        array WellKnownSymbolTable => WellKnownSymbolTableSchema { ELEMENT: GcRef<SymbolValue>, Mutable, Nullable; }
        array RegisteredSymbolTable => RegisteredSymbolTableSchema { ELEMENT: GcRef<SymbolValue>, Mutable, NonNullable; }
        array BigIntLimbArray => BigIntLimbArraySchema { ELEMENT: I64Value, Mutable, NonNullable; }
        struct SymbolValue => SymbolValueSchema {
            DESCRIPTION: GcRef<StringValue>, Immutable, Nullable;
            REGISTRY_KEY: GcRef<StringValue>, Immutable, Nullable;
            KEY_HASH_ID: I64Value, Mutable, NonNullable;
        }
        struct ArrayObject: JavaScriptObject => ArrayObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            LENGTH_WRITABLE: bool, Mutable, NonNullable;
            LENGTH: I64Value, Mutable, NonNullable;
            // Occupancy and packed/descriptor backing belong to this actual
            // Array, independently of its observable length. Keep wide fields
            // together so the pinned copying collector needs only 64 bytes.
            COUNT: I64Value, Mutable, NonNullable;
            BUCKETS: GcRef<ArrayIndexBucketTable>, Mutable, NonNullable;
            DENSE: GcRef<IndexedTable>, Mutable, NonNullable;
            MODE: ArrayIndexedStorageMode, Mutable, NonNullable;
            NUMBERS: GcRef<NumberBitsI64Array>, Mutable, NonNullable;
            NUMBER_PRESENT: GcRef<NumberPresenceU64Array>, Mutable, NonNullable;
            VALUES: GcRef<PackedValueTable>, Mutable, Nullable;
        }
        struct ArrayBuffer: JavaScriptObject => ArrayBufferSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            // Private backing rounds physical extent up to eight bytes; null is detached.
            BYTES: GcRef<ByteArray>, Mutable, Nullable;
            MAX_BYTE_LENGTH: I64Value, Immutable, NonNullable;
            DETACH_KEY: GcRef<StoredValue>, Mutable, NonNullable;
            RESIZABLE: bool, Immutable, NonNullable;
            IMMUTABLE: bool, Immutable, NonNullable;
            // Exact active byte length is independent of rounded backing extent.
            BYTE_LENGTH: I64Value, Mutable, NonNullable;
        }
        array ByteArray => ByteArraySchema { ELEMENT: I8Value, Mutable, NonNullable; }
        struct TextEncoderObject: JavaScriptObject => TextEncoderObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
        }
        struct TextDecoderObject: JavaScriptObject => TextDecoderObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            FATAL: bool, Immutable, NonNullable;
            IGNORE_BOM: bool, Immutable, NonNullable;
            BOM_SEEN: bool, Mutable, NonNullable;
            STREAMING: bool, Mutable, NonNullable;
            PENDING: GcRef<ByteArray>, Mutable, NonNullable;
        }
        struct SharedArrayBuffer: JavaScriptObject => SharedArrayBufferSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            BACKING_RESOURCE: GcRef<HostResource>, Immutable, NonNullable;
        }
        struct BufferView => BufferViewSchema {
            BUFFER: GcRef<BufferOwner>, Immutable, NonNullable;
            BYTE_OFFSET: I64Value, Immutable, NonNullable;
            FIXED_BYTE_LENGTH: I64Value, Immutable, NonNullable;
            LENGTH_TRACKING: bool, Immutable, NonNullable;
        }
        struct DataViewObject: JavaScriptObject => DataViewObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            VIEW: GcRef<BufferView>, Immutable, NonNullable;
        }
        struct TypedArrayObject: JavaScriptObject => TypedArrayObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            VIEW: GcRef<BufferView>, Immutable, NonNullable;
            ELEMENT_KIND: crate::module::TypedArrayElementKind, Immutable, NonNullable;
        }
        // Private ForIn cursor. Null current denotes completion. Captured compact
        // storage owns an immutable key snapshot; otherwise absent keys means
        // this prototype level has not observed OwnPropertyKeys yet. A nonnull
        // visited Set permanently commits the cursor to generic enumeration.
        // Before that, a <=64-entry initial snapshot records descriptor-found
        // String keys in PREFIX_FOUND_BITS, including nonenumerables.
        struct ForInEnumerationRecord => ForInEnumerationRecordSchema {
            CURRENT: GcRef<StoredValue>, Mutable, NonNullable;
            REMAINING_KEYS: GcRef<PropertyKeyTable>, Mutable, Nullable;
            NEXT_KEY: I32Value, Mutable, NonNullable;
            VISITED_SET: GcRef<SetObject>, Mutable, Nullable;
            COMPACT_STORAGE: GcRef<CompactDataStorage>, Mutable, Nullable;
            PREFIX_FOUND_BITS: I64Value, Mutable, NonNullable;
        }
        struct IteratorRecord => IteratorRecordSchema {
            ITERATOR: GcRef<StoredValue>, Immutable, NonNullable;
            NEXT_METHOD: GcRef<StoredValue>, Immutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
        }
        struct CompletionRecord => CompletionRecordSchema {
            KIND: crate::emit::CompletionKind, Mutable, NonNullable;
            VALUE: GcRef<StoredValue>, Mutable, NonNullable;
            TARGET: I32Value, Mutable, NonNullable;
            NEXT: GcRef<CompletionRecord>, Mutable, Nullable;
            RETURN_STAGE: AsyncGeneratorReturnStage, Immutable, NonNullable;
        }
        struct InvocationFrame => InvocationFrameSchema {
            FUNCTION: GcRef<FunctionObject>, Immutable, NonNullable;
            ENVIRONMENT: GcRef<Environment>, Mutable, Nullable;
            LEXICAL_ENVIRONMENT: GcRef<Environment>, Mutable, Nullable;
            INVOCATION_ENVIRONMENT: GcRef<Environment>, Mutable, Nullable;
            THIS_VALUE: GcRef<StoredValue>, Immutable, NonNullable;
            NEW_TARGET: GcRef<StoredValue>, Immutable, NonNullable;
            ARGUMENTS: GcRef<ValueArray>, Immutable, NonNullable;
            LOCALS: GcRef<ValueArray>, Mutable, NonNullable;
            PRIVATE_ARGUMENT_LISTS: GcRef<PrivateArgumentListTable>, Mutable, NonNullable;
            PENDING_COMPLETION: GcRef<CompletionRecord>, Mutable, Nullable;
            PENDING_COMPLETION_DEPTH: I64Value, Mutable, NonNullable;
            ASSIGNMENT_TARGET: GcRef<StoredValue>, Mutable, NonNullable;
            ASSIGNMENT_KEY: GcRef<StoredValue>, Mutable, NonNullable;
            INITIALIZED: bool, Mutable, NonNullable;
            FOR_AWAIT_ITERATORS: GcRef<ForAwaitIteratorTable>, Mutable, Nullable;
        }
        struct GeneratorActivation => GeneratorActivationSchema {
            FRAME: GcRef<InvocationFrame>, Immutable, NonNullable;
            RESUME_VALUE: GcRef<StoredValue>, Mutable, NonNullable;
            RESUME_KIND: crate::heap::GeneratorResumeKind, Mutable, NonNullable;
            DELEGATE: GcRef<GeneratorDelegate>, Mutable, Nullable;
            RESUME_POINT: I32Value, Mutable, NonNullable;
            STATUS: crate::heap::GeneratorState, Mutable, NonNullable;
        }
        struct GeneratorObject: JavaScriptObject => GeneratorObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            ACTIVATION: GcRef<GeneratorActivation>, Immutable, NonNullable;
        }
        struct AsyncActivation => AsyncActivationSchema {
            FRAME: GcRef<InvocationFrame>, Immutable, NonNullable;
            RESUME_VALUE: GcRef<StoredValue>, Mutable, NonNullable;
            RESUME_COMPLETION: AwaitCompletionKind, Mutable, NonNullable;
            PROMISE: GcRef<PromiseObject>, Immutable, NonNullable;
            RESUME_POINT: I32Value, Mutable, NonNullable;
            COMPLETED: bool, Mutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            MODULE_ENTRY_MODE: crate::heap::AsyncModuleEntryMode, Mutable, NonNullable;
        }
        struct AsyncGeneratorActivation => AsyncGeneratorActivationSchema {
            FRAME: GcRef<InvocationFrame>, Immutable, NonNullable;
            RESUME_VALUE: GcRef<StoredValue>, Mutable, NonNullable;
            RESUME_KIND: crate::heap::AsyncGeneratorResumeKind, Mutable, NonNullable;
            DELEGATE: GcRef<GeneratorDelegate>, Mutable, Nullable;
            REQUEST_HEAD: GcRef<AsyncGeneratorRequest>, Mutable, Nullable;
            REQUEST_TAIL: GcRef<AsyncGeneratorRequest>, Mutable, Nullable;
            ACTIVE_REQUEST: GcRef<AsyncGeneratorRequest>, Mutable, Nullable;
            RESUME_POINT: I32Value, Mutable, NonNullable;
            EXECUTION_STATE: crate::heap::AsyncGeneratorExecutionState, Mutable, NonNullable;
            BODY_STATUS: crate::heap::AsyncGeneratorBodyStatus, Mutable, NonNullable;
            BODY_RESULT: GcRef<StoredValue>, Mutable, NonNullable;
            RETURN_STAGE: AsyncGeneratorReturnStage, Mutable, NonNullable;
        }
        struct AsyncGeneratorObject: JavaScriptObject => AsyncGeneratorObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            ACTIVATION: GcRef<AsyncGeneratorActivation>, Immutable, NonNullable;
        }
        struct AsyncGeneratorRequest => AsyncGeneratorRequestSchema {
            COMPLETION_KIND: crate::heap::AsyncGeneratorRequestCompletionKind, Immutable, NonNullable;
            COMPLETION_VALUE: GcRef<StoredValue>, Immutable, NonNullable;
            CAPABILITY: GcRef<PromiseCapability>, Immutable, NonNullable;
            PROMISE: GcRef<PromiseObject>, Immutable, NonNullable;
            NEXT: GcRef<AsyncGeneratorRequest>, Mutable, Nullable;
        }
        struct PromiseObject: JavaScriptObject => PromiseObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            RESULT: GcRef<StoredValue>, Mutable, NonNullable;
            REACTIONS_HEAD: GcRef<PendingJob>, Mutable, Nullable;
            REACTIONS_TAIL: GcRef<PendingJob>, Mutable, Nullable;
            STATE: crate::heap::PromiseState, Mutable, NonNullable;
            HANDLED: bool, Mutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            HOST_DATA: GcRef<HostResource>, Mutable, Nullable;
            UNHANDLED_NEXT: GcRef<PromiseObject>, Mutable, Nullable;
        }
        struct PromiseCapability => PromiseCapabilitySchema {
            PROMISE: GcRef<StoredValue>, Immutable, NonNullable;
            RESOLVE: GcRef<StoredValue>, Immutable, NonNullable;
            REJECT: GcRef<StoredValue>, Immutable, NonNullable;
            INTRINSIC_PROMISE: GcRef<PromiseObject>, Immutable, Nullable;
            ALREADY_RESOLVED: bool, Mutable, NonNullable;
        }
        struct AsyncFromSyncIteratorContinuation => AsyncFromSyncIteratorContinuationSchema {
            PROMISE: GcRef<PromiseObject>, Immutable, NonNullable;
            ITERATOR: GcRef<IteratorRecord>, Immutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            DONE: bool, Immutable, NonNullable;
            CLOSE_ON_REJECTION: bool, Immutable, NonNullable;
        }
        struct PendingJob => PendingJobSchema {
            NEXT: GcRef<PendingJob>, Mutable, Nullable;
            REALM: GcRef<RealmRecord>, Mutable, Nullable;
            ASYNC_CONTEXT: GcRef<StoredValue>, Mutable, Nullable;
        }
        struct PromiseReaction: PendingJob => PromiseReactionSchema {
            NEXT: GcRef<PendingJob>, Mutable, Nullable;
            REALM: GcRef<RealmRecord>, Mutable, Nullable;
            ASYNC_CONTEXT: GcRef<StoredValue>, Mutable, Nullable;
            ARGUMENT: GcRef<StoredValue>, Mutable, Nullable;
            REJECTED: bool, Mutable, NonNullable;
            CALLBACK_KIND: crate::heap::PromiseReactionCallbackKind, Immutable, NonNullable;
            HANDLER: GcRef<StoredValue>, Mutable, Nullable;
            REJECT_HANDLER: GcRef<StoredValue>, Mutable, Nullable;
            CAPABILITY: GcRef<PromiseCapability>, Immutable, Nullable;
            ASYNC_GENERATOR: GcRef<AsyncGeneratorActivation>, Immutable, Nullable;
            MODULE: GcRef<ModuleRecord>, Immutable, Nullable;
            MODULE_JOIN: GcRef<ModuleJoin>, Immutable, Nullable;
            ASYNC_FROM_SYNC: GcRef<AsyncFromSyncIteratorContinuation>, Immutable, Nullable;
        }
        struct PromiseAwaitContinuation: PendingJob => PromiseAwaitContinuationSchema {
            NEXT: GcRef<PendingJob>, Mutable, Nullable;
            REALM: GcRef<RealmRecord>, Mutable, Nullable;
            ASYNC_CONTEXT: GcRef<StoredValue>, Mutable, Nullable;
            ACTIVATION: GcRef<AsyncActivation>, Immutable, NonNullable;
            ARGUMENT: GcRef<StoredValue>, Mutable, Nullable;
            REJECTED: bool, Mutable, NonNullable;
        }
        struct StreamFulfillmentJob: PendingJob => StreamFulfillmentJobSchema {
            NEXT: GcRef<PendingJob>, Mutable, Nullable;
            REALM: GcRef<RealmRecord>, Mutable, Nullable;
            ASYNC_CONTEXT: GcRef<StoredValue>, Mutable, Nullable;
            CONTROLLER: GcRef<ReadableByteStreamControllerObject>, Immutable, NonNullable;
            START: bool, Immutable, NonNullable;
        }
        struct PromiseCallbackJob: PendingJob => PromiseCallbackJobSchema {
            NEXT: GcRef<PendingJob>, Mutable, Nullable;
            REALM: GcRef<RealmRecord>, Mutable, Nullable;
            ASYNC_CONTEXT: GcRef<StoredValue>, Mutable, Nullable;
            KIND: crate::heap::PromiseJobKind, Immutable, NonNullable;
            THENABLE: GcRef<PromiseThenableJob>, Immutable, Nullable;
            REGISTRY: GcRef<FinalizationRegistryObject>, Immutable, Nullable;
            CALLBACK: GcRef<StoredValue>, Immutable, Nullable;
        }
        struct TimerTask => TimerTaskSchema {
            CALLBACK: GcRef<StoredValue>, Immutable, NonNullable;
            ARGUMENTS: GcRef<ValueArray>, Immutable, NonNullable;
            OWNER_REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            DEADLINE: I64Value, Immutable, NonNullable;
            ID: I64Value, Immutable, NonNullable;
            NESTING: I64Value, Immutable, NonNullable;
            CANCELLED: bool, Mutable, NonNullable;
            NEXT: GcRef<TimerTask>, Mutable, Nullable;
            ASYNC_CONTEXT: GcRef<StoredValue>, Mutable, Nullable;
        }
        struct TimerQueue => TimerQueueSchema {
            HEAD: GcRef<TimerTask>, Mutable, Nullable;
            NEXT_ID: I64Value, Mutable, NonNullable;
            NESTING: I64Value, Mutable, NonNullable;
        }
        // CreateRealm allocates an empty record before installing globals and
        // the environment's strong back edge to this Realm.
        struct RealmRecord => RealmRecordSchema {
            REALM_ID: I64Value, Immutable, NonNullable;
            AGENT_ID: I64Value, Immutable, NonNullable;
            GLOBAL_OBJECT: GcRef<StoredValue>, Mutable, Nullable;
            GLOBAL_THIS: GcRef<StoredValue>, Mutable, Nullable;
            GLOBAL_ENVIRONMENT: GcRef<Environment>, Mutable, Nullable;
            INTRINSICS: GcRef<IntrinsicTable>, Immutable, NonNullable;
            HOST_HOOKS: GcRef<HostResource>, Immutable, Nullable;
            MODULES: GcRef<ModuleGraph>, Mutable, Nullable;
            TEMPLATE_REGISTRY: GcRef<TemplateSource>, Mutable, Nullable;
            REGEXP_LEGACY: GcRef<RegExpLegacyState>, Mutable, Nullable;
            TEMPORAL_STATE: crate::heap::TemporalInitializationState, Mutable, NonNullable;
            TEMPORAL_NAMESPACE: GcRef<StoredValue>, Mutable, Nullable;
            INTL_STATE: crate::heap::IntlInitializationState, Mutable, NonNullable;
            INTL_NAMESPACE: GcRef<StoredValue>, Mutable, Nullable;
            BINARY_DATA_STATE: crate::heap::BinaryDataInitializationState, Mutable, NonNullable;
            ERROR_STATE: crate::heap::ErrorInitializationState, Mutable, NonNullable;
            DATE_STATE: crate::heap::DateInitializationState, Mutable, NonNullable;
            REGEXP_STATE: crate::heap::RegExpInitializationState, Mutable, NonNullable;
            // Null until the Realm's intrinsics are complete; written once,
            // by objects/realm_protectors.rs, which alone reads it.
            PROTECTORS: GcRef<RealmProtectors>, Mutable, Nullable;
        }
        // The Realm's protected intrinsic prototypes, recorded once when its
        // intrinsics are complete. Each *_ROWS is the intrinsic storage the
        // prototype's header held then (null when it held none): a header
        // still holding the same storage still has exactly those rows,
        // because every structural edit replaces the storage. Only
        // objects/realm_protectors.rs constructs or reads this record.
        // OBJECT_PROTOTYPE_ROWS is recorded only when they are the rows of
        // the %Object.prototype% layout and that header's [[Prototype]] is
        // its immutable null.
        struct RealmProtectors => RealmProtectorsSchema {
            OBJECT_PROTOTYPE: GcRef<OrdinaryObject>, Immutable, NonNullable;
            OBJECT_PROTOTYPE_ROWS: GcRef<IntrinsicPropertyStorage>, Immutable, Nullable;
            FUNCTION_PROTOTYPE: GcRef<FunctionObject>, Immutable, NonNullable;
            FUNCTION_PROTOTYPE_ROWS: GcRef<IntrinsicPropertyStorage>, Immutable, Nullable;
            ARRAY_PROTOTYPE: GcRef<ArrayObject>, Immutable, NonNullable;
            ARRAY_PROTOTYPE_ROWS: GcRef<IntrinsicPropertyStorage>, Immutable, Nullable;
            STRING_PROTOTYPE: GcRef<PrimitiveBox>, Immutable, NonNullable;
            STRING_PROTOTYPE_ROWS: GcRef<IntrinsicPropertyStorage>, Immutable, Nullable;
        }
        // Opt-in host observations retain actual Realm records without adding
        // a JavaScript property or consulting mutable globals/prototypes.
        struct SnapshotRealmInventory => SnapshotRealmInventorySchema {
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            PREVIOUS: GcRef<SnapshotRealmInventory>, Immutable, Nullable;
        }
        array IntrinsicTable => IntrinsicTableSchema { ELEMENT: GcRef<StoredValue>, Mutable, NonNullable; }
        struct ModuleRecord => ModuleRecordSchema {
            GRAPH: GcRef<ModuleGraph>, Immutable, NonNullable;
            FUNCTION: GcRef<FunctionObject>, Mutable, Nullable;
            REALM: GcRef<RealmRecord>, Mutable, Nullable;
            ENVIRONMENT: GcRef<Environment>, Mutable, Nullable;
            NAMESPACE_CELL: GcRef<BindingCell>, Immutable, NonNullable;
            DEFERRED_NAMESPACE_CELL: GcRef<BindingCell>, Immutable, NonNullable;
            SOURCE_CELL: GcRef<BindingCell>, Immutable, NonNullable;
            ACTIVATION_KIND: crate::heap::ModuleActivationKind, Mutable, NonNullable;
            GENERATOR: GcRef<GeneratorActivation>, Mutable, Nullable;
            ASYNC_ACTIVATION: GcRef<AsyncActivation>, Mutable, Nullable;
            REQUESTS: GcRef<ModuleRequestTable>, Mutable, Nullable;
            CYCLE_ROOT: GcRef<ModuleRecord>, Mutable, Nullable;
            EVALUATION_PROMISE: GcRef<PromiseObject>, Mutable, Nullable;
            STATE: crate::heap::ModuleEvaluationState, Mutable, NonNullable;
            COMPLETION: crate::heap::ModuleEvaluationCompletion, Mutable, NonNullable;
            BODY_STATE: crate::heap::ModuleBodyState, Mutable, NonNullable;
            ERROR: GcRef<StoredValue>, Mutable, NonNullable;
            DFS_INDEX: I64Value, Mutable, NonNullable;
            DFS_ANCESTOR: I64Value, Mutable, NonNullable;
            ASYNC_ORDER: I64Value, Mutable, NonNullable;
            PENDING_ASYNC_DEPENDENCIES: I64Value, Mutable, NonNullable;
            ASYNC_PARENTS_HEAD: GcRef<ModuleParent>, Mutable, Nullable;
            ASYNC_PARENTS_TAIL: GcRef<ModuleParent>, Mutable, Nullable;
        }
        array ModuleRegistry => ModuleRegistrySchema { ELEMENT: GcRef<ModuleRecord>, Mutable, Nullable; }
        struct HostResource => HostResourceSchema {
            KIND: HostResourceKind, Immutable, NonNullable;
            RESOURCE: ExternalResourceRef, Immutable, NonNullable;
        }
        struct TemplateSource => TemplateSourceSchema {
            SOURCE_ID: I64Value, Immutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            SITES: GcRef<TemplateSiteTable>, Immutable, NonNullable;
            NEXT: GcRef<TemplateSource>, Mutable, Nullable;
        }
        array TemplateSiteTable => TemplateSiteTableSchema { ELEMENT: GcRef<ArrayObject>, Mutable, Nullable; }
        struct MapObject: JavaScriptObject => MapObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            ENTRIES: GcRef<MapEntryTable>, Mutable, NonNullable;
            LIVE_COUNT: I64Value, Mutable, NonNullable;
            HISTORY_LENGTH: I64Value, Mutable, NonNullable;
            HASH_INDEX: GcRef<CollectionHashTable>, Mutable, NonNullable;
            ORDINALS: GcRef<NumberBitsI64Array>, Mutable, NonNullable;
            NEXT_ORDINAL: I64Value, Mutable, NonNullable;
            VERSION: I64Value, Mutable, NonNullable;
        }
        struct WeakMapObject: JavaScriptObject => WeakMapObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            TABLE: GcRef<WeakMapTable>, Mutable, Nullable;
        }
        // The registered reference array holds interleaved ephemeron key/value pairs.
        // A zero hash is unused; a nonzero hash with a null key is a tombstone.
        struct WeakMapTable => WeakMapTableSchema {
            HASHES: GcRef<NumberBitsI64Array>, Immutable, NonNullable;
            TAGS: GcRef<CompactTagArray>, Immutable, NonNullable;
            SCALARS: GcRef<CompactScalarArray>, Immutable, NonNullable;
            REFERENCES: GcRef<CompactReferenceArray>, Immutable, NonNullable;
            USED: I32Value, Mutable, NonNullable;
        }
        // WeakSet entries remain collector ephemerons looked up by the host.
        struct WeakSetObject: JavaScriptObject => WeakSetObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
        }
        // Prepared unpublished records acquire their weak resource before use.
        struct WeakRefObject: JavaScriptObject => WeakRefObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            RESOURCE: GcRef<HostResource>, Mutable, Nullable;
            TARGET_TAG: I32Value, Immutable, NonNullable;
        }
        struct FinalizationRegistryObject: JavaScriptObject => FinalizationRegistryObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            CALLBACK: GcRef<StoredValue>, Immutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            CELLS: GcRef<FinalizationCell>, Mutable, Nullable;
            CLEANUP_QUEUED: bool, Mutable, NonNullable;
        }
        struct FinalizationCell => FinalizationCellSchema {
            HOLDINGS: GcRef<StoredValue>, Immutable, NonNullable;
            RESOURCE: GcRef<HostResource>, Mutable, Nullable;
            NEXT: GcRef<FinalizationCell>, Mutable, Nullable;
        }
        struct MapEntry => MapEntrySchema {
            KEY: AnyGcRef, Immutable, NonNullable;
            VALUE: AnyGcRef, Mutable, NonNullable;
            HASH_NEXT: I64Value, Mutable, NonNullable;
        }
        array MapEntryTable => MapEntryTableSchema { ELEMENT: GcRef<MapEntry>, Mutable, Nullable; }
        struct SetObject: JavaScriptObject => SetObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            ENTRIES: GcRef<SetEntryTable>, Mutable, NonNullable;
            LIVE_COUNT: I64Value, Mutable, NonNullable;
            HISTORY_LENGTH: I64Value, Mutable, NonNullable;
            HASH_INDEX: GcRef<CollectionHashTable>, Mutable, NonNullable;
            ORDINALS: GcRef<NumberBitsI64Array>, Mutable, NonNullable;
            NEXT_ORDINAL: I64Value, Mutable, NonNullable;
            VERSION: I64Value, Mutable, NonNullable;
        }
        struct SetEntry => SetEntrySchema {
            VALUE: AnyGcRef, Immutable, NonNullable;
            HASH_NEXT: I64Value, Mutable, NonNullable;
        }
        array SetEntryTable => SetEntryTableSchema { ELEMENT: GcRef<SetEntry>, Mutable, Nullable; }
        // Bucket heads and links are entry-index+1; zero denotes no entry.
        array CollectionHashTable => CollectionHashTableSchema { ELEMENT: I64Value, Mutable, NonNullable; }
        struct DisposableResource => DisposableResourceSchema {
            KIND: crate::heap::DisposableStackEntryKind, Immutable, NonNullable;
            VALUE: GcRef<StoredValue>, Immutable, NonNullable;
            METHOD: GcRef<StoredValue>, Immutable, NonNullable;
        }
        array DisposableResourceTable => DisposableResourceTableSchema { ELEMENT: GcRef<DisposableResource>, Mutable, Nullable; }
        struct DisposableStack: JavaScriptObject => DisposableStackSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            RESOURCE_STACK: GcRef<DisposableResourceStack>, Mutable, NonNullable;
            STATE: crate::heap::DisposableStackState, Mutable, NonNullable;
        }
        // AddDisposableResource retains List identity across observable GetMethod.
        struct DisposableResourceStack => DisposableResourceStackSchema {
            RESOURCES: GcRef<DisposableResourceTable>, Mutable, NonNullable;
            ENTRY_COUNT: I64Value, Mutable, NonNullable;
        }
        // These immutable configurations come from completed Intl construction
        // and provider-response reads, rather than a generic scalar state array.
        struct IntlLocaleObject: JavaScriptObject => IntlLocaleObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            TAG: GcRef<StringValue>, Immutable, NonNullable;
            LANGUAGE: GcRef<StringValue>, Immutable, NonNullable;
            SCRIPT: GcRef<StringValue>, Immutable, Nullable;
            REGION: GcRef<StringValue>, Immutable, Nullable;
            BASE_NAME: GcRef<StringValue>, Immutable, NonNullable;
        }
        struct IntlCollatorObject: JavaScriptObject => IntlCollatorObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            LOCALE: GcRef<StringValue>, Immutable, NonNullable;
            COLLATION: GcRef<StringValue>, Immutable, NonNullable;
            USAGE: scriptw_intl::CollatorUsage, Immutable, NonNullable;
            SENSITIVITY: scriptw_intl::CollatorSensitivity, Immutable, NonNullable;
            CASE_FIRST: scriptw_intl::CollatorCaseFirst, Immutable, NonNullable;
            COLLATION_KIND: scriptw_intl::CollatorCollationKind, Immutable, NonNullable;
            NUMERIC: bool, Immutable, NonNullable;
            IGNORE_PUNCTUATION: bool, Immutable, NonNullable;
            BOUND_COMPARE: GcRef<FunctionObject>, Mutable, Nullable;
        }
        struct IntlNumberFormatObject: JavaScriptObject => IntlNumberFormatObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            LOCALE: GcRef<StringValue>, Immutable, NonNullable;
            DATA_LOCALE: GcRef<StringValue>, Immutable, NonNullable;
            NUMBERING_SYSTEM: GcRef<StringValue>, Immutable, NonNullable;
            STYLE: scriptw_intl::number_format::options::StyleOption, Immutable, NonNullable;
            STYLE_TEXT: GcRef<StringValue>, Immutable, NonNullable;
            CURRENCY_DISPLAY: Option<scriptw_intl::number_format::options::CurrencyDisplay>, Immutable, NonNullable;
            CURRENCY_SIGN: Option<scriptw_intl::number_format::options::CurrencySign>, Immutable, NonNullable;
            UNIT_DISPLAY: Option<scriptw_intl::number_format::options::UnitDisplay>, Immutable, NonNullable;
            NOTATION: scriptw_intl::number_format::options::NotationOption, Immutable, NonNullable;
            COMPACT_DISPLAY: Option<scriptw_intl::number_format::options::CompactDisplay>, Immutable, NonNullable;
            ROUNDING: GcRef<IntlNumberRounding>, Immutable, NonNullable;
            GROUPING: scriptw_intl::number_format::options::Grouping, Immutable, NonNullable;
            SIGN_DISPLAY: scriptw_intl::number_format::options::SignDisplay, Immutable, NonNullable;
            BOUND_FORMAT: GcRef<FunctionObject>, Mutable, Nullable;
        }
        struct IntlNumberRounding => IntlNumberRoundingSchema {
            MINIMUM_INTEGER: scriptw_intl::number_format::options::IntegerDigitCount, Immutable, NonNullable;
            PRECISION: scriptw_intl::NumberPrecisionKind, Immutable, NonNullable;
            MINIMUM_FRACTION: Option<scriptw_intl::number_format::options::FractionDigitCount>, Immutable, NonNullable;
            MAXIMUM_FRACTION: Option<scriptw_intl::number_format::options::FractionDigitCount>, Immutable, NonNullable;
            MINIMUM_SIGNIFICANT: Option<scriptw_intl::number_format::options::SignificantDigitCount>, Immutable, NonNullable;
            MAXIMUM_SIGNIFICANT: Option<scriptw_intl::number_format::options::SignificantDigitCount>, Immutable, NonNullable;
            ROUNDING_INCREMENT: scriptw_intl::number_format::options::RoundingIncrement, Immutable, NonNullable;
            ROUNDING_MODE: scriptw_intl::number_format::options::RoundingMode, Immutable, NonNullable;
            TRAILING_ZERO: scriptw_intl::number_format::options::TrailingZeroDisplay, Immutable, NonNullable;
        }
        struct IntlPluralRulesObject: JavaScriptObject => IntlPluralRulesObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            LOCALE: GcRef<StringValue>, Immutable, NonNullable;
            DATA_LOCALE: GcRef<StringValue>, Immutable, NonNullable;
            TYPE: scriptw_intl::PluralType, Immutable, NonNullable;
            CATEGORIES: scriptw_intl::PluralCategorySet, Immutable, NonNullable;
            NOTATION: scriptw_intl::number_format::options::NotationOption, Immutable, NonNullable;
            COMPACT_DISPLAY: Option<scriptw_intl::number_format::options::CompactDisplay>, Immutable, NonNullable;
            ROUNDING: GcRef<IntlNumberRounding>, Immutable, NonNullable;
        }
        struct IntlListFormatObject: JavaScriptObject => IntlListFormatObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            LOCALE: GcRef<StringValue>, Immutable, NonNullable;
            TYPE: scriptw_intl::ListType, Immutable, NonNullable;
            STYLE: scriptw_intl::ListStyle, Immutable, NonNullable;
        }
        struct IntlRelativeTimeFormatObject: JavaScriptObject => IntlRelativeTimeFormatObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            LOCALE: GcRef<StringValue>, Immutable, NonNullable;
            FORMATTING_LOCALE: GcRef<StringValue>, Immutable, NonNullable;
            NUMBERING_SYSTEM: GcRef<StringValue>, Immutable, NonNullable;
            STYLE: scriptw_intl::RelativeStyle, Immutable, NonNullable;
            NUMERIC: scriptw_intl::RelativeNumeric, Immutable, NonNullable;
        }
        struct IntlDisplayNamesObject: JavaScriptObject => IntlDisplayNamesObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            LOCALE: GcRef<StringValue>, Immutable, NonNullable;
            TYPE: scriptw_intl::DisplayNamesType, Immutable, NonNullable;
            STYLE: scriptw_intl::DisplayNamesStyle, Immutable, NonNullable;
            FALLBACK: scriptw_intl::DisplayNamesFallback, Immutable, NonNullable;
            LANGUAGE_DISPLAY: Option<scriptw_intl::DisplayNamesLanguageDisplay>, Immutable, NonNullable;
        }
        struct IntlDurationFormatObject: JavaScriptObject => IntlDurationFormatObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            LOCALE: GcRef<StringValue>, Immutable, NonNullable;
            NUMBERING_SYSTEM: GcRef<StringValue>, Immutable, NonNullable;
            STYLE: scriptw_intl::DurationStyle, Immutable, NonNullable;
            FRACTIONAL_DIGITS: Option<scriptw_intl::DurationFractionalDigits>, Immutable, NonNullable;
            YEARS: GcRef<IntlDurationUnitOptions>, Immutable, NonNullable;
            MONTHS: GcRef<IntlDurationUnitOptions>, Immutable, NonNullable;
            WEEKS: GcRef<IntlDurationUnitOptions>, Immutable, NonNullable;
            DAYS: GcRef<IntlDurationUnitOptions>, Immutable, NonNullable;
            HOURS: GcRef<IntlDurationUnitOptions>, Immutable, NonNullable;
            MINUTES: GcRef<IntlDurationUnitOptions>, Immutable, NonNullable;
            SECONDS: GcRef<IntlDurationUnitOptions>, Immutable, NonNullable;
            MILLISECONDS: GcRef<IntlDurationUnitOptions>, Immutable, NonNullable;
            MICROSECONDS: GcRef<IntlDurationUnitOptions>, Immutable, NonNullable;
            NANOSECONDS: GcRef<IntlDurationUnitOptions>, Immutable, NonNullable;
        }
        struct IntlDurationUnitOptions => IntlDurationUnitOptionsSchema {
            STYLE: scriptw_intl::DurationUnitStyle, Immutable, NonNullable;
            DISPLAY: scriptw_intl::DurationDisplay, Immutable, NonNullable;
        }
        struct IntlDateTimeFormatObject: JavaScriptObject => IntlDateTimeFormatObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            LOCALE: GcRef<StringValue>, Immutable, NonNullable;
            CALENDAR: GcRef<StringValue>, Immutable, NonNullable;
            NUMBERING_SYSTEM: GcRef<StringValue>, Immutable, NonNullable;
            TIME_ZONE: GcRef<StringValue>, Immutable, NonNullable;
            TIME_ZONE_FIXED_SECONDS: I64Value, Immutable, NonNullable;
            TIME_ZONE_KIND: scriptw_intl::TimeZoneKind, Immutable, NonNullable;
            HOUR_CYCLE: Option<scriptw_intl::DateTimeHourCycle>, Immutable, NonNullable;
            WEEKDAY: Option<scriptw_intl::DateTimeTextWidth>, Immutable, NonNullable;
            ERA: Option<scriptw_intl::DateTimeTextWidth>, Immutable, NonNullable;
            YEAR: Option<scriptw_intl::DateTimeNumericWidth>, Immutable, NonNullable;
            MONTH: Option<scriptw_intl::DateTimeMonthWidth>, Immutable, NonNullable;
            DAY: Option<scriptw_intl::DateTimeNumericWidth>, Immutable, NonNullable;
            DAY_PERIOD: Option<scriptw_intl::DateTimeTextWidth>, Immutable, NonNullable;
            HOUR: Option<scriptw_intl::DateTimeNumericWidth>, Immutable, NonNullable;
            MINUTE: Option<scriptw_intl::DateTimeNumericWidth>, Immutable, NonNullable;
            SECOND: Option<scriptw_intl::DateTimeNumericWidth>, Immutable, NonNullable;
            FRACTIONAL_SECOND_DIGITS: Option<scriptw_intl::DateTimeFractionalDigits>, Immutable, NonNullable;
            TIME_ZONE_NAME: Option<scriptw_intl::TimeZoneNameStyle>, Immutable, NonNullable;
            DATE_STYLE: Option<scriptw_intl::DateTimeStyle>, Immutable, NonNullable;
            TIME_STYLE: Option<scriptw_intl::DateTimeStyle>, Immutable, NonNullable;
            HOUR12: Option<bool>, Immutable, NonNullable;
            AVAILABLE_FORMATS: scriptw_intl::DateTimeFormatAvailability, Immutable, NonNullable;
            PLAN: GcRef<ImmutableByteArray>, Immutable, NonNullable;
            BOUND_FORMAT: GcRef<FunctionObject>, Mutable, Nullable;
        }
        struct IntlSegmenterObject: JavaScriptObject => IntlSegmenterObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            LOCALE: GcRef<StringValue>, Immutable, NonNullable;
            GRANULARITY: scriptw_intl::SegmenterGranularity, Immutable, NonNullable;
        }
        struct IntlSegmentsObject: JavaScriptObject => IntlSegmentsObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            SEGMENTER: GcRef<IntlSegmenterObject>, Immutable, NonNullable;
            INPUT: GcRef<StringValue>, Immutable, NonNullable;
            BOUNDARIES: GcRef<SegmentBoundaryTable>, Immutable, NonNullable;
        }
        struct SegmentBoundary => SegmentBoundarySchema {
            END: I64Value, Immutable, NonNullable;
            WORD_LIKE: Option<bool>, Immutable, NonNullable;
        }
        array SegmentBoundaryTable => SegmentBoundaryTableSchema { ELEMENT: GcRef<SegmentBoundary>, Mutable, NonNullable; }
        struct IntlSegmentIteratorObject: JavaScriptObject => IntlSegmentIteratorObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            SEGMENTS: GcRef<IntlSegmentsObject>, Immutable, NonNullable;
            NEXT_INDEX: I64Value, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
        }

        // Actual Temporal allocators publish immutable numeric fields and
        // validated calendar/zone strings. Duration fields are Number values,
        // including large integral f64 values, rather than signed i64 counters.
        struct TemporalDurationObject: JavaScriptObject => TemporalDurationObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            YEARS: F64Value, Immutable, NonNullable;
            MONTHS: F64Value, Immutable, NonNullable;
            WEEKS: F64Value, Immutable, NonNullable;
            DAYS: F64Value, Immutable, NonNullable;
            HOURS: F64Value, Immutable, NonNullable;
            MINUTES: F64Value, Immutable, NonNullable;
            SECONDS: F64Value, Immutable, NonNullable;
            MILLISECONDS: F64Value, Immutable, NonNullable;
            MICROSECONDS: F64Value, Immutable, NonNullable;
            NANOSECONDS: F64Value, Immutable, NonNullable;
        }
        struct TemporalInstantObject: JavaScriptObject => TemporalInstantObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            EPOCH_NANOSECONDS: GcRef<BigIntValue>, Immutable, NonNullable;
        }
        struct TemporalZonedDateTimeObject: JavaScriptObject => TemporalZonedDateTimeObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            EPOCH_NANOSECONDS: GcRef<BigIntValue>, Immutable, NonNullable;
            TIME_ZONE: GcRef<StringValue>, Immutable, NonNullable;
            CALENDAR: GcRef<StringValue>, Immutable, NonNullable;
        }
        struct TemporalPlainDateObject: JavaScriptObject => TemporalPlainDateObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            ISO_YEAR: I32Value, Immutable, NonNullable;
            ISO_MONTH: I32Value, Immutable, NonNullable;
            ISO_DAY: I32Value, Immutable, NonNullable;
            CALENDAR: GcRef<StringValue>, Immutable, NonNullable;
        }
        struct TemporalPlainYearMonthObject: JavaScriptObject => TemporalPlainYearMonthObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            ISO_YEAR: I32Value, Immutable, NonNullable;
            ISO_MONTH: I32Value, Immutable, NonNullable;
            REFERENCE_ISO_DAY: I32Value, Immutable, NonNullable;
            CALENDAR: GcRef<StringValue>, Immutable, NonNullable;
        }
        struct TemporalPlainMonthDayObject: JavaScriptObject => TemporalPlainMonthDayObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            REFERENCE_ISO_YEAR: I32Value, Immutable, NonNullable;
            ISO_MONTH: I32Value, Immutable, NonNullable;
            ISO_DAY: I32Value, Immutable, NonNullable;
            CALENDAR: GcRef<StringValue>, Immutable, NonNullable;
        }
        struct TemporalPlainTimeObject: JavaScriptObject => TemporalPlainTimeObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            HOUR: I32Value, Immutable, NonNullable;
            MINUTE: I32Value, Immutable, NonNullable;
            SECOND: I32Value, Immutable, NonNullable;
            MILLISECOND: I32Value, Immutable, NonNullable;
            MICROSECOND: I32Value, Immutable, NonNullable;
            NANOSECOND: I32Value, Immutable, NonNullable;
        }
        struct TemporalPlainDateTimeObject: JavaScriptObject => TemporalPlainDateTimeObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            ISO_YEAR: I32Value, Immutable, NonNullable;
            ISO_MONTH: I32Value, Immutable, NonNullable;
            ISO_DAY: I32Value, Immutable, NonNullable;
            HOUR: I32Value, Immutable, NonNullable;
            MINUTE: I32Value, Immutable, NonNullable;
            SECOND: I32Value, Immutable, NonNullable;
            MILLISECOND: I32Value, Immutable, NonNullable;
            MICROSECOND: I32Value, Immutable, NonNullable;
            NANOSECOND: I32Value, Immutable, NonNullable;
            CALENDAR: GcRef<StringValue>, Immutable, NonNullable;
        }
        array ImmutableByteArray => ImmutableByteArraySchema { ELEMENT: I8Value, Mutable, NonNullable; }
        struct RegExpProgram => RegExpProgramSchema {
            ENCODED_BYTES: GcRef<ImmutableByteArray>, Immutable, NonNullable;
        }
        struct RegExpStringIteratorObject: JavaScriptObject => RegExpStringIteratorObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            REGEXP: GcRef<StoredValue>, Immutable, NonNullable;
            INPUT: GcRef<StringValue>, Immutable, NonNullable;
            GLOBAL: bool, Immutable, NonNullable;
            FULL_UNICODE: bool, Immutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
        }
        struct PrivateName => PrivateNameSchema {
            DESCRIPTION: GcRef<StringValue>, Immutable, Nullable;
        }
        // Mutable only so class evaluation can store each fresh name before
        // allocating the next; no published table is written again.
        array PrivateNameTable => PrivateNameTableSchema { ELEMENT: GcRef<PrivateName>, Mutable, NonNullable; }
        // JSON parser/reviver frames and stringify context are compiler-private
        // strong owners. Only RawJsonObject is a JavaScript object.
        struct RawJsonObject: JavaScriptObject => RawJsonObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            RAW_JSON: GcRef<StringValue>, Immutable, NonNullable;
        }
        struct JsonParseRecord => JsonParseRecordSchema {
            VALUE: GcRef<StoredValue>, Immutable, NonNullable;
            SOURCE: GcRef<StringValue>, Immutable, Nullable;
            CHILDREN: GcRef<JsonParseChild>, Immutable, Nullable;
        }
        struct JsonParseChild => JsonParseChildSchema {
            KEY: GcRef<StringValue>, Immutable, NonNullable;
            RECORD: GcRef<JsonParseRecord>, Mutable, NonNullable;
            NEXT: GcRef<JsonParseChild>, Immutable, Nullable;
        }
        struct JsonParseFrame => JsonParseFrameSchema {
            CONTAINER: GcRef<StoredValue>, Immutable, NonNullable;
            STATE: crate::builtins::JsonParseFrameState, Mutable, NonNullable;
            KEY: GcRef<StringValue>, Mutable, Nullable;
            INDEX: I64Value, Mutable, NonNullable;
            CHILDREN: GcRef<JsonParseChild>, Mutable, Nullable;
            PARENT: GcRef<JsonParseFrame>, Immutable, Nullable;
        }
        struct JsonReviverFrame => JsonReviverFrameSchema {
            HOLDER: GcRef<StoredValue>, Immutable, NonNullable;
            KEY: GcRef<StringValue>, Immutable, NonNullable;
            RECORD: GcRef<JsonParseRecord>, Mutable, Nullable;
            VALUE: GcRef<StoredValue>, Mutable, NonNullable;
            STATE: crate::builtins::JsonReviverFrameState, Mutable, NonNullable;
            CURSOR: I64Value, Mutable, NonNullable;
            LIMIT: I64Value, Mutable, NonNullable;
            KEYS: GcRef<ValueArray>, Mutable, Nullable;
            PARENT: GcRef<JsonReviverFrame>, Immutable, Nullable;
            ROLE: crate::builtins::JsonReviverPropertyRole, Immutable, NonNullable;
        }
        // One serialization's private UTF-16 output; units past LENGTH are spare.
        struct StringAccumulator => StringAccumulatorSchema {
            UNITS: GcRef<CodeUnitArray>, Mutable, NonNullable;
            LENGTH: I32Value, Mutable, NonNullable;
        }
        array JsonStringifyStack => JsonStringifyStackSchema { ELEMENT: AnyGcRef, Mutable, Nullable; }
        struct JsonStringifyContext => JsonStringifyContextSchema {
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            REPLACER: GcRef<StoredValue>, Immutable, NonNullable;
            PROPERTY_LIST: GcRef<ValueArray>, Immutable, Nullable;
            GAP: GcRef<StringValue>, Immutable, NonNullable;
            OUTPUT: GcRef<StringAccumulator>, Immutable, NonNullable;
            // The enclosing containers; its live prefix is the current indent.
            STACK: GcRef<JsonStringifyStack>, Mutable, NonNullable;
        }

        struct NativeErrorObject: JavaScriptObject => NativeErrorObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            STACK: GcRef<StringValue>, Immutable, NonNullable;
        }
        struct MapIteratorObject: JavaScriptObject => MapIteratorObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            MAP: GcRef<MapObject>, Mutable, Nullable;
            NEXT_INDEX: I64Value, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
            KIND: MapIterationKind, Immutable, NonNullable;
            NEXT_ORDINAL: I64Value, Mutable, NonNullable;
            VERSION: I64Value, Mutable, NonNullable;
        }
        struct SetIteratorObject: JavaScriptObject => SetIteratorObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            SET: GcRef<SetObject>, Mutable, Nullable;
            NEXT_INDEX: I64Value, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
            KIND: SetIterationKind, Immutable, NonNullable;
            NEXT_ORDINAL: I64Value, Mutable, NonNullable;
            VERSION: I64Value, Mutable, NonNullable;
        }
        struct TypedArrayIteratorObject: JavaScriptObject => TypedArrayIteratorObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            ARRAY: GcRef<TypedArrayObject>, Mutable, Nullable;
            NEXT_INDEX: I64Value, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
            KIND: ArrayIterationKind, Immutable, NonNullable;
        }

        struct BufferOwner => BufferOwnerSchema {
            KIND: BufferOwnerKind, Immutable, NonNullable;
            ARRAY_BUFFER: GcRef<ArrayBuffer>, Immutable, Nullable;
            SHARED_ARRAY_BUFFER: GcRef<SharedArrayBuffer>, Immutable, Nullable;
        }
        struct ArrayIteratorObject: JavaScriptObject => ArrayIteratorObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            ARRAY: GcRef<StoredValue>, Mutable, NonNullable;
            NEXT_INDEX: I64Value, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
            KIND: ArrayIterationKind, Immutable, NonNullable;
        }
        struct StringIteratorObject: JavaScriptObject => StringIteratorObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            INPUT: GcRef<StringValue>, Immutable, NonNullable;
            NEXT_CODE_UNIT_INDEX: I64Value, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
        }
        struct GeneratorDelegate => GeneratorDelegateSchema {
            ITERATOR: GcRef<IteratorRecord>, Immutable, NonNullable;
            PENDING_KIND: GeneratorDelegatePending, Mutable, NonNullable;
            PENDING_VALUE: GcRef<StoredValue>, Mutable, NonNullable;
            ASYNC_ITERATOR: bool, Immutable, NonNullable;
        }
        struct ModuleGraph => ModuleGraphSchema {
            MODULES: GcRef<ModuleRegistry>, Immutable, NonNullable;
            NEXT_ASYNC_ORDER: I64Value, Mutable, NonNullable;
            PARENT_BUDGET: I64Value, Immutable, NonNullable;
            PARENT_COUNT: I64Value, Mutable, NonNullable;
            PROGRAM: GcRef<ProgramInstance>, Immutable, NonNullable;
            NEXT: GcRef<ModuleGraph>, Immutable, Nullable;
        }
        struct ModuleRequest => ModuleRequestSchema {
            PHASE: crate::heap::ModuleRequestPhase, Immutable, NonNullable;
            TARGET: GcRef<ModuleRecord>, Immutable, NonNullable;
        }
        array ModuleRequestTable => ModuleRequestTableSchema { ELEMENT: GcRef<ModuleRequest>, Immutable, NonNullable; }
        struct ModuleParent => ModuleParentSchema {
            MODULE: GcRef<ModuleRecord>, Immutable, NonNullable;
            NEXT: GcRef<ModuleParent>, Mutable, Nullable;
        }
        struct ModuleJoin => ModuleJoinSchema {
            PROMISE: GcRef<PromiseObject>, Immutable, NonNullable;
            REMAINING: I64Value, Mutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
        }
        struct ModuleDfsFrame => ModuleDfsFrameSchema {
            MODULE: GcRef<ModuleRecord>, Immutable, NonNullable;
            DEPENDENCIES: GcRef<ModuleRegistry>, Mutable, Nullable;
            DEPENDENCY_COUNT: I64Value, Immutable, NonNullable;
            NEXT_DEPENDENCY: I64Value, Mutable, NonNullable;
            RETURNED_CHILD: GcRef<ModuleRecord>, Mutable, Nullable;
        }
        array ModuleDfsStack => ModuleDfsStackSchema { ELEMENT: GcRef<ModuleDfsFrame>, Mutable, Nullable; }
        struct AsyncDisposableStackObject: JavaScriptObject => AsyncDisposableStackObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            STATE: crate::heap::AsyncDisposableStackState, Mutable, NonNullable;
            RESOURCES: GcRef<AsyncDisposableResourceStack>, Mutable, NonNullable;
        }
        // AddDisposableResource captures this List before observable method
        // getters. A reentrant move transfers the same owner, not a snapshot.
        struct AsyncDisposableResourceStack => AsyncDisposableResourceStackSchema {
            RESOURCES: GcRef<AsyncDisposableResourceTable>, Mutable, NonNullable;
            ENTRY_COUNT: I64Value, Mutable, NonNullable;
        }
        struct AsyncDisposableStackDisposal => AsyncDisposableStackDisposalSchema {
            PROMISE: GcRef<PromiseObject>, Immutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            RESOURCES: GcRef<AsyncDisposableResourceTable>, Immutable, NonNullable;
            NEXT_INDEX: I64Value, Mutable, NonNullable;
            COMPLETION_KIND: crate::builtins::AsyncDisposableStackDisposeCompletionKind, Mutable, NonNullable;
            ERROR: GcRef<StoredValue>, Mutable, NonNullable;
            NEEDS_AWAIT: bool, Mutable, NonNullable;
            HAS_AWAITED: bool, Mutable, NonNullable;
        }
        struct AsyncDisposableStackSyncDisposeContext => AsyncDisposableStackSyncDisposeContextSchema {
            METHOD: GcRef<StoredValue>, Immutable, NonNullable;
        }
        struct AsyncDisposableResource => AsyncDisposableResourceSchema {
            KIND: crate::heap::AsyncDisposableStackEntryKind, Immutable, NonNullable;
            VALUE: GcRef<StoredValue>, Immutable, NonNullable;
            METHOD: GcRef<StoredValue>, Immutable, NonNullable;
        }
        array AsyncDisposableResourceTable => AsyncDisposableResourceTableSchema { ELEMENT: GcRef<AsyncDisposableResource>, Mutable, Nullable; }

        struct PromiseThenableJob => PromiseThenableJobSchema {
            PROMISE: GcRef<PromiseObject>, Immutable, NonNullable;
            THENABLE: GcRef<StoredValue>, Immutable, NonNullable;
            THEN_METHOD: GcRef<StoredValue>, Immutable, NonNullable;
        }
        // The private brand retains the actual host record and its defining Realm.
        struct ModuleSourceObject: JavaScriptObject => ModuleSourceObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            MODULE: GcRef<ModuleRecord>, Immutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            SOURCE_TAG: GcRef<StringValue>, Immutable, NonNullable;
        }
        struct ModuleNamespaceObject: JavaScriptObject => ModuleNamespaceObjectSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            DEFERRED_EVALUATOR: GcRef<FunctionObject>, Immutable, Nullable;
            EXPORTS: GcRef<ModuleExportTable>, Immutable, NonNullable;
        }
        struct ModuleExport => ModuleExportSchema {
            NAME: GcRef<StringValue>, Immutable, NonNullable;
            READER: GcRef<FunctionObject>, Immutable, NonNullable;
        }
        array ModuleExportTable => ModuleExportTableSchema { ELEMENT: GcRef<ModuleExport>, Immutable, NonNullable; }
        struct AtomicsAsyncWaiter => AtomicsAsyncWaiterSchema {
            ACTIVE: bool, Mutable, NonNullable;
            BUFFER: GcRef<SharedArrayBuffer>, Immutable, NonNullable;
            BYTE_OFFSET: I64Value, Immutable, NonNullable;
            PROMISE: GcRef<PromiseObject>, Immutable, NonNullable;
            DEADLINE_NANOS: I64Value, Immutable, NonNullable;
            HOST_WAITER_ID: I64Value, Immutable, NonNullable;
            NEXT: GcRef<AtomicsAsyncWaiter>, Mutable, Nullable;
        }

        struct ActivationSyncDisposeCapability => ActivationSyncDisposeCapabilitySchema {
            STATE: crate::heap::DisposableStackState, Mutable, NonNullable;
            RESOURCES: GcRef<DisposableResourceTable>, Mutable, NonNullable;
            ENTRY_COUNT: I64Value, Mutable, NonNullable;
        }
        struct ActivationAsyncDisposeCapability => ActivationAsyncDisposeCapabilitySchema {
            STATE: crate::heap::ActivationAsyncDisposeCapabilityState, Mutable, NonNullable;
            RESOURCES: GcRef<ActivationAsyncDisposeResourceTable>, Mutable, NonNullable;
            ENTRY_COUNT: I64Value, Mutable, NonNullable;
            // Decremented before each callback/Await; resumes never repeat it.
            NEXT_RESOURCE_INDEX: I64Value, Mutable, NonNullable;
            // Empty async resources require one final Await only if no disposer
            // has already supplied an Await during this disposal pass.
            NEEDS_AWAIT: bool, Mutable, NonNullable;
            HAS_AWAITED: bool, Mutable, NonNullable;
        }
        struct ActivationAsyncDisposeResource => ActivationAsyncDisposeResourceSchema {
            KIND: crate::heap::ActivationAsyncDisposeEntryKind, Immutable, NonNullable;
            VALUE: GcRef<StoredValue>, Immutable, NonNullable;
            METHOD: GcRef<StoredValue>, Immutable, NonNullable;
        }
        array ActivationAsyncDisposeResourceTable => ActivationAsyncDisposeResourceTableSchema { ELEMENT: GcRef<ActivationAsyncDisposeResource>, Mutable, Nullable; }


        // Cached methods are StoredValues: GetIteratorDirect does not perform
        // the later IsCallable check. A helper's done/executing flags are
        // separate from the underlying Iterator Record's Done state.
        struct IteratorFromWrapper: JavaScriptObject => IteratorFromWrapperSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            RECORD: GcRef<IteratorRecord>, Immutable, NonNullable;
        }
        struct IteratorBuffer => IteratorBufferSchema {
            HEAD: GcRef<ArgumentListNode>, Mutable, Nullable;
            TAIL: GcRef<ArgumentListNode>, Mutable, Nullable;
            COUNT: I64Value, Mutable, NonNullable;
        }
        struct IteratorBufferedHelper: JavaScriptObject => IteratorBufferedHelperSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            RECORD: GcRef<IteratorRecord>, Immutable, NonNullable;
            BUFFER: GcRef<IteratorBuffer>, Immutable, NonNullable;
            MODE: IteratorBufferMode, Immutable, NonNullable;
            SIZE: I64Value, Immutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
            EXECUTING: bool, Mutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            STARTED: bool, Mutable, NonNullable;
        }
        struct IteratorMapHelper: JavaScriptObject => IteratorMapHelperSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            RECORD: GcRef<IteratorRecord>, Immutable, NonNullable;
            MAPPER: GcRef<StoredValue>, Immutable, NonNullable;
            INDEX: F64Value, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
            EXECUTING: bool, Mutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            STARTED: bool, Mutable, NonNullable;
        }
        struct IteratorFilterHelper: JavaScriptObject => IteratorFilterHelperSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            RECORD: GcRef<IteratorRecord>, Immutable, NonNullable;
            PREDICATE: GcRef<StoredValue>, Immutable, NonNullable;
            INDEX: F64Value, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
            EXECUTING: bool, Mutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            STARTED: bool, Mutable, NonNullable;
        }
        struct IteratorFlatMapHelper: JavaScriptObject => IteratorFlatMapHelperSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            OUTER: GcRef<IteratorRecord>, Immutable, NonNullable;
            MAPPER: GcRef<StoredValue>, Immutable, NonNullable;
            INNER: GcRef<IteratorRecord>, Mutable, Nullable;
            INNER_ACTIVE: bool, Mutable, NonNullable;
            INDEX: F64Value, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
            EXECUTING: bool, Mutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            STARTED: bool, Mutable, NonNullable;
        }
        struct IteratorTakeHelper: JavaScriptObject => IteratorTakeHelperSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            RECORD: GcRef<IteratorRecord>, Immutable, NonNullable;
            // Number arithmetic retains positive infinity.
            REMAINING: F64Value, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
            EXECUTING: bool, Mutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            STARTED: bool, Mutable, NonNullable;
        }
        struct IteratorDropHelper: JavaScriptObject => IteratorDropHelperSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            RECORD: GcRef<IteratorRecord>, Immutable, NonNullable;
            REMAINING: F64Value, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
            EXECUTING: bool, Mutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            STARTED: bool, Mutable, NonNullable;
        }
        struct IteratorConcatEntry => IteratorConcatEntrySchema {
            ITERABLE: GcRef<StoredValue>, Immutable, NonNullable;
            METHOD: GcRef<StoredValue>, Immutable, NonNullable;
        }
        array IteratorConcatEntries => IteratorConcatEntriesSchema { ELEMENT: GcRef<IteratorConcatEntry>, Mutable, NonNullable; }
        struct IteratorConcatHelper: JavaScriptObject => IteratorConcatHelperSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            ENTRIES: GcRef<IteratorConcatEntries>, Immutable, NonNullable;
            CURRENT: GcRef<IteratorRecord>, Mutable, Nullable;
            NEXT_ENTRY: I64Value, Mutable, NonNullable;
            ACTIVE: bool, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
            EXECUTING: bool, Mutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            STARTED: bool, Mutable, NonNullable;
        }
        struct IteratorZipEntry => IteratorZipEntrySchema {
            RECORD: GcRef<IteratorRecord>, Immutable, NonNullable;
            OPEN: bool, Mutable, NonNullable;
            PADDING: GcRef<StoredValue>, Immutable, NonNullable;
        }
        array IteratorZipEntries => IteratorZipEntriesSchema { ELEMENT: GcRef<IteratorZipEntry>, Mutable, NonNullable; }
        struct IteratorZipAcquisition => IteratorZipAcquisitionSchema {
            RECORD: GcRef<IteratorRecord>, Immutable, NonNullable;
            KEY: GcRef<StoredValue>, Immutable, Nullable;
            PREVIOUS: GcRef<IteratorZipAcquisition>, Immutable, Nullable;
        }
        array PropertyKeyTable => PropertyKeyTableSchema { ELEMENT: GcRef<StoredValue>, Mutable, NonNullable; }
        struct IteratorZipHelper: JavaScriptObject => IteratorZipHelperSchema {
            OBJECT: GcRef<OrdinaryObject>, Immutable, NonNullable;
            ENTRIES: GcRef<IteratorZipEntries>, Immutable, NonNullable;
            // Null selects array rows; a complete property-key list selects
            // keyed rows. Entries/keys have equal length when keys are present.
            KEYS: GcRef<PropertyKeyTable>, Immutable, Nullable;
            MODE: IteratorZipMode, Immutable, NonNullable;
            STARTED: bool, Mutable, NonNullable;
            DONE: bool, Mutable, NonNullable;
            EXECUTING: bool, Mutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
        }
        // Current async-from-sync drivers capture this state in suspension
        // bindings/delegates, rather than allocating a public wrapper object.
        struct ForAwaitIteratorState => ForAwaitIteratorStateSchema {
            RECORD: GcRef<IteratorRecord>, Immutable, NonNullable;
            ASYNC_ITERATOR: bool, Immutable, NonNullable;
        }
        array ForAwaitIteratorTable => ForAwaitIteratorTableSchema { ELEMENT: GcRef<ForAwaitIteratorState>, Mutable, Nullable; }

        // Each native closure capture has a concrete declared owner. The
        // atomic constructor must select exactly the payload belonging to KIND.
        struct BuiltinClosureCapture => BuiltinClosureCaptureSchema {
            KIND: BuiltinClosureCaptureKind, Immutable, NonNullable;
            COLLATOR: GcRef<IntlCollatorObject>, Immutable, Nullable;
            NUMBER_FORMAT: GcRef<IntlNumberFormatObject>, Immutable, Nullable;
            DATE_TIME_FORMAT: GcRef<IntlDateTimeFormatObject>, Immutable, Nullable;
            RESOLVING: GcRef<PromiseResolvingContext>, Immutable, Nullable;
            CAPABILITY_EXECUTOR: GcRef<PromiseCapabilityExecutorContext>, Immutable, Nullable;
            ELEMENT: GcRef<PromiseElementContext>, Immutable, Nullable;
            KEYED_ELEMENT: GcRef<PromiseKeyedElementContext>, Immutable, Nullable;
            FINALLY: GcRef<PromiseFinallyContext>, Immutable, Nullable;
            FINALLY_VALUE: GcRef<PromiseFinallyValueContext>, Immutable, Nullable;
            ARRAY_FROM_ASYNC: GcRef<ArrayFromAsyncState>, Immutable, Nullable;
            PROXY_REVOCATION: GcRef<ProxyRevocationContext>, Immutable, Nullable;
            ASYNC_DISPOSABLE_STACK_DISPOSAL: GcRef<AsyncDisposableStackDisposal>, Immutable, Nullable;
            ASYNC_DISPOSABLE_STACK_SYNC_DISPOSE: GcRef<AsyncDisposableStackSyncDisposeContext>, Immutable, Nullable;
            REGEXP_LEGACY_ACCESSOR: GcRef<RegExpLegacyAccessorContext>, Immutable, Nullable;
            SHADOW_REALM_WRAPPED_FUNCTION: GcRef<ShadowRealmWrappedFunctionContext>, Immutable, Nullable;
            SHADOW_REALM_IMPORT: GcRef<ShadowRealmImportContext>, Immutable, Nullable;
            READABLE_STREAM_CONTROLLER: GcRef<ReadableByteStreamControllerObject>, Immutable, Nullable;
        }
        struct ShadowRealmWrappedFunctionContext => ShadowRealmWrappedFunctionContextSchema {
            TARGET: GcRef<StoredValue>, Immutable, NonNullable;
        }
        struct ShadowRealmImportContext => ShadowRealmImportContextSchema {
            NAMESPACE: GcRef<StoredValue>, Immutable, NonNullable;
            EXPORT_NAME: GcRef<StringValue>, Immutable, NonNullable;
        }
        struct ProxyRevocationContext => ProxyRevocationContextSchema {
            PROXY: GcRef<ProxyObject>, Mutable, Nullable;
        }
        struct PromiseResolvingContext => PromiseResolvingContextSchema {
            PROMISE: GcRef<PromiseObject>, Immutable, NonNullable;
            ALREADY_RESOLVED: bool, Mutable, NonNullable;
        }
        // NewPromiseCapability exposes the executor before user Construct
        // returns. It owns mutable, initially Undefined values, including if
        // user code retains the executor. After Construct and callable checks,
        // the future constructor publishes a separate immutable capability.
        // The repeated-executor guard must continue to inspect these values.
        struct PromiseCapabilityExecutorContext => PromiseCapabilityExecutorContextSchema {
            RESOLVE: GcRef<StoredValue>, Mutable, NonNullable;
            REJECT: GcRef<StoredValue>, Mutable, NonNullable;
        }
        struct PromiseCombinatorShared => PromiseCombinatorSharedSchema {
            REMAINING: I64Value, Mutable, NonNullable;
            VALUES: GcRef<ValueArray>, Mutable, NonNullable;
            SETTLE: GcRef<StoredValue>, Immutable, NonNullable;
        }
        struct PromiseKeyedCombinatorShared => PromiseKeyedCombinatorSharedSchema {
            REMAINING: I64Value, Mutable, NonNullable;
            VALUES: GcRef<StoredValue>, Immutable, NonNullable;
            SETTLE: GcRef<StoredValue>, Immutable, NonNullable;
        }
        struct PromiseElementContext => PromiseElementContextSchema {
            INDEX: I64Value, Immutable, NonNullable;
            SHARED: GcRef<PromiseCombinatorShared>, Immutable, NonNullable;
            ALREADY_CALLED: bool, Mutable, NonNullable;
        }
        struct PromiseKeyedElementContext => PromiseKeyedElementContextSchema {
            KEY: GcRef<StoredValue>, Immutable, NonNullable;
            SHARED: GcRef<PromiseKeyedCombinatorShared>, Immutable, NonNullable;
            ALREADY_CALLED: bool, Mutable, NonNullable;
        }
        struct PromiseFinallyContext => PromiseFinallyContextSchema {
            ON_FINALLY: GcRef<StoredValue>, Immutable, NonNullable;
            CONSTRUCTOR: GcRef<StoredValue>, Immutable, NonNullable;
        }
        struct PromiseFinallyValueContext => PromiseFinallyValueContextSchema {
            VALUE: GcRef<StoredValue>, Immutable, NonNullable;
        }
        struct ArrayFromAsyncState => ArrayFromAsyncStateSchema {
            CAPABILITY: GcRef<PromiseCapability>, Immutable, NonNullable;
            THROWAWAY_CAPABILITY: GcRef<PromiseCapability>, Mutable, Nullable;
            SOURCE: GcRef<StoredValue>, Immutable, NonNullable;
            TARGET: GcRef<StoredValue>, Immutable, NonNullable;
            MAPPER: GcRef<StoredValue>, Immutable, NonNullable;
            THIS_ARGUMENT: GcRef<StoredValue>, Immutable, NonNullable;
            INDEX: I64Value, Mutable, NonNullable;
            LENGTH: I64Value, Immutable, NonNullable;
            FULFILLED_CALLBACK: GcRef<FunctionObject>, Mutable, Nullable;
            REJECTED_CALLBACK: GcRef<FunctionObject>, Mutable, Nullable;
            STAGE: ArrayFromAsyncStage, Mutable, NonNullable;
            ITERATOR: GcRef<IteratorRecord>, Immutable, Nullable;
            MODE: ArrayFromAsyncSourceMode, Immutable, NonNullable;
            SAVED_ERROR: GcRef<StoredValue>, Mutable, NonNullable;
        }
        // Caller links are completed before publication. Nested direct eval
        // and escaping arrows reuse this context; each invocation refreshes
        // the snapshots while derived callers keep their original shared cells.
        struct DirectEvalExecutionContext => DirectEvalExecutionContextSchema {
            CLASS_CONTEXT: GcRef<FunctionContext>, Immutable, Nullable;
            HOME_OBJECT: GcRef<StoredValue>, Immutable, NonNullable;
            DERIVED_BINDINGS: GcRef<DirectEvalDerivedBindings>, Immutable, Nullable;
            THIS_SNAPSHOT: GcRef<StoredValue>, Mutable, NonNullable;
            NEW_TARGET_SNAPSHOT: GcRef<StoredValue>, Mutable, NonNullable;
        }
        // The derived activation supplies all four existing cells together.
        // Their identities are fixed; super() updates the shared this/status
        // cell values, which retained direct-eval arrows must observe.
        struct DirectEvalDerivedBindings => DirectEvalDerivedBindingsSchema {
            THIS_CELL: GcRef<BindingCell>, Immutable, NonNullable;
            THIS_STATUS_CELL: GcRef<BindingCell>, Immutable, NonNullable;
            NEW_TARGET_CELL: GcRef<BindingCell>, Immutable, NonNullable;
            ACTIVE_FUNCTION_CELL: GcRef<BindingCell>, Immutable, NonNullable;
        }
        // Unlike construction-only mutable metadata bytes, this data crosses
        // the typed host boundary and is physically immutable in Wasm.
        array NativeSourcePayloadArray => NativeSourcePayloadArraySchema { ELEMENT: I8Value, Immutable, NonNullable; }
        // A global identifier read site's record, made by R for the Global
        // Environment Record the site met: the global object's dictionary
        // entry for the name, when it had one. An entry holds its property's
        // descriptor for as long as the property lives, and a deleted
        // property's entry holds a dead accessor descriptor instead, so the
        // entry's own descriptor says whether it still answers. A record
        // without an entry has a null ENVIRONMENT, and an ABSENCE when the
        // name was provably nowhere on the global object's chain. REMAKES
        // counts the records the site made before this one. An own entry
        // carries the declarative NAMES table that had no shadowing binding. See
        // `environments/global_read_site.rs`.
        struct GlobalReadSiteRecord => GlobalReadSiteRecordSchema {
            ENVIRONMENT: GcRef<Environment>, Immutable, Nullable;
            ENTRY: GcRef<PropertyEntry>, Immutable, Nullable;
            ABSENCE: GcRef<GlobalAbsenceWitness>, Immutable, Nullable;
            REMAKES: I32Value, Immutable, NonNullable;
            NAMES: GcRef<NamedBindingTable>, Immutable, Nullable;
        }
        // What proved a name absent from a Global Environment Record's
        // object record: the global object HEADER's dictionary held no entry
        // for it at this TABLE and insertion LENGTH, its [[Prototype]] was
        // the ordinary object PARENT, whose own [[Prototype]] was null and
        // whose PARENT_STORAGE held no such property either: immutable
        // intrinsic rows, or a dictionary at PARENT_TABLE and
        // PARENT_LENGTH. An insertion grows a dictionary's LENGTH or
        // replaces its table, so the same table at the same length holds
        // the same keys or fewer.
        struct GlobalAbsenceWitness => GlobalAbsenceWitnessSchema {
            ENVIRONMENT: GcRef<Environment>, Immutable, Nullable;
            DICTIONARY: GcRef<OrdinaryPropertyStorage>, Immutable, Nullable;
            TABLE: GcRef<PropertyTable>, Immutable, Nullable;
            LENGTH: I32Value, Immutable, NonNullable;
            HEADER: GcRef<OrdinaryObject>, Immutable, Nullable;
            PARENT: GcRef<OrdinaryObject>, Immutable, Nullable;
            PARENT_STORAGE: GcRef<ObjectPropertyStorage>, Immutable, Nullable;
            PARENT_DICTIONARY: GcRef<OrdinaryPropertyStorage>, Immutable, Nullable;
            PARENT_TABLE: GcRef<PropertyTable>, Immutable, Nullable;
            PARENT_LENGTH: I32Value, Immutable, NonNullable;
        }
        // What a builtin entry guard last proved, whole: every fact of the
        // guard held when the body ran for the Global Environment Record
        // ENVIRONMENT in the Realm REALM, while that Environment's
        // declarative name table was NAMES and the builtin fact epoch was
        // EPOCH. See `functions/builtin_entry_guard.rs`.
        struct BuiltinEntryProof => BuiltinEntryProofSchema {
            ENVIRONMENT: GcRef<Environment>, Immutable, NonNullable;
            REALM: GcRef<RealmRecord>, Immutable, NonNullable;
            NAMES: GcRef<NamedBindingTable>, Immutable, Nullable;
            EPOCH: I64Value, Immutable, NonNullable;
        }
        // Single-word packed `eqref` storage payloads (non-Smi IEEE-754 f64
        // bits and immutable primitive singletons). Appended after all existing
        // layouts so existing GC type indices remain stable.
        struct BoxedNumber => BoxedNumberSchema {
            BITS: I64Value, Immutable, NonNullable;
        }
        struct PackedPrimitive => PackedPrimitiveSchema {
            TAG: I32Value, Immutable, NonNullable;
            SCALAR: I32Value, Immutable, NonNullable;
        }
        }
    };
}
