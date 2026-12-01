//! Bounded fresh data literals and objects grown by plain data adds share
//! immutable string-only shapes. Mutable values remain strongly rooted in inline
//! slots or tag/scalar/reference arrays. Every structural mutation publishes a
//! new storage record: a plain data add moves to the canonical child shape, any
//! other one replaces the complete storage once; no PropertyEntry is fabricated.
use super::property_storage::DictionaryInsertKey;
use super::*;
use crate::gc_types::*;

mod cache;
#[cfg(test)]
pub(crate) use cache::dump_slot_for_test;
pub(crate) use cache::{
    emit_profile_dump, observe_dump_slot, DUMP_SLOT_BYTES, MAX_OBSERVED_RECORDS,
};
mod chain;
mod computed;
mod embed_request_projection;
mod iterator_result;
mod native_function;
mod plain_snapshot;
mod shape;
mod symbols;
mod transition;
pub(crate) use chain::{ChainAnswer, ChainKey};
pub(crate) use transition::MAX_COMPACT_SHAPE_KEYS;

/// A fresh literal of at most this many keys is born with inline slots, and
/// every longer one with tag, scalar and reference arrays.
pub(super) const INLINE_COMPACT_FIELDS: usize = 4;
/// Shapes with at least this many keys probe through their derived index;
/// shorter ones scan, which costs no more than one indexed lookup.
const INDEXED_PROBE_MIN_KEYS: i32 = 3;
/// Smallest index: at most 64 keys need at most 128 buckets.
const MIN_INDEX_CAPACITY: i32 = 8;

