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
pub(crate) use cache::emit_profile_dump;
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
        let storage = schema
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                schema
                    .field(OrdinaryObjectSchema::PROPERTIES)
                    .read(object, schema, f)
                    .reference(),
                f,
            );
        let result = schema
            .reserve_gc_local::<OrdinaryPropertyStorage, Nullable>(f)
            .initialize_null(schema, f);
        storage.if_subtype_else::<OrdinaryPropertyStorage, _>(
            schema,
            &mut (),
            f,
            |ordinary, _, f| {
                result.replace(ordinary.nullable(), f);
            },
            |_, f| {
                let converted = schema.helper_reference_on_stack(
                    schema.call_helper(
                        crate::runtime_helpers::OrdinaryPropertyStorageEnsureArguments::new(object),
                        self.runtime_helper_base()
                            .expect("ordinary storage requires registered runtime kernels"),
                        f,
                    ),
                );
                result.replace(converted.nullable(), f);
            },
        );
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
        let base = schema
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(&mut f)
            .initialize(
                schema
                    .field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&p.object, schema, &mut f)
                    .reference(),
                &mut f,
            );
        let result = schema
            .reserve_gc_local::<OrdinaryPropertyStorage, Nullable>(&mut f)
            .initialize_null(schema, &mut f);
        let done = self.open_frame(ControlFrameKind::Block, &mut f);
        base.if_subtype::<OrdinaryPropertyStorage>(schema, &mut f, |ordinary, f| {
            result.replace(ordinary.nullable(), f);
            self.emit_branch_to_target(done, f);
        });
        base.try_if_subtype::<IntrinsicPropertyStorage>(schema, &mut f, |intrinsic_ref, f| {
            let intrinsic = schema.reserve_gc_local(f).initialize(intrinsic_ref, f);
            let converted = self.emit_promote_intrinsic_properties(&p.object, &intrinsic, f)?;
            result.replace(converted.load(schema, f).nullable(), f);
            converted.clear(f);
            intrinsic.clear(f);
            self.emit_branch_to_target(done, f);
            Ok(())
        })?;
        base.if_subtype::<crate::gc_types::GlobalBuiltinBacking>(
            schema,
            &mut f,
            |backing_ref, f| {
                let backing = schema.reserve_gc_local(f).initialize(backing_ref, f);
                let append = self.emit_ensure_global_builtin_append(&backing, f);
                result.replace(append.load(schema, f).nullable(), f);
                append.clear(f);
                backing.clear(f);
                self.emit_branch_to_target(done, f);
            },
        );
        base.if_subtype::<InlineSymbolPropertyStorage>(schema, &mut f, |symbols_ref, f| {
            let symbols = schema.reserve_gc_local(f).initialize(symbols_ref, f);
            let converted = self.emit_promote_inline_symbols(&p.object, &symbols, f);
            result.replace(converted.load(schema, f).nullable(), f);
            converted.clear(f);
            symbols.clear(f);
            self.emit_branch_to_target(done, f);
        });
        // Remaining states are compact: either inline-compact (PROPERTIES == null,
        // INLINE_SHAPE != null) or ArrayCompactDataStorage in PROPERTIES.
        let maybe_shape = schema
            .reserve_gc_local::<CompactDataShape, Nullable>(&mut f)
            .initialize_null(schema, &mut f);
        schema.emit_ordinary_compact_shape(&p.object, &maybe_shape, &mut f);
        let shape = schema.reserve_gc_local(&mut f).initialize(
            maybe_shape.load(schema, &mut f).require_non_null(&mut f),
            &mut f,
        );
        maybe_shape.clear(&mut f);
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
        let keys = self.emit_compact_shape_keys(&shape, &mut f);
        let attributes = self.emit_compact_data_attributes(&shape, &mut f);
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
        self.emit_compact_value_at_object(&p.object, index, &value, &mut f);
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
        // Publish only after the complete replacement graph owns every value,
        // and always clear inline shape/slots so GC never retains dead values.
        self.emit_store_ordinary_properties(&p.object, &dictionary, &mut f);
        schema.emit_clear_ordinary_inline_slots(&p.object, &mut f);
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
        shape.clear(&mut f);
        schema.release_i32_local(index, &mut f);
        schema.release_i32_local(count, &mut f);
        self.pop_control(ControlFrameKind::Block);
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
        shape: &GcLocal<CompactDataShape>,
        f: &mut Function,
    ) -> GcLocal<CompactShapeKeys> {
        let schema = self.runtime_schema();
        schema.reserve_gc_local(f).initialize(
            schema
                .field(CompactDataShapeSchema::KEYS)
                .read(shape, schema, f)
                .reference(),
            f,
        )
    }

    /// Immutable uniform data attributes travel with the shape. Reading the
    /// declared word retains its typed domain through descriptor publication.
    pub(super) fn emit_compact_data_attributes(
        &self,
        shape: &GcLocal<CompactDataShape>,
        f: &mut Function,
    ) -> GcI32DomainLocal<crate::heap::DescriptorWord> {
        let schema = self.runtime_schema();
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
            .read(shape, schema, f)
            .store_domain(&attributes, f);
        attributes
    }

    /// A canonical string key and the actual immutable shape decide the slot.
    /// Symbols never compare equal and cannot be retained in shape metadata.
    pub(super) fn emit_compact_slot_probe(
        &mut self,
        shape: &GcLocal<CompactDataShape>,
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
        self.emit_compact_shape_probe_prepared(shape, &name, hash, slot, found, f);
        schema.release_i64_local(hash, f);
        name.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(())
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

impl FunctionBuilder<'_> {
    /// Reads inline slot `0..=3` from an inline-compact `OrdinaryObject` and
    /// unpacks the `PackedEqValue` into `output`.
    pub(crate) fn emit_inline_compact_value_at(
        &self,
        object: &GcLocal<OrdinaryObject>,
        slot: I32Local,
        output: &ValueLocals,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let packed = schema.reserve_eqref_local(f);
        schema.emit_ordinary_inline_slot_read_dynamic(object, slot, &packed, f);
        self.emit_unpack_eqref_fast_into_value(&packed, output, f);
        packed.release(f);
    }

    /// Reads `VALUES[slot]` from `ArrayCompactDataStorage` and unpacks the
    /// `PackedEqValue` into `output`.
    pub(crate) fn emit_array_compact_value_at(
        &self,
        storage: &GcLocal<ArrayCompactDataStorage>,
        slot: I32Local,
        output: &ValueLocals,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let packed = schema.reserve_eqref_local(f);
        let values = schema
            .field(ArrayCompactDataStorageSchema::VALUES)
            .read(storage, schema, f)
            .reference();
        schema
            .array_type::<PackedValueTable>()
            .read_top(values, slot, f)
            .store_eq(&packed, f);
        self.emit_unpack_eqref_fast_into_value(&packed, output, f);
        packed.release(f);
    }

    /// Reads a proved compact slot from `object`, dispatching inline (`0..=4`)
    /// vs out-of-line `ArrayCompactDataStorage` (`>4`).
    pub(crate) fn emit_compact_value_at_object(
        &self,
        object: &GcLocal<OrdinaryObject>,
        slot: I32Local,
        output: &ValueLocals,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        schema
            .field(OrdinaryObjectSchema::INLINE_SHAPE)
            .read(object, schema, f)
            .reference()
            .is_null(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::If(BlockType::Empty));
        self.emit_inline_compact_value_at(object, slot, output, f);
        f.instruction(&Instruction::Else);
        let array = schema.reserve_gc_local(f).initialize(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(object, schema, f)
                .reference()
                .cast_subtype::<ArrayCompactDataStorage>(schema, f),
            f,
        );
        self.emit_array_compact_value_at(&array, slot, output, f);
        array.clear(f);
        f.instruction(&Instruction::End);
    }

    /// Packs `value` and stores it into inline slot `0..=3` on `object`.
    pub(crate) fn emit_inline_compact_store_at(
        &self,
        object: &GcLocal<OrdinaryObject>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let packed = schema.reserve_eqref_local(f);
        self.emit_pack_value_to_eqref(value, &packed, f);
        schema.emit_ordinary_inline_slot_write_dynamic(object, slot, &packed, f);
        packed.release(f);
    }

    /// Packs `value` and stores it into `VALUES[slot]` on `storage`.
    pub(crate) fn emit_array_compact_store_at(
        &self,
        storage: &GcLocal<ArrayCompactDataStorage>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let packed = schema.reserve_eqref_local(f);
        self.emit_pack_value_to_eqref(value, &packed, f);
        let values = schema
            .field(ArrayCompactDataStorageSchema::VALUES)
            .read(storage, schema, f)
            .reference();
        schema.array_type::<PackedValueTable>().write_top(
            values,
            slot,
            GcOperand::eq_reference(&packed),
            f,
        );
        packed.release(f);
    }

    /// Stores `value` into a proved compact slot of `object` directly without
    /// a `CompactDataStore` helper call.
    pub(super) fn emit_compact_store_at_object_direct(
        &self,
        object: &GcLocal<OrdinaryObject>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        schema
            .field(OrdinaryObjectSchema::INLINE_SHAPE)
            .read(object, schema, f)
            .reference()
            .is_null(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::If(BlockType::Empty));
        self.emit_inline_compact_store_at(object, slot, value, f);
        f.instruction(&Instruction::Else);
        let array = schema.reserve_gc_local(f).initialize(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(object, schema, f)
                .reference()
                .cast_subtype::<ArrayCompactDataStorage>(schema, f),
            f,
        );
        self.emit_array_compact_store_at(&array, slot, value, f);
        array.clear(f);
        f.instruction(&Instruction::End);
    }

    /// Calls the shared `CompactDataStore` helper to store `value` at `slot`
    /// on a compact `OrdinaryObject` (either inline or `ArrayCompactDataStorage`).
    pub(crate) fn emit_compact_value_store(
        &self,
        object: &GcLocal<OrdinaryObject>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        schema.call_helper(
            crate::runtime_helpers::CompactDataStoreArguments::new(object, slot, value),
            self.runtime_helper_base()?,
            f,
        );
        Ok(())
    }

    pub(crate) fn compile_compact_data_store_helper(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::CompactDataStore);
        let p =
            self.helper_parameters::<crate::runtime_helpers::CompactDataStoreParameters>(&mut f);
        self.emit_compact_store_at_object_direct(&p.object, p.slot, &p.value, &mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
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
        let maybe_shape = schema
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize_null(schema, f);
        schema.emit_ordinary_compact_shape(object, &maybe_shape, f);
        let base = schema
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize_null(schema, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let other_storage = self.open_frame(ControlFrameKind::Block, f);
        let shape = schema.reserve_non_null_gc_local(f).initialize(
            maybe_shape.non_null_or_branch(self.local_branch_label(other_storage), f),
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
        schema.emit_hinted_compact_shape_index_or_branch(
            &shape,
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
        self.emit_compact_slot_probe(&shape, key, slot, found, f)?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        found.load(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_compact_value_at_object(object, slot, output, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        schema.release_i32_local(slot, f);
        shape.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        base.replace(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(object, schema, f)
                .reference(),
            f,
        );
        base.try_if_subtype::<IntrinsicPropertyStorage>(schema, f, |intrinsic_ref, f| {
            let intrinsic = schema.reserve_gc_local(f).initialize(intrinsic_ref, f);
            self.emit_intrinsic_own_data_value(&intrinsic, key, output, found, f)?;
            intrinsic.clear(f);
            self.emit_branch_to_target(done, f);
            Ok(())
        })?;
        base.try_if_subtype::<GlobalBuiltinBacking>(schema, f, |backing_ref, f| {
            let backing = schema.reserve_gc_local(f).initialize(backing_ref, f);
            self.emit_global_builtin_own_data_value(&backing, key, output, found, f)?;
            backing.clear(f);
            self.emit_branch_to_target(done, f);
            Ok(())
        })?;
        base.if_subtype::<InlineSymbolPropertyStorage>(schema, f, |symbols_ref, f| {
            let symbols = schema.reserve_gc_local(f).initialize(symbols_ref, f);
            let sym_done = self.open_frame(ControlFrameKind::Block, f);
            let sym_found = self.open_frame(ControlFrameKind::Block, f);
            self.emit_inline_symbol_probe(&symbols, key.value(), output, sym_found, f);
            self.emit_branch_to_target(sym_done, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            found.set_constant(1, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            symbols.clear(f);
            self.emit_branch_to_target(done, f);
        });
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
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        base.clear(f);
        maybe_shape.clear(f);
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
        let maybe_shape = schema
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize_null(schema, f);
        schema.emit_ordinary_compact_shape(object, &maybe_shape, f);
        let base = schema
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize_null(schema, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        maybe_shape.load(schema, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let shape = schema
            .reserve_gc_local(f)
            .initialize(maybe_shape.load(schema, f).require_non_null(f), f);
        let slot = schema.reserve_i32_local(f);
        self.emit_compact_slot_probe(&shape, key, slot, found, f)?;
        found.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let attributes = self.emit_compact_data_attributes(&shape, f);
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
        shape.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        base.replace(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(object, schema, f)
                .reference(),
            f,
        );
        base.try_if_subtype::<IntrinsicPropertyStorage>(schema, f, |intrinsic_ref, f| {
            let intrinsic = schema.reserve_gc_local(f).initialize(intrinsic_ref, f);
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
            self.emit_branch_to_target(done, f);
            Ok(())
        })?;
        base.try_if_subtype::<GlobalBuiltinBacking>(schema, f, |backing_ref, f| {
            let backing = schema.reserve_gc_local(f).initialize(backing_ref, f);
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
            self.emit_branch_to_target(done, f);
            Ok(())
        })?;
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
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        base.clear(f);
        maybe_shape.clear(f);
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
        receiver.try_if_sealed_reference::<OrdinaryObject>(schema, f, |object_ref, f| {
            let object = schema.reserve_gc_local(f).initialize(object_ref, f);
            let maybe_shape = schema
                .reserve_gc_local::<CompactDataShape, Nullable>(f)
                .initialize_null(schema, f);
            schema.emit_ordinary_compact_shape(&object, &maybe_shape, f);
            maybe_shape.load(schema, f).is_null(f);
            f.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, f);
            let shape = schema
                .reserve_gc_local(f)
                .initialize(maybe_shape.load(schema, f).require_non_null(f), f);
            let slot = schema.reserve_i32_local(f);
            self.emit_compact_slot_probe(&shape, key, slot, found, f)?;
            let attributes = self.emit_compact_data_attributes(&shape, f);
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
            self.emit_compact_value_store(&object, slot, value, f)?;
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            schema.release_i32_local(slot, f);
            attributes.clear(schema, f);
            shape.clear(f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            maybe_shape.clear(f);
            object.clear(f);
            Ok(())
        })?;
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
        self.open_frame(ControlFrameKind::If, f);
        receiver.try_if_sealed_reference::<OrdinaryObject>(schema, f, |object_ref, f| {
            let object = schema.reserve_gc_local(f).initialize(object_ref, f);
            let base = schema
                .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
                .initialize(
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
            Ok(())
        })?;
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
        let maybe_shape = schema
            .reserve_gc_local::<CompactDataShape, Nullable>(&mut f)
            .initialize_null(schema, &mut f);
        schema.emit_ordinary_compact_shape(&p.object, &maybe_shape, &mut f);
        let base = schema
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(&mut f)
            .initialize_null(schema, &mut f);
        let done = self.open_frame(ControlFrameKind::Block, &mut f);
        maybe_shape.load(schema, &mut f).is_null(&mut f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, &mut f);
        let shape = schema.reserve_gc_local(&mut f).initialize(
            maybe_shape.load(schema, &mut f).require_non_null(&mut f),
            &mut f,
        );
        let found = schema.reserve_i32_local(&mut f);
        let slot = schema.reserve_i32_local(&mut f);
        self.emit_compact_slot_probe(&shape, &p.key, slot, found, &mut f)?;
        found.load(&mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        let value = schema.reserve_value_local(&mut f);
        self.emit_compact_value_at_object(&p.object, slot, &value, &mut f);
        let attributes = self.emit_compact_data_attributes(&shape, &mut f);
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
        shape.clear(&mut f);
        self.emit_branch_to_target(done, &mut f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        base.replace(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(&p.object, schema, &mut f)
                .reference(),
            &mut f,
        );
        base.try_if_subtype::<IntrinsicPropertyStorage>(schema, &mut f, |intrinsic_ref, f| {
            let intrinsic = schema.reserve_gc_local(f).initialize(intrinsic_ref, f);
            let descriptor = self.emit_intrinsic_own_descriptor(&intrinsic, &p.key, f)?;
            output.replace(descriptor.load(schema, f), f);
            descriptor.clear(f);
            intrinsic.clear(f);
            self.emit_branch_to_target(done, f);
            Ok(())
        })?;
        base.try_if_subtype::<GlobalBuiltinBacking>(schema, &mut f, |backing_ref, f| {
            let backing = schema.reserve_gc_local(f).initialize(backing_ref, f);
            let descriptor = self.emit_global_builtin_own_descriptor(&backing, &p.key, f)?;
            output.replace(descriptor.load(schema, f), f);
            descriptor.clear(f);
            backing.clear(f);
            self.emit_branch_to_target(done, f);
            Ok(())
        })?;
        let entry = self.emit_ordinary_property_entry(&p.object, &p.key, &mut f)?;
        let descriptor = self.emit_ordinary_entry_descriptor_reference(&entry, &mut f);
        output.replace(descriptor.load(schema, &mut f), &mut f);
        descriptor.clear(&mut f);
        entry.clear(&mut f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        output.load(schema, &mut f);
        output.clear(&mut f);
        base.clear(&mut f);
        maybe_shape.clear(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }
}