impl FunctionBuilder<'_> {
    /// Dictionary-entry consumers cannot observe a compact storage as an entry.
    /// The normal dictionary arm is an inline type check and cast; only a real
    /// transition calls the optimized runtime conversion kernel.
    pub(super) fn emit_dictionary_property_storage(
        &self,
        object: &GcLocal<OrdinaryObject>,
        f: &mut Function,
    ) -> GcLocal<OrdinaryPropertyStorage> {
        let schema = self.runtime_schema();
        let storage = schema.reserve_gc_local(f).initialize(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(object, schema, f)
                .reference(),
            f,
        );
        let result = schema
            .reserve_gc_local::<OrdinaryPropertyStorage, Nullable>(f)
            .initialize_null(schema, f);
        storage.is_subtype::<OrdinaryPropertyStorage>(schema, f);
        f.instruction(&Instruction::If(BlockType::Empty));
        result.replace(
            storage
                .load(schema, f)
                .cast_subtype::<OrdinaryPropertyStorage>(schema, f)
                .nullable(),
            f,
        );
        f.instruction(&Instruction::Else);
        let converted = schema.helper_reference_on_stack(
            schema.call_helper(
                crate::runtime_helpers::OrdinaryPropertyStorageEnsureArguments::new(object),
                self.runtime_helper_base()
                    .expect("ordinary storage requires registered runtime kernels"),
                f,
            ),
        );
        result.replace(converted.nullable(), f);
        f.instruction(&Instruction::End);
        let concrete = schema
            .reserve_gc_local(f)
            .initialize(result.load(schema, f).require_non_null(f), f);
        result.clear(f);
        storage.clear(f);
        concrete
    }

    pub(crate) fn compile_ordinary_property_storage_ensure_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::OrdinaryPropertyStorageEnsure);
        let p = self
            .helper_parameters::<crate::runtime_helpers::OrdinaryPropertyStorageEnsureParameters>(
                &mut f,
            );
        let schema = self.runtime_schema();
        let base = schema.reserve_gc_local(&mut f).initialize(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(&p.object, schema, &mut f)
                .reference(),
            &mut f,
        );
        let result = schema
            .reserve_gc_local::<OrdinaryPropertyStorage, Nullable>(&mut f)
            .initialize_null(schema, &mut f);
        base.is_subtype::<OrdinaryPropertyStorage>(schema, &mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        result.replace(
            base.load(schema, &mut f)
                .cast_subtype::<OrdinaryPropertyStorage>(schema, &mut f)
                .nullable(),
            &mut f,
        );
        f.instruction(&Instruction::Else);
        base.is_subtype::<IntrinsicPropertyStorage>(schema, &mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        let intrinsic = schema.reserve_gc_local(&mut f).initialize(
            base.load(schema, &mut f)
                .cast_subtype::<IntrinsicPropertyStorage>(schema, &mut f),
            &mut f,
        );
        let converted = self.emit_promote_intrinsic_properties(&p.object, &intrinsic, &mut f)?;
        result.replace(converted.load(schema, &mut f).nullable(), &mut f);
        converted.clear(&mut f);
        intrinsic.clear(&mut f);
        f.instruction(&Instruction::Else);
        base.is_subtype::<crate::gc_types::GlobalBuiltinBacking>(schema, &mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        let backing = schema.reserve_gc_local(&mut f).initialize(
            base.load(schema, &mut f)
                .cast_subtype::<crate::gc_types::GlobalBuiltinBacking>(schema, &mut f),
            &mut f,
        );
        let append = self.emit_ensure_global_builtin_append(&backing, &mut f);
        result.replace(append.load(schema, &mut f).nullable(), &mut f);
        append.clear(&mut f);
        backing.clear(&mut f);
        f.instruction(&Instruction::Else);
        base.is_subtype::<InlineSymbolPropertyStorage>(schema, &mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        let symbols = schema.reserve_gc_local(&mut f).initialize(
            base.load(schema, &mut f)
                .cast_subtype::<InlineSymbolPropertyStorage>(schema, &mut f),
            &mut f,
        );
        let converted = self.emit_promote_inline_symbols(&p.object, &symbols, &mut f);
        result.replace(converted.load(schema, &mut f).nullable(), &mut f);
        converted.clear(&mut f);
        symbols.clear(&mut f);
        f.instruction(&Instruction::Else);
        let compact = schema.reserve_gc_local(&mut f).initialize(
            base.load(schema, &mut f)
                .cast_subtype::<CompactDataStorage>(schema, &mut f),
            &mut f,
        );
        let entries = schema
            .reserve_gc_local(&mut f)
            .initialize(schema.empty_property_table(&mut f), &mut f);
        let buckets = schema
            .reserve_gc_local(&mut f)
            .initialize(schema.empty_property_index(&mut f), &mut f);
        let dictionary = schema.reserve_gc_local(&mut f).initialize(
            schema.struct_type::<OrdinaryPropertyStorage>().construct(
                (
                    GcOperand::reference(&entries, schema),
                    GcOperand::i32(0),
                    GcOperand::reference(&buckets, schema),
                ),
                &mut f,
            ),
            &mut f,
        );
        let keys = self.emit_compact_shape_keys(&compact, &mut f);
        let attributes = self.emit_compact_data_attributes(&compact, &mut f);
        let count = schema.reserve_i32_local(&mut f);
        let index = schema.reserve_i32_local(&mut f);
        schema
            .array_type::<CompactShapeKeys>()
            .length(&keys, schema, &mut f);
        count.store(&mut f);
        f.instruction(&Instruction::I32Const(0));
        index.store(&mut f);
        let value = schema.reserve_value_local(&mut f);
        let exit = self.open_frame(ControlFrameKind::Block, &mut f);
        let repeat = self.open_frame(ControlFrameKind::Loop, &mut f);
        index.load(&mut f);
        count.load(&mut f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(exit, &mut f);
        let name = schema.reserve_gc_local(&mut f).initialize(
            schema
                .array_type::<CompactShapeKeys>()
                .read(&keys, index, schema, &mut f)
                .reference(),
            &mut f,
        );
        let key = PropertyKeyLocals::from_string(schema, &name, &mut f);
        self.emit_compact_value_at(&compact, index, &value, &mut f);
        let descriptor = self.emit_alloc_data_property_descriptor_with_word(
            attributes.operand(),
            &value,
            &mut f,
        );
        let hash = schema.reserve_i64_local(&mut f);
        self.emit_property_key_hash(&key, hash, &mut f);
        self.emit_ordinary_insert_in_dictionary(
            &dictionary,
            hash,
            DictionaryInsertKey::Absent(&key),
            &descriptor,
            &mut f,
        );
        schema.release_i64_local(hash, &mut f);
        descriptor.clear(&mut f);
        key.clear(&mut f);
        name.clear(&mut f);
        index.load(&mut f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(&mut f);
        self.emit_branch_to_target(repeat, &mut f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // Publish only after the complete replacement graph owns every value.
        schema.field(OrdinaryObjectSchema::PROPERTIES).write(
            &p.object,
            GcOperand::subtype_reference(&dictionary, schema),
            schema,
            &mut f,
        );
        // Non-constructor native functions keep their initial `length`/`name`
        // properties in a non-writable compact shape until the first own
        // mutation promotes them here; ending the epoch invalidates any cached
        // builtin entry proof that assumed their own properties were untouched.
        attributes.load(&mut f);
        f.instruction(&Instruction::I32Const(DescriptorMask::WRITABLE.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, &mut f);
        schema.emit_advance_builtin_fact_epoch(&mut f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        result.replace(dictionary.load(schema, &mut f).nullable(), &mut f);
        attributes.clear(schema, &mut f);
        value.clear(&mut f);
        keys.clear(&mut f);
        dictionary.clear(&mut f);
        buckets.clear(&mut f);
        entries.clear(&mut f);
        compact.clear(&mut f);
        schema.release_i32_local(index, &mut f);
        schema.release_i32_local(count, &mut f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        result.load(schema, &mut f).require_non_null(&mut f);
        result.clear(&mut f);
        base.clear(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    pub(crate) fn emit_compact_shape_keys(
        &self,
        storage: &GcLocal<CompactDataStorage>,
        f: &mut Function,
    ) -> GcLocal<CompactShapeKeys> {
        let schema = self.runtime_schema();
        let shape = schema.reserve_gc_local(f).initialize(
            schema
                .field(CompactDataStorageSchema::SHAPE)
                .read(storage, schema, f)
                .reference(),
            f,
        );
        let keys = schema.reserve_gc_local(f).initialize(
            schema
                .field(CompactDataShapeSchema::KEYS)
                .read(&shape, schema, f)
                .reference(),
            f,
        );
        shape.clear(f);
        keys
    }

    /// Immutable uniform data attributes travel with the shape. Reading the
    /// declared word retains its typed domain through descriptor publication.
    fn emit_compact_data_attributes(
        &self,
        storage: &GcLocal<CompactDataStorage>,
        f: &mut Function,
    ) -> GcI32DomainLocal<crate::heap::DescriptorWord> {
        let schema = self.runtime_schema();
        let shape = schema.reserve_gc_local(f).initialize(
            schema
                .field(CompactDataStorageSchema::SHAPE)
                .read(storage, schema, f)
                .reference(),
            f,
        );
        let attributes = GcI32DomainLocal::new(
            schema,
            StoredPropertyAttributes::Data {
                writable: true,
                enumerable: true,
                configurable: true,
            }
            .descriptor_word(),
            f,
        );
        schema
            .field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&shape, schema, f)
            .store_domain(&attributes, f);
        shape.clear(f);
        attributes
    }

    /// A canonical string key and the actual immutable shape decide the slot.
    /// Symbols never compare equal and cannot be retained in shape metadata.
    pub(super) fn emit_compact_slot_probe(
        &mut self,
        storage: &GcLocal<CompactDataStorage>,
        key: &PropertyKeyLocals,
        slot: I32Local,
        found: I32Local,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        f.instruction(&Instruction::I32Const(0));
        found.store(f);
        key.value().tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        let name = schema
            .reserve_gc_local(f)
            .initialize(key.value().cast_reference::<StringValue>(schema, f), f);
        let hash = schema.reserve_i64_local(f);
        self.emit_string_key_hash(&name, hash, f);
        self.emit_compact_slot_probe_prepared(storage, &name, hash, slot, found, f);
        schema.release_i64_local(hash, f);
        name.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(())
    }

    /// Shape keys are compared by identity first. Every other candidate needs
    /// equal contents, so a prepared nonzero hash that differs rejects it
    /// without reading code units; an unprepared (zero) hash still compares.
    /// Shapes with more keys look the key up through their derived index.
    pub(super) fn emit_compact_slot_probe_prepared(
        &mut self,
        storage: &GcLocal<CompactDataStorage>,
        name: &GcLocal<StringValue>,
        hash: I64Local,
        slot: I32Local,
        found: I32Local,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let shape = schema.reserve_gc_local(f).initialize(
            schema
                .field(CompactDataStorageSchema::SHAPE)
                .read(storage, schema, f)
                .reference(),
            f,
        );
        self.emit_compact_shape_probe_prepared(&shape, name, hash, slot, found, f);
        shape.clear(f);
    }

    /// The same probe of an immutable shape: where `name` is, if anywhere.
    pub(super) fn emit_compact_shape_probe_prepared(
        &mut self,
        shape: &GcLocal<CompactDataShape>,
        name: &GcLocal<StringValue>,
        hash: I64Local,
        slot: I32Local,
        found: I32Local,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        f.instruction(&Instruction::I32Const(0));
        found.store(f);
        let keys = schema.reserve_gc_local(f).initialize(
            schema
                .field(CompactDataShapeSchema::KEYS)
                .read(shape, schema, f)
                .reference(),
            f,
        );
        let length = schema.reserve_i32_local(f);
        schema
            .array_type::<CompactShapeKeys>()
            .length(&keys, schema, f);
        length.store(f);
        length.load(f);
        f.instruction(&Instruction::I32Const(INDEXED_PROBE_MIN_KEYS));
        f.instruction(&Instruction::I32GeU);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_compact_indexed_probe(shape, &keys, name, hash, slot, found, f);
        f.instruction(&Instruction::Else);
        f.instruction(&Instruction::I32Const(0));
        slot.store(f);
        let exit = self.open_frame(ControlFrameKind::Block, f);
        let repeat = self.open_frame(ControlFrameKind::Loop, f);
        slot.load(f);
        length.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(exit, f);
        let candidate = schema.reserve_gc_local(f).initialize(
            schema
                .array_type::<CompactShapeKeys>()
                .read(&keys, slot, schema, f)
                .reference(),
            f,
        );
        self.emit_compact_key_matches_i32(&candidate, name, hash, f);
        found.store(f);
        candidate.clear(f);
        found.load(f);
        self.emit_branch_if_to_target(exit, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        slot.store(f);
        self.emit_branch_to_target(repeat, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        schema.release_i32_local(length, f);
        keys.clear(f);
    }

    /// Open addressing over the shape's derived index: an empty bucket proves
    /// absence, and an occupied bucket names a slot whose key is compared
    /// exactly as in the linear scan. Capacity guarantees an empty bucket.
    #[allow(clippy::too_many_arguments)]
    fn emit_compact_indexed_probe(
        &mut self,
        shape: &GcLocal<CompactDataShape>,
        keys: &GcLocal<CompactShapeKeys>,
        name: &GcLocal<StringValue>,
        hash: I64Local,
        slot: I32Local,
        found: I32Local,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let buckets = schema.array_type::<OrdinaryPropertyIndex>();
        let derived = schema
            .reserve_gc_local::<OrdinaryPropertyIndex, Nullable>(f)
            .initialize(
                schema
                    .field(CompactDataShapeSchema::INDEX)
                    .read(shape, schema, f)
                    .reference(),
                f,
            );
        derived.load(schema, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let built = schema.helper_reference_on_stack(
            schema.call_helper(
                crate::runtime_helpers::CompactShapeIndexArguments::new(shape),
                self.runtime_helper_base()
                    .expect("compact probes require the registered shape index kernel"),
                f,
            ),
        );
        derived.replace(built.nullable(), f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let index = schema
            .reserve_gc_local(f)
            .initialize(derived.load(schema, f).require_non_null(f), f);
        derived.clear(f);
        let mask = schema.reserve_i32_local(f);
        buckets.length(&index, schema, f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        mask.store(f);
        let bucket = schema.reserve_i32_local(f);
        hash.load(f);
        f.instruction(&Instruction::I32WrapI64);
        mask.load(f);
        f.instruction(&Instruction::I32And);
        bucket.store(f);
        let exit = self.open_frame(ControlFrameKind::Block, f);
        let repeat = self.open_frame(ControlFrameKind::Loop, f);
        buckets.read(&index, bucket, schema, f).store(slot, f);
        slot.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(exit, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        slot.store(f);
        let candidate = schema.reserve_gc_local(f).initialize(
            schema
                .array_type::<CompactShapeKeys>()
                .read(keys, slot, schema, f)
                .reference(),
            f,
        );
        self.emit_compact_key_matches_i32(&candidate, name, hash, f);
        found.store(f);
        candidate.clear(f);
        found.load(f);
        self.emit_branch_if_to_target(exit, f);
        bucket.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        mask.load(f);
        f.instruction(&Instruction::I32And);
        bucket.store(f);
        self.emit_branch_to_target(repeat, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        schema.release_i32_local(bucket, f);
        schema.release_i32_local(mask, f);
        index.clear(f);
    }

    /// Builds and publishes a shape's index: a power-of-two bucket array more
    /// than twice the key count, so every probe meets an empty bucket. Keys are
    /// distinct and immutable, so one build serves the shape's lifetime.
    pub(crate) fn compile_compact_shape_index_helper(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::CompactShapeIndex);
        let p =
            self.helper_parameters::<crate::runtime_helpers::CompactShapeIndexParameters>(&mut f);
        let schema = self.runtime_schema();
        let buckets = schema.array_type::<OrdinaryPropertyIndex>();
        let keys = schema.reserve_gc_local(&mut f).initialize(
            schema
                .field(CompactDataShapeSchema::KEYS)
                .read(&p.shape, schema, &mut f)
                .reference(),
            &mut f,
        );
        let count = schema.reserve_i32_local(&mut f);
        schema
            .array_type::<CompactShapeKeys>()
            .length(&keys, schema, &mut f);
        count.store(&mut f);
        let capacity = schema.reserve_i32_local(&mut f);
        capacity.set_constant(MIN_INDEX_CAPACITY, &mut f);
        let sized = self.open_frame(ControlFrameKind::Block, &mut f);
        let doubling = self.open_frame(ControlFrameKind::Loop, &mut f);
        capacity.load(&mut f);
        count.load(&mut f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Shl);
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(sized, &mut f);
        capacity.load(&mut f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Shl);
        capacity.store(&mut f);
        self.emit_branch_to_target(doubling, &mut f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let index = schema
            .reserve_gc_local(&mut f)
            .initialize(buckets.filled(GcOperand::i32(0), capacity, &mut f), &mut f);
        let slot = schema.reserve_i32_local(&mut f);
        let bucket = schema.reserve_i32_local(&mut f);
        let ordinal = schema.reserve_i32_local(&mut f);
        let hash = schema.reserve_i64_local(&mut f);
        slot.set_constant(0, &mut f);
        let done = self.open_frame(ControlFrameKind::Block, &mut f);
        let each = self.open_frame(ControlFrameKind::Loop, &mut f);
        slot.load(&mut f);
        count.load(&mut f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, &mut f);
        let key = schema.reserve_gc_local(&mut f).initialize(
            schema
                .array_type::<CompactShapeKeys>()
                .read(&keys, slot, schema, &mut f)
                .reference(),
            &mut f,
        );
        self.emit_string_key_hash(&key, hash, &mut f);
        key.clear(&mut f);
        hash.load(&mut f);
        f.instruction(&Instruction::I32WrapI64);
        capacity.load(&mut f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32And);
        bucket.store(&mut f);
        let placed = self.open_frame(ControlFrameKind::Block, &mut f);
        let probing = self.open_frame(ControlFrameKind::Loop, &mut f);
        buckets
            .read(&index, bucket, schema, &mut f)
            .store(ordinal, &mut f);
        ordinal.load(&mut f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(placed, &mut f);
        bucket.load(&mut f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        capacity.load(&mut f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32And);
        bucket.store(&mut f);
        self.emit_branch_to_target(probing, &mut f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        slot.load(&mut f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        ordinal.store(&mut f);
        buckets.write(
            &index,
            bucket,
            GcOperand::i32_local(ordinal),
            schema,
            &mut f,
        );
        ordinal.load(&mut f);
        slot.store(&mut f);
        self.emit_branch_to_target(each, &mut f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        schema.field(CompactDataShapeSchema::INDEX).write(
            &p.shape,
            GcOperand::nullable_reference(&index, schema),
            schema,
            &mut f,
        );
        index.load(schema, &mut f);
        schema.release_i64_local(hash, &mut f);
        schema.release_i32_local(ordinal, &mut f);
        schema.release_i32_local(bucket, &mut f);
        schema.release_i32_local(slot, &mut f);
        index.clear(&mut f);
        schema.release_i32_local(capacity, &mut f);
        schema.release_i32_local(count, &mut f);
        keys.clear(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    /// Leaves SameValue(candidate, name) for two Strings on the stack. `hash`
    /// is the name's prepared raw key hash.
    pub(super) fn emit_compact_key_matches_i32(
        &self,
        candidate: &GcLocal<StringValue>,
        name: &GcLocal<StringValue>,
        hash: I64Local,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        candidate.load(schema, f);
        name.load(schema, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::Else);
        let prepared = schema.reserve_i64_local(f);
        schema
            .field(StringValueSchema::RAW_KEY_HASH)
            .read(candidate, schema, f)
            .store_i64(prepared, f);
        prepared.load(f);
        hash.load(f);
        f.instruction(&Instruction::I64Eq);
        prepared.load(f);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32Or);
        f.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        self.emit_string_payload_equality_i32(candidate, name, f);
        f.instruction(&Instruction::Else);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::End);
        schema.release_i64_local(prepared, f);
        f.instruction(&Instruction::End);
    }

    /// Shape keys are long-lived; preparing their hash once lets every later
    /// probe reject a different key without comparing contents.
    pub(super) fn emit_prepare_compact_key_hash(
        &mut self,
        key: &GcLocal<StringValue>,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let hash = schema.reserve_i64_local(f);
        self.emit_string_key_hash(key, hash, f);
        schema.release_i64_local(hash, f);
    }
}

impl RuntimeSchema {
    /// Both sealed layouts share the immutable shape prefix. Exact casts
    /// avoid a runtime subtype query against the open compact base.
    pub(crate) fn emit_compact_storage_or_branch(
        &self,
        base: &GcLocal<ObjectPropertyStorage>,
        miss: crate::LabelDepth,
        f: &mut Function,
    ) -> GcStackReference<CompactDataStorage> {
        let result = self.reference_type::<CompactDataStorage>(GcNullability::NonNullable);
        f.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(result))));
        let compact = ReferenceResultBlock::<CompactDataStorage>::opened(f.label_depth());
        let source = self.reference_type::<ObjectPropertyStorage>(GcNullability::NonNullable);
        let _ = base.load(self, f);
        for layout in [
            self.reference_type::<InlineCompactDataStorage>(GcNullability::NonNullable),
            self.reference_type::<ArrayCompactDataStorage>(GcNullability::NonNullable),
        ] {
            f.instruction(&Instruction::BrOnCast {
                relative_depth: 0,
                from_ref_type: source,
                to_ref_type: layout,
            });
        }
        f.instruction(&Instruction::Drop);
        f.branch_to_label(miss);
        compact.close(f)
    }

    /// Reads a slot already proved by a key probe or cache for this shape.
    pub(crate) fn emit_compact_recorded_value_at(
        &self,
        storage: &GcLocal<CompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        self.emit_compact_slot_value(storage, slot, value, true, f);
    }

    fn emit_compact_slot_value(
        &self,
        storage: &GcLocal<CompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        slot_proved: bool,
        f: &mut Function,
    ) {
        storage.is_subtype::<InlineCompactDataStorage>(self, f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let inline = self.reserve_gc_local(f).initialize(
            storage
                .load(self, f)
                .cast_subtype::<InlineCompactDataStorage>(self, f),
            f,
        );
        if !slot_proved {
            self.emit_check_inline_compact_slot(&inline, slot, f);
        }
        self.emit_inline_compact_recorded_value_at(&inline, slot, value, f);
        inline.clear(f);
        f.instruction(&Instruction::Else);
        let array = self.reserve_gc_local(f).initialize(
            storage
                .load(self, f)
                .cast_subtype::<ArrayCompactDataStorage>(self, f),
            f,
        );
        self.emit_array_compact_value_at(&array, slot, value, f);
        array.clear(f);
        f.instruction(&Instruction::End);
    }

    /// Inline storage cannot silently alias slot one for an invalid index.
    /// The immutable shape is also the logical extent for a one-slot record.
    fn emit_check_inline_compact_slot(
        &self,
        storage: &GcLocal<InlineCompactDataStorage>,
        slot: I32Local,
        f: &mut Function,
    ) {
        let schema = self;
        let shape = schema.reserve_gc_local(f).initialize(
            schema
                .field(InlineCompactDataStorageSchema::SHAPE)
                .read(storage, schema, f)
                .reference(),
            f,
        );
        let keys = schema.reserve_gc_local(f).initialize(
            schema
                .field(CompactDataShapeSchema::KEYS)
                .read(&shape, schema, f)
                .reference(),
            f,
        );
        slot.load(f);
        schema
            .array_type::<CompactShapeKeys>()
            .length(&keys, schema, f);
        f.instruction(&Instruction::I32GeU);
        slot.load(f);
        f.instruction(&Instruction::I32Const(INLINE_COMPACT_FIELDS as i32));
        f.instruction(&Instruction::I32GeU);
        f.instruction(&Instruction::I32Or);
        f.instruction(&Instruction::If(BlockType::Empty));
        f.instruction(&Instruction::Unreachable);
        f.instruction(&Instruction::End);
        keys.clear(f);
        shape.clear(f);
    }

    /// The value at a slot that a site record proves for this storage's
    /// shape: the record holds the slot it found by probing that very
    /// immutable shape, so the slot lies within the shape's extent and the
    /// extent check above would repeat the proof.
    fn emit_inline_compact_recorded_value_at(
        &self,
        storage: &GcLocal<InlineCompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let schema = self;
        schema
            .field(InlineCompactDataStorageSchema::PACKED_TAGS)
            .read(storage, schema, f)
            .store(value.tag(), f);
        value.tag().load(f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(3));
        f.instruction(&Instruction::I32Shl);
        f.instruction(&Instruction::I32ShrU);
        f.instruction(&Instruction::I32Const(255));
        f.instruction(&Instruction::I32And);
        value.tag().store(f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        slot.load(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::If(BlockType::Empty));
        schema
            .field(InlineCompactDataStorageSchema::SCALAR0)
            .read(storage, schema, f)
            .store_i64(value.scalar(), f);
        schema
            .field(InlineCompactDataStorageSchema::REFERENCE0)
            .read(storage, schema, f)
            .store_eq(value.reference(), f);
        f.instruction(&Instruction::Else);
        schema
            .field(InlineCompactDataStorageSchema::SCALAR1)
            .read(storage, schema, f)
            .store_i64(value.scalar(), f);
        schema
            .field(InlineCompactDataStorageSchema::REFERENCE1)
            .read(storage, schema, f)
            .store_eq(value.reference(), f);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::Else);
        slot.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::If(BlockType::Empty));
        schema
            .field(InlineCompactDataStorageSchema::SCALAR2)
            .read(storage, schema, f)
            .store_i64(value.scalar(), f);
        schema
            .field(InlineCompactDataStorageSchema::REFERENCE2)
            .read(storage, schema, f)
            .store_eq(value.reference(), f);
        f.instruction(&Instruction::Else);
        schema
            .field(InlineCompactDataStorageSchema::SCALAR3)
            .read(storage, schema, f)
            .store_i64(value.scalar(), f);
        schema
            .field(InlineCompactDataStorageSchema::REFERENCE3)
            .read(storage, schema, f)
            .store_eq(value.reference(), f);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
    }

    fn emit_array_compact_value_at(
        &self,
        storage: &GcLocal<ArrayCompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let schema = self;
        let tags = schema
            .field(ArrayCompactDataStorageSchema::TAGS)
            .read(storage, schema, f)
            .reference();
        schema
            .array_type::<CompactTagArray>()
            .read_top(tags, slot, f)
            .store(value.tag(), f);
        // An absent backing holds a zero word and a null reference in every
        // slot. Each backing is read once and held by no local.
        value.scalar().set_constant(0, f);
        f.instruction(&Instruction::Block(BlockType::Empty));
        let absent = f.label_depth();
        let scalars = schema
            .field(ArrayCompactDataStorageSchema::SCALARS)
            .read(storage, schema, f)
            .reference()
            .non_null_or_branch(absent, f);
        schema
            .array_type::<CompactScalarArray>()
            .read_top(scalars, slot, f)
            .store_i64(value.scalar(), f);
        f.instruction(&Instruction::End);
        value.reference().clear(f);
        f.instruction(&Instruction::Block(BlockType::Empty));
        let absent = f.label_depth();
        let references = schema
            .field(ArrayCompactDataStorageSchema::REFERENCES)
            .read(storage, schema, f)
            .reference()
            .non_null_or_branch(absent, f);
        schema
            .array_type::<CompactReferenceArray>()
            .read_top(references, slot, f)
            .store_eq(value.reference(), f);
        f.instruction(&Instruction::End);
    }
}

impl FunctionBuilder<'_> {
    pub(in crate::objects) fn emit_compact_value_at(
        &self,
        storage: &GcLocal<CompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        self.runtime_schema()
            .emit_compact_slot_value(storage, slot, value, false, f);
    }

    fn emit_inline_compact_value_at(
        &self,
        storage: &GcLocal<InlineCompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        self.runtime_schema()
            .emit_check_inline_compact_slot(storage, slot, f);
        self.emit_inline_compact_recorded_value_at(storage, slot, value, f);
    }

    fn emit_inline_compact_recorded_value_at(
        &self,
        storage: &GcLocal<InlineCompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        self.runtime_schema()
            .emit_inline_compact_recorded_value_at(storage, slot, value, f);
    }

    fn emit_array_compact_value_at(
        &self,
        storage: &GcLocal<ArrayCompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        self.runtime_schema()
            .emit_array_compact_value_at(storage, slot, value, f);
    }

    /// Repeated literal/native metadata stores marshal only the original value
    /// tuple. The complete storage dispatch and lazy array writes live once in R.
    pub(super) fn emit_compact_store_at(
        &self,
        storage: &GcLocal<CompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        schema.call_helper(
            crate::runtime_helpers::CompactDataStoreArguments::new(storage, slot, value),
            self.runtime_helper_base()
                .expect("compact storage requires its registered store helper"),
            f,
        );
    }

    pub(crate) fn compile_compact_data_store_helper(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::CompactDataStore);
        let p =
            self.helper_parameters::<crate::runtime_helpers::CompactDataStoreParameters>(&mut f);
        let schema = self.runtime_schema();
        p.storage
            .is_subtype::<InlineCompactDataStorage>(schema, &mut f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let inline = schema.reserve_gc_local(&mut f).initialize(
            p.storage
                .load(schema, &mut f)
                .cast_subtype::<InlineCompactDataStorage>(schema, &mut f),
            &mut f,
        );
        self.emit_inline_compact_store_at(&inline, p.slot, &p.value, &mut f);
        inline.clear(&mut f);
        f.instruction(&Instruction::Else);
        let array = schema.reserve_gc_local(&mut f).initialize(
            p.storage
                .load(schema, &mut f)
                .cast_subtype::<ArrayCompactDataStorage>(schema, &mut f),
            &mut f,
        );
        self.emit_array_compact_store_at(&array, p.slot, &p.value, &mut f);
        array.clear(&mut f);
        f.instruction(&Instruction::End);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    fn emit_inline_compact_store_at(
        &self,
        storage: &GcLocal<InlineCompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        self.runtime_schema()
            .emit_check_inline_compact_slot(storage, slot, f);
        self.emit_inline_compact_recorded_store_at(storage, slot, value, f);
    }

    /// The store at a slot that a site record proves for this storage's
    /// shape, as for [`Self::emit_inline_compact_recorded_value_at`].
    fn emit_inline_compact_recorded_store_at(
        &self,
        storage: &GcLocal<InlineCompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let shift = schema.reserve_i32_local(f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(8));
        f.instruction(&Instruction::I32Mul);
        shift.store(f);
        let tags = schema.reserve_i32_local(f);
        schema
            .field(InlineCompactDataStorageSchema::PACKED_TAGS)
            .read(storage, schema, f)
            .store(tags, f);
        tags.load(f);
        f.instruction(&Instruction::I32Const(255));
        shift.load(f);
        f.instruction(&Instruction::I32Shl);
        f.instruction(&Instruction::I32Const(-1));
        f.instruction(&Instruction::I32Xor);
        f.instruction(&Instruction::I32And);
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(255));
        f.instruction(&Instruction::I32And);
        shift.load(f);
        f.instruction(&Instruction::I32Shl);
        f.instruction(&Instruction::I32Or);
        tags.store(f);
        schema
            .field(InlineCompactDataStorageSchema::PACKED_TAGS)
            .write(storage, GcOperand::i32_local(tags), schema, f);
        // Every assignment replaces the complete tuple. Null writes must
        // retire a previous strong edge even when the new tag is a scalar.
        slot.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        slot.load(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::If(BlockType::Empty));
        schema.field(InlineCompactDataStorageSchema::SCALAR0).write(
            storage,
            GcOperand::i64_local(value.scalar()),
            schema,
            f,
        );
        schema
            .field(InlineCompactDataStorageSchema::REFERENCE0)
            .write(
                storage,
                GcOperand::eq_reference(value.reference()),
                schema,
                f,
            );
        f.instruction(&Instruction::Else);
        schema.field(InlineCompactDataStorageSchema::SCALAR1).write(
            storage,
            GcOperand::i64_local(value.scalar()),
            schema,
            f,
        );
        schema
            .field(InlineCompactDataStorageSchema::REFERENCE1)
            .write(
                storage,
                GcOperand::eq_reference(value.reference()),
                schema,
                f,
            );
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::Else);
        slot.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::If(BlockType::Empty));
        schema.field(InlineCompactDataStorageSchema::SCALAR2).write(
            storage,
            GcOperand::i64_local(value.scalar()),
            schema,
            f,
        );
        schema
            .field(InlineCompactDataStorageSchema::REFERENCE2)
            .write(
                storage,
                GcOperand::eq_reference(value.reference()),
                schema,
                f,
            );
        f.instruction(&Instruction::Else);
        schema.field(InlineCompactDataStorageSchema::SCALAR3).write(
            storage,
            GcOperand::i64_local(value.scalar()),
            schema,
            f,
        );
        schema
            .field(InlineCompactDataStorageSchema::REFERENCE3)
            .write(
                storage,
                GcOperand::eq_reference(value.reference()),
                schema,
                f,
            );
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        schema.release_i32_local(tags, f);
        schema.release_i32_local(shift, f);
    }

    fn emit_array_compact_store_at(
        &self,
        storage: &GcLocal<ArrayCompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let tags = schema.reserve_gc_local(f).initialize(
            schema
                .field(ArrayCompactDataStorageSchema::TAGS)
                .read(storage, schema, f)
                .reference(),
            f,
        );
        let scalars = schema.reserve_gc_local(f).initialize(
            schema
                .field(ArrayCompactDataStorageSchema::SCALARS)
                .read(storage, schema, f)
                .reference(),
            f,
        );
        let references = schema.reserve_gc_local(f).initialize(
            schema
                .field(ArrayCompactDataStorageSchema::REFERENCES)
                .read(storage, schema, f)
                .reference(),
            f,
        );
        schema.array_type::<CompactTagArray>().write(
            &tags,
            slot,
            GcOperand::i32_local(value.tag()),
            schema,
            f,
        );
        // Missing scalar backing encodes zero bits for every present slot.
        // Allocate only when one slot first needs a nonzero payload; negative
        // zero and NaN have nonzero bits and therefore take this path too.
        scalars.load(schema, f).is_null(f);
        value.scalar().load(f);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::If(BlockType::Empty));
        let length = schema.reserve_i32_local(f);
        schema
            .array_type::<CompactTagArray>()
            .length(&tags, schema, f);
        length.store(f);
        let allocated = schema.reserve_gc_local(f).initialize(
            schema
                .array_type::<CompactScalarArray>()
                .filled(GcOperand::i64(0), length, f),
            f,
        );
        schema.field(ArrayCompactDataStorageSchema::SCALARS).write(
            storage,
            GcOperand::nullable_reference(&allocated, schema),
            schema,
            f,
        );
        scalars.replace(allocated.load(schema, f).nullable(), f);
        allocated.clear(f);
        schema.release_i32_local(length, f);
        f.instruction(&Instruction::End);
        scalars.load(schema, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::If(BlockType::Empty));
        let present = schema
            .reserve_gc_local(f)
            .initialize(scalars.load(schema, f).require_non_null(f), f);
        schema.array_type::<CompactScalarArray>().write(
            &present,
            slot,
            GcOperand::i64_local(value.scalar()),
            schema,
            f,
        );
        present.clear(f);
        f.instruction(&Instruction::End);
        // Missing reference backing encodes null for every present slot. The
        // tag still distinguishes undefined/null/scalars from missing properties.
        references.load(schema, f).is_null(f);
        value.reference().load(f);
        f.instruction(&Instruction::RefIsNull);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::If(BlockType::Empty));
        let length = schema.reserve_i32_local(f);
        schema
            .array_type::<CompactTagArray>()
            .length(&tags, schema, f);
        length.store(f);
        let undefined = schema.reserve_value_local(f);
        undefined.set_undefined(f);
        let allocated = schema.reserve_gc_local(f).initialize(
            schema.array_type::<CompactReferenceArray>().filled(
                GcOperand::eq_reference(undefined.reference()),
                length,
                f,
            ),
            f,
        );
        schema
            .field(ArrayCompactDataStorageSchema::REFERENCES)
            .write(
                storage,
                GcOperand::nullable_reference(&allocated, schema),
                schema,
                f,
            );
        references.replace(allocated.load(schema, f).nullable(), f);
        allocated.clear(f);
        undefined.clear(f);
        schema.release_i32_local(length, f);
        f.instruction(&Instruction::End);
        // Once allocated, every write updates the backing, including null
        // overwrites that must retire the old strong edge.
        references.load(schema, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::If(BlockType::Empty));
        let present = schema
            .reserve_gc_local(f)
            .initialize(references.load(schema, f).require_non_null(f), f);
        schema.array_type::<CompactReferenceArray>().write(
            &present,
            slot,
            GcOperand::eq_reference(value.reference()),
            schema,
            f,
        );
        present.clear(f);
        f.instruction(&Instruction::End);
        references.clear(f);
        scalars.clear(f);
        tags.clear(f);
    }

    /// A store into the array-layout storage of an object that is still
    /// being born, each of whose slots is written once. A value whose scalar
    /// word is zero needs no scalar write: an absent scalar backing encodes
    /// zero and a present one was filled with it. Such a value takes its
    /// reference into the reference backing, when that exists, and its tag.
    /// A nonzero word and a storage without a reference backing branch to
    /// `general` having written nothing; the complete store allocates.
    pub(super) fn emit_fresh_array_compact_store_or_branch(
        &self,
        storage: &GcLocal<ArrayCompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        general: crate::LabelDepth,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        value.scalar().load(f);
        f.instruction(&Instruction::I64Const(0));
        f.instruction(&Instruction::I64Ne);
        f.branch_if_to_label(general);
        let references = schema
            .field(ArrayCompactDataStorageSchema::REFERENCES)
            .read(storage, schema, f)
            .reference()
            .non_null_or_branch(general, f);
        schema.array_type::<CompactReferenceArray>().write_top(
            references,
            slot,
            GcOperand::eq_reference(value.reference()),
            f,
        );
        let tags = schema
            .field(ArrayCompactDataStorageSchema::TAGS)
            .read(storage, schema, f)
            .reference();
        schema.array_type::<CompactTagArray>().write_top(
            tags,
            slot,
            GcOperand::i32_local(value.tag()),
            f,
        );
    }

    /// The shape of a compact storage, null for any other storage. Each
    /// sealed compact layout is identified by one inline cast test; the open
    /// compact base, which Wasmtime tests by a host query, never is.
    fn emit_compact_storage_shape(
        &mut self,
        base: &GcLocal<ObjectPropertyStorage>,
        f: &mut Function,
    ) -> GcLocal<CompactDataShape, Nullable> {
        let schema = self.runtime_schema();
        let shape = schema
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize_null(schema, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let other = self.open_frame(ControlFrameKind::Block, f);
        let array = schema.reserve_gc_local(f).initialize(
            base.sealed_nested_subtype_or_branch::<CompactDataStorage, ArrayCompactDataStorage>(
                schema,
                self.local_branch_label(other),
                f,
            ),
            f,
        );
        shape.replace(
            schema
                .field(ArrayCompactDataStorageSchema::SHAPE)
                .read(&array, schema, f)
                .reference()
                .nullable(),
            f,
        );
        array.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let inline = schema.reserve_gc_local(f).initialize(
            base.sealed_nested_subtype_or_branch::<CompactDataStorage, InlineCompactDataStorage>(
                schema,
                self.local_branch_label(done),
                f,
            ),
            f,
        );
        shape.replace(
            schema
                .field(InlineCompactDataStorageSchema::SHAPE)
                .read(&inline, schema, f)
                .reference()
                .nullable(),
            f,
        );
        inline.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        shape
    }

    /// The store above when no backing array has to be allocated for it: a
    /// nonzero scalar needs the scalar backing and a non-null reference the
    /// reference backing. Without one, branches to `unbacked` before writing
    /// anything, leaving the allocation to the complete store.
    fn emit_array_compact_backed_store_or_branch(
        &self,
        storage: &GcLocal<ArrayCompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        unbacked: crate::emit::ControlTarget,
        f: &mut Function,
    ) {
        let stored = self.emit_array_compact_backed_store_i32(storage, slot, value, f);
        stored.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.runtime_schema().release_i32_local(stored, f);
        self.emit_branch_if_to_target(unbacked, f);
    }

    /// The same store, leaving whether it was made (false when a backing it
    /// needs is absent, having written nothing). Every temporary root is
    /// clear on both outcomes.
    fn emit_array_compact_backed_store_i32(
        &self,
        storage: &GcLocal<ArrayCompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) -> I32Local {
        let schema = self.runtime_schema();
        let stored = schema.reserve_i32_local(f);
        // A nonzero word needs the scalar backing and a non-null reference
        // the reference backing; each backing is read where it is used and
        // held by no local.
        schema
            .field(ArrayCompactDataStorageSchema::SCALARS)
            .read(storage, schema, f)
            .reference()
            .is_null(f);
        value.scalar().load(f);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        schema
            .field(ArrayCompactDataStorageSchema::REFERENCES)
            .read(storage, schema, f)
            .reference()
            .is_null(f);
        value.reference().load(f);
        f.instruction(&Instruction::RefIsNull);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Or);
        f.instruction(&Instruction::I32Eqz);
        stored.store(f);
        stored.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let tags = schema
            .field(ArrayCompactDataStorageSchema::TAGS)
            .read(storage, schema, f)
            .reference();
        schema.array_type::<CompactTagArray>().write_top(
            tags,
            slot,
            GcOperand::i32_local(value.tag()),
            f,
        );
        f.instruction(&Instruction::Block(BlockType::Empty));
        let absent = f.label_depth();
        let scalars = schema
            .field(ArrayCompactDataStorageSchema::SCALARS)
            .read(storage, schema, f)
            .reference()
            .non_null_or_branch(absent, f);
        schema.array_type::<CompactScalarArray>().write_top(
            scalars,
            slot,
            GcOperand::i64_local(value.scalar()),
            f,
        );
        f.instruction(&Instruction::End);
        // A present backing takes every write, including a null overwrite
        // that retires the old strong edge.
        f.instruction(&Instruction::Block(BlockType::Empty));
        let absent = f.label_depth();
        let references = schema
            .field(ArrayCompactDataStorageSchema::REFERENCES)
            .read(storage, schema, f)
            .reference()
            .non_null_or_branch(absent, f);
        schema.array_type::<CompactReferenceArray>().write_top(
            references,
            slot,
            GcOperand::eq_reference(value.reference()),
            f,
        );
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        stored
    }

    /// Callback-free own data probe for the sole ordinary object model.
    /// Internal recipes may allocate and normalize in their defining Realm.
    /// Accessors and absence both miss, leaving full Get/descriptor consumers
    /// free to preserve their required semantics.
    pub(crate) fn emit_ordinary_own_data_value(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        key: &PropertyKeyLocals,
        output: &ValueLocals,
        found: I32Local,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        f.instruction(&Instruction::I32Const(0));
        found.store(f);
        let base = schema.reserve_non_null_gc_local(f).initialize(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(object, schema, f)
                .reference(),
            f,
        );
        let done = self.open_frame(ControlFrameKind::Block, f);
        let other_storage = self.open_frame(ControlFrameKind::Block, f);
        let compact = schema.reserve_non_null_gc_local(f).initialize(
            schema.emit_compact_storage_or_branch(&base, self.local_branch_label(other_storage), f),
            f,
        );
        let slot = schema.reserve_i32_local(f);
        let matched = self.open_frame(ControlFrameKind::Block, f);
        let probe = self.open_frame(ControlFrameKind::Block, f);
        let name = schema.reserve_non_null_gc_local(f).initialize(
            key.value().sealed_reference_or_branch::<StringValue>(
                schema,
                self.local_branch_label(probe),
                f,
            ),
            f,
        );
        schema.emit_hinted_compact_index_or_branch(
            &compact,
            &name,
            slot,
            self.local_branch_label(probe),
            f,
        );
        name.clear(f);
        found.set_constant(1, f);
        self.emit_branch_to_target(matched, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_compact_slot_probe(&compact, key, slot, found, f)?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        found.load(f);
        self.open_frame(ControlFrameKind::If, f);
        schema.emit_compact_recorded_value_at(&compact, slot, output, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        schema.release_i32_local(slot, f);
        compact.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        base.is_subtype::<IntrinsicPropertyStorage>(schema, f);
        self.open_frame(ControlFrameKind::If, f);
        let intrinsic = schema.reserve_gc_local(f).initialize(
            base.load(schema, f)
                .cast_subtype::<IntrinsicPropertyStorage>(schema, f),
            f,
        );
        self.emit_intrinsic_own_data_value(&intrinsic, key, output, found, f)?;
        intrinsic.clear(f);
        f.instruction(&Instruction::Else);
        base.is_subtype::<GlobalBuiltinBacking>(schema, f);
        self.open_frame(ControlFrameKind::If, f);
        let backing = schema.reserve_gc_local(f).initialize(
            base.load(schema, f)
                .cast_subtype::<GlobalBuiltinBacking>(schema, f),
            f,
        );
        self.emit_global_builtin_own_data_value(&backing, key, output, found, f)?;
        backing.clear(f);
        f.instruction(&Instruction::Else);
        let entry = self.emit_ordinary_property_entry(object, key, f)?;
        let descriptor = self.emit_ordinary_entry_descriptor_reference(&entry, f);
        descriptor.load(schema, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let flags = schema.reserve_i32_local(f);
        schema
            .field(PropertyDescriptorSchema::FLAGS)
            .read(&descriptor, schema, f)
            .store(flags, f);
        flags.load(f);
        f.instruction(&Instruction::I32Const(DescriptorMask::ACCESSOR.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_descriptor_data_value_into(&descriptor, output, f);
        f.instruction(&Instruction::I32Const(1));
        found.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        schema.release_i32_local(flags, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        descriptor.clear(f);
        entry.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        base.clear(f);
        Ok(())
    }

    /// ForIn observes these scalars before any callback. Compact shapes and
    /// intrinsic rows already own the attributes; neither needs a descriptor
    /// record or a materialized property value for this observation.
    pub(crate) fn emit_ordinary_own_property_enumerability(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        key: &PropertyKeyLocals,
        found: I32Local,
        enumerable: I32Local,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_ordinary_own_property_attribute(
            object,
            key,
            DescriptorMask::ENUMERABLE,
            found,
            enumerable,
            f,
        )
    }

    pub(super) fn emit_ordinary_own_property_attribute(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        key: &PropertyKeyLocals,
        mask: DescriptorMask,
        found: I32Local,
        attribute: I32Local,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        found.set_constant(0, f);
        attribute.set_constant(0, f);
        let base = schema.reserve_gc_local(f).initialize(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(object, schema, f)
                .reference(),
            f,
        );
        base.is_subtype::<CompactDataStorage>(schema, f);
        self.open_frame(ControlFrameKind::If, f);
        let compact = schema.reserve_gc_local(f).initialize(
            base.load(schema, f)
                .cast_subtype::<CompactDataStorage>(schema, f),
            f,
        );
        let slot = schema.reserve_i32_local(f);
        self.emit_compact_slot_probe(&compact, key, slot, found, f)?;
        found.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let attributes = self.emit_compact_data_attributes(&compact, f);
        attributes.load(f);
        f.instruction(&Instruction::I32Const(mask.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32Eqz);
        attribute.store(f);
        attributes.clear(schema, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        schema.release_i32_local(slot, f);
        compact.clear(f);
        f.instruction(&Instruction::Else);
        base.is_subtype::<IntrinsicPropertyStorage>(schema, f);
        self.open_frame(ControlFrameKind::If, f);
        let intrinsic = schema.reserve_gc_local(f).initialize(
            base.load(schema, f)
                .cast_subtype::<IntrinsicPropertyStorage>(schema, f),
            f,
        );
        let index = schema.reserve_i32_local(f);
        schema
            .call_helper(
                crate::runtime_helpers::IntrinsicPropertyFindArguments::new(&intrinsic, key),
                self.runtime_helper_base()?,
                f,
            )
            .store(index, f);
        index.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GeS);
        found.store(f);
        found.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let row = self.emit_intrinsic_property_row(&intrinsic, index, f);
        row.flags().load(f);
        f.instruction(&Instruction::I32Const(mask.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32Eqz);
        attribute.store(f);
        row.clear(schema, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        schema.release_i32_local(index, f);
        intrinsic.clear(f);
        f.instruction(&Instruction::Else);
        base.is_subtype::<GlobalBuiltinBacking>(schema, f);
        self.open_frame(ControlFrameKind::If, f);
        let backing = schema.reserve_gc_local(f).initialize(
            base.load(schema, f)
                .cast_subtype::<GlobalBuiltinBacking>(schema, f),
            f,
        );
        let flags = self.emit_global_builtin_own_flags(&backing, key, f)?;
        flags.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GeS);
        found.store(f);
        flags.load(f);
        f.instruction(&Instruction::I32Const(mask.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32Eqz);
        found.load(f);
        f.instruction(&Instruction::I32And);
        attribute.store(f);
        schema.release_i32_local(flags, f);
        backing.clear(f);
        f.instruction(&Instruction::Else);
        let entry = self.emit_ordinary_property_entry(object, key, f)?;
        let descriptor = self.emit_ordinary_entry_descriptor_reference(&entry, f);
        descriptor.load(schema, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        found.store(f);
        found.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let flags = schema.reserve_i32_local(f);
        schema
            .field(PropertyDescriptorSchema::FLAGS)
            .read(&descriptor, schema, f)
            .store(flags, f);
        flags.load(f);
        f.instruction(&Instruction::I32Const(mask.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32Eqz);
        attribute.store(f);
        schema.release_i32_local(flags, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        descriptor.clear(f);
        entry.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        base.clear(f);
        Ok(())
    }

    /// Successful existing own-data Set only when target and receiver are the
    /// same concrete ordinary object. Misses perform no mutation or completion.
    pub(super) fn emit_compact_existing_data_write(
        &mut self,
        target: &ValueLocals,
        receiver: &ValueLocals,
        key: &PropertyKeyLocals,
        value: &ValueLocals,
        f: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let schema = self.runtime_schema();
        let handled = schema.reserve_i32_local(f);
        f.instruction(&Instruction::I32Const(0));
        handled.store(f);
        target.reference().load(f);
        receiver.reference().load(f);
        f.instruction(&Instruction::RefEq);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_try_compact_set(receiver, key, value, handled, f)?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(handled)
    }

    fn emit_try_compact_set(
        &mut self,
        receiver: &ValueLocals,
        key: &PropertyKeyLocals,
        value: &ValueLocals,
        found: I32Local,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        f.instruction(&Instruction::I32Const(0));
        found.store(f);
        receiver.reference().load(f);
        f.instruction(&Instruction::RefTestNonNull(
            schema
                .reference_type::<OrdinaryObject>(GcNullability::NonNullable)
                .heap_type,
        ));
        self.open_frame(ControlFrameKind::If, f);
        let object = schema
            .reserve_gc_local(f)
            .initialize(receiver.cast_reference::<OrdinaryObject>(schema, f), f);
        let base = schema.reserve_gc_local(f).initialize(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(&object, schema, f)
                .reference(),
            f,
        );
        base.is_subtype::<CompactDataStorage>(schema, f);
        self.open_frame(ControlFrameKind::If, f);
        let compact = schema.reserve_gc_local(f).initialize(
            base.load(schema, f)
                .cast_subtype::<CompactDataStorage>(schema, f),
            f,
        );
        let slot = schema.reserve_i32_local(f);
        self.emit_compact_slot_probe(&compact, key, slot, found, f)?;
        let attributes = self.emit_compact_data_attributes(&compact, f);
        found.load(f);
        attributes.load(f);
        f.instruction(&Instruction::I32Const(DescriptorMask::WRITABLE.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        found.store(f);
        found.load(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_compact_store_at(&compact, slot, value, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        schema.release_i32_local(slot, f);
        attributes.clear(schema, f);
        compact.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        base.clear(f);
        object.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(())
    }

    /// The same Set for a dictionary receiver: an existing writable own data
    /// property takes the new value in place, which is all that OrdinarySet's
    /// [[DefineOwnProperty]] with only [[Value]] present does to it. Misses
    /// perform no mutation or completion.
    pub(super) fn emit_dictionary_existing_data_write(
        &mut self,
        target: &ValueLocals,
        receiver: &ValueLocals,
        key: &PropertyKeyLocals,
        value: &ValueLocals,
        f: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let schema = self.runtime_schema();
        let handled = schema.reserve_i32_local(f);
        f.instruction(&Instruction::I32Const(0));
        handled.store(f);
        target.reference().load(f);
        receiver.reference().load(f);
        f.instruction(&Instruction::RefEq);
        receiver.reference().load(f);
        f.instruction(&Instruction::RefTestNonNull(
            schema
                .reference_type::<OrdinaryObject>(GcNullability::NonNullable)
                .heap_type,
        ));
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        let object = schema
            .reserve_gc_local(f)
            .initialize(receiver.cast_reference::<OrdinaryObject>(schema, f), f);
        let base = schema.reserve_gc_local(f).initialize(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(&object, schema, f)
                .reference(),
            f,
        );
        base.is_subtype::<OrdinaryPropertyStorage>(schema, f);
        self.open_frame(ControlFrameKind::If, f);
        let entry = self.emit_ordinary_property_entry(&object, key, f)?;
        let descriptor = self.emit_ordinary_entry_descriptor_reference(&entry, f);
        descriptor.load(schema, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let present = schema
            .reserve_gc_local(f)
            .initialize(descriptor.load(schema, f).require_non_null(f), f);
        let flags = schema.reserve_i32_local(f);
        schema
            .field(PropertyDescriptorSchema::FLAGS)
            .read(&present, schema, f)
            .store(flags, f);
        flags.load(f);
        f.instruction(&Instruction::I32Const(DescriptorMask::ACCESSOR.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        flags.load(f);
        f.instruction(&Instruction::I32Const(DescriptorMask::WRITABLE.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        let stored = schema
            .reserve_gc_local(f)
            .initialize(schema.struct_type::<StoredValue>().from_value(value, f), f);
        schema.field(PropertyDescriptorSchema::VALUE).write(
            &present,
            GcOperand::subtype_reference(&stored, schema),
            schema,
            f,
        );
        self.emit_watched_entry_edit(&entry, f);
        schema.field(PropertyEntrySchema::WATCHED).write(
            &entry,
            GcOperand::boolean(false),
            schema,
            f,
        );
        stored.clear(f);
        handled.set_constant(1, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        schema.release_i32_local(flags, f);
        present.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        descriptor.clear(f);
        entry.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        base.clear(f);
        object.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(handled)
    }

    pub(crate) fn compile_ordinary_own_descriptor_helper(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::OrdinaryOwnDescriptor);
        let p = self
            .helper_parameters::<crate::runtime_helpers::OrdinaryOwnDescriptorParameters>(&mut f);
        let schema = self.runtime_schema();
        let output = schema
            .reserve_gc_local::<PropertyDescriptor, Nullable>(&mut f)
            .initialize_null(schema, &mut f);
        let base = schema.reserve_gc_local(&mut f).initialize(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(&p.object, schema, &mut f)
                .reference(),
            &mut f,
        );
        base.is_subtype::<CompactDataStorage>(schema, &mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        let compact = schema.reserve_gc_local(&mut f).initialize(
            base.load(schema, &mut f)
                .cast_subtype::<CompactDataStorage>(schema, &mut f),
            &mut f,
        );
        let found = schema.reserve_i32_local(&mut f);
        let slot = schema.reserve_i32_local(&mut f);
        self.emit_compact_slot_probe(&compact, &p.key, slot, found, &mut f)?;
        found.load(&mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        let value = schema.reserve_value_local(&mut f);
        self.emit_compact_value_at(&compact, slot, &value, &mut f);
        let attributes = self.emit_compact_data_attributes(&compact, &mut f);
        let snapshot = self.emit_alloc_data_property_descriptor_with_word(
            attributes.operand(),
            &value,
            &mut f,
        );
        output.replace(snapshot.load(schema, &mut f).nullable(), &mut f);
        snapshot.clear(&mut f);
        attributes.clear(schema, &mut f);
        value.clear(&mut f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        schema.release_i32_local(slot, &mut f);
        schema.release_i32_local(found, &mut f);
        compact.clear(&mut f);
        f.instruction(&Instruction::Else);
        base.is_subtype::<IntrinsicPropertyStorage>(schema, &mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        let intrinsic = schema.reserve_gc_local(&mut f).initialize(
            base.load(schema, &mut f)
                .cast_subtype::<IntrinsicPropertyStorage>(schema, &mut f),
            &mut f,
        );
        let descriptor = self.emit_intrinsic_own_descriptor(&intrinsic, &p.key, &mut f)?;
        output.replace(descriptor.load(schema, &mut f), &mut f);
        descriptor.clear(&mut f);
        intrinsic.clear(&mut f);
        f.instruction(&Instruction::Else);
        base.is_subtype::<GlobalBuiltinBacking>(schema, &mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        let backing = schema.reserve_gc_local(&mut f).initialize(
            base.load(schema, &mut f)
                .cast_subtype::<GlobalBuiltinBacking>(schema, &mut f),
            &mut f,
        );
        let descriptor = self.emit_global_builtin_own_descriptor(&backing, &p.key, &mut f)?;
        output.replace(descriptor.load(schema, &mut f), &mut f);
        descriptor.clear(&mut f);
        backing.clear(&mut f);
        f.instruction(&Instruction::Else);
        let entry = self.emit_ordinary_property_entry(&p.object, &p.key, &mut f)?;
        let descriptor = self.emit_ordinary_entry_descriptor_reference(&entry, &mut f);
        output.replace(descriptor.load(schema, &mut f), &mut f);
        descriptor.clear(&mut f);
        entry.clear(&mut f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        output.load(schema, &mut f);
        output.clear(&mut f);
        base.clear(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }
}
