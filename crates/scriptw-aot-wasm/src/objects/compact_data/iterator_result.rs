//! CreateIteratorResultObject's `{ value, done }`: OrdinaryObjectCreate
//! followed by CreateDataPropertyOrThrow of "value" and then "done", both
//! default W/E/C data properties on a fresh extensible object. That is
//! exactly an inline compact storage over one shape with those two keys in
//! that order, which every result of this runtime shares. The shape retains
//! only its two primitive keys; each result owns its values.
use super::*;

impl FunctionBuilder<'_> {
    fn emit_iterator_result_shape(
        &mut self,
        f: &mut Function,
    ) -> Result<GcLocal<CompactDataShape>, EmitError> {
        let schema = self.runtime_schema();
        let result = schema
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize_null(schema, f);
        schema.load_iterator_result_shape(&result, f);
        result.load(schema, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let mut keys = Vec::with_capacity(2);
        for name in ["value", "done"] {
            let key = schema
                .reserve_gc_local(f)
                .initialize(self.emit_interned_string_reference(name, f)?, f);
            self.emit_prepare_compact_key_hash(&key, f);
            keys.push(key);
        }
        let key_table = schema.reserve_gc_local(f).initialize(
            schema
                .array_type::<CompactShapeKeys>()
                .fixed(keys.iter().map(|key| GcOperand::reference(key, schema)), f),
            f,
        );
        let shape = schema.reserve_gc_local(f).initialize(
            schema.struct_type::<CompactDataShape>().construct(
                (
                    GcOperand::reference(&key_table, schema),
                    GcOperand::descriptor_word(
                        crate::heap::StoredPropertyAttributes::Data {
                            writable: true,
                            enumerable: true,
                            configurable: true,
                        }
                        .descriptor_word(),
                    ),
                    // Neither key is an array index or "toJSON".
                    GcOperand::boolean(true),
                    GcOperand::boolean(true),
                    GcOperand::null(schema),
                    GcOperand::null(schema),
                ),
                f,
            ),
            f,
        );
        schema.publish_iterator_result_shape(&shape, f);
        result.replace(shape.load(schema, f).nullable(), f);
        shape.clear(f);
        key_table.clear(f);
        for key in keys {
            key.clear(f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let shape = schema
            .reserve_gc_local(f)
            .initialize(result.load(schema, f).require_non_null(f), f);
        result.clear(f);
        Ok(shape)
    }

    /// Allocates one 64 B inline-compact `{ value, done }` `OrdinaryObject`:
    /// `SLOT0` holds packed `value`, `SLOT1` holds `packed_true`/`packed_false`.
    pub(crate) fn emit_alloc_iterator_result_object(
        &mut self,
        prototype: &ValueLocals,
        value: &ValueLocals,
        done: I32Local,
        f: &mut Function,
    ) -> Result<GcLocal<OrdinaryObject>, EmitError> {
        let schema = self.runtime_schema();
        let shape = self.emit_iterator_result_shape(f)?;
        let slot0 = schema.reserve_eqref_local(f);
        self.emit_pack_value_to_eqref(value, &slot0, f);
        let slot1 = schema.reserve_eqref_local(f);
        done.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let _ = schema.packed_true(f);
        slot1.store(f);
        f.instruction(&Instruction::Else);
        let _ = schema.packed_false(f);
        slot1.store(f);
        f.instruction(&Instruction::End);
        let object = schema.reserve_gc_local(f).initialize(
            self.emit_alloc_inline_compact_object_with_prototype(
                prototype,
                &shape,
                &[Some(&slot0), Some(&slot1), None, None],
                f,
            ),
            f,
        );
        slot1.release(f);
        slot0.release(f);
        shape.clear(f);
        Ok(object)
    }

    fn emit_cached_descriptor_shape(
        &mut self,
        names: [&str; 4],
        load: fn(&RuntimeSchema, &GcLocal<CompactDataShape, Nullable>, &mut Function),
        publish: fn(&RuntimeSchema, &GcLocal<CompactDataShape>, &mut Function),
        f: &mut Function,
    ) -> Result<GcLocal<CompactDataShape>, EmitError> {
        let schema = self.runtime_schema();
        let result = schema
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize_null(schema, f);
        load(schema, &result, f);
        result.load(schema, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let mut keys = Vec::with_capacity(4);
        for name in names {
            let key = schema
                .reserve_gc_local(f)
                .initialize(self.emit_interned_string_reference(name, f)?, f);
            self.emit_prepare_compact_key_hash(&key, f);
            keys.push(key);
        }
        let key_table = schema.reserve_gc_local(f).initialize(
            schema
                .array_type::<CompactShapeKeys>()
                .fixed(keys.iter().map(|key| GcOperand::reference(key, schema)), f),
            f,
        );
        let shape = schema.reserve_gc_local(f).initialize(
            schema.struct_type::<CompactDataShape>().construct(
                (
                    GcOperand::reference(&key_table, schema),
                    GcOperand::descriptor_word(
                        crate::heap::StoredPropertyAttributes::Data {
                            writable: true,
                            enumerable: true,
                            configurable: true,
                        }
                        .descriptor_word(),
                    ),
                    // None of the descriptor keys is an array index or "toJSON".
                    GcOperand::boolean(true),
                    GcOperand::boolean(true),
                    GcOperand::null(schema),
                    GcOperand::null(schema),
                ),
                f,
            ),
            f,
        );
        publish(schema, &shape, f);
        result.replace(shape.load(schema, f).nullable(), f);
        shape.clear(f);
        key_table.clear(f);
        for key in keys {
            key.clear(f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let shape = schema
            .reserve_gc_local(f)
            .initialize(result.load(schema, f).require_non_null(f), f);
        result.clear(f);
        Ok(shape)
    }

    fn emit_pack_descriptor_flag(
        schema: &RuntimeSchema,
        flag: crate::objects::DescriptorFlag,
        destination: &EqRefLocal,
        f: &mut Function,
    ) {
        match flag {
            crate::objects::DescriptorFlag::Known(true) => {
                let _ = schema.packed_true(f);
                destination.store(f);
            }
            crate::objects::DescriptorFlag::Known(false) => {
                let _ = schema.packed_false(f);
                destination.store(f);
            }
            crate::objects::DescriptorFlag::BooleanPayload(local) => {
                local.load(f);
                f.instruction(&Instruction::If(BlockType::Empty));
                let _ = schema.packed_true(f);
                destination.store(f);
                f.instruction(&Instruction::Else);
                let _ = schema.packed_false(f);
                destination.store(f);
                f.instruction(&Instruction::End);
            }
        }
    }

    fn emit_alloc_inline_compact_object_for_optional_prototype(
        &self,
        prototype: Option<&ValueLocals>,
        shape: &GcLocal<CompactDataShape>,
        slots: &[Option<&EqRefLocal>; 4],
        f: &mut Function,
    ) -> GcStackReference<OrdinaryObject> {
        let schema = self.runtime_schema();
        match prototype {
            Some(prototype) => {
                self.emit_alloc_inline_compact_object_with_prototype(prototype, shape, slots, f)
            }
            None => {
                let null_prototype = schema
                    .reserve_gc_local::<JavaScriptObject, Nullable>(f)
                    .initialize_null(schema, f);
                let object = self.emit_alloc_inline_compact_object_with_prototype_reference(
                    &null_prototype,
                    shape,
                    slots,
                    f,
                );
                null_prototype.clear(f);
                object
            }
        }
    }

    /// One-allocation complete data descriptor `{ value, writable, enumerable, configurable }`
    /// using the shared `data_descriptor_shape` and inline `OrdinaryObject` slots.
    pub(in crate::objects) fn emit_alloc_compact_data_descriptor_object(
        &mut self,
        prototype: Option<&ValueLocals>,
        value: &ValueLocals,
        writable: crate::objects::DescriptorFlag,
        enumerable: crate::objects::DescriptorFlag,
        configurable: crate::objects::DescriptorFlag,
        f: &mut Function,
    ) -> Result<GcStackReference<OrdinaryObject>, EmitError> {
        let schema = self.runtime_schema();
        let shape = self.emit_cached_descriptor_shape(
            ["value", "writable", "enumerable", "configurable"],
            RuntimeSchema::load_data_descriptor_shape,
            RuntimeSchema::publish_data_descriptor_shape,
            f,
        )?;
        let slot0 = schema.reserve_eqref_local(f);
        let slot1 = schema.reserve_eqref_local(f);
        let slot2 = schema.reserve_eqref_local(f);
        let slot3 = schema.reserve_eqref_local(f);
        self.emit_pack_value_to_eqref(value, &slot0, f);
        Self::emit_pack_descriptor_flag(schema, writable, &slot1, f);
        Self::emit_pack_descriptor_flag(schema, enumerable, &slot2, f);
        Self::emit_pack_descriptor_flag(schema, configurable, &slot3, f);
        let result = self.emit_alloc_inline_compact_object_for_optional_prototype(
            prototype,
            &shape,
            &[Some(&slot0), Some(&slot1), Some(&slot2), Some(&slot3)],
            f,
        );
        slot3.release(f);
        slot2.release(f);
        slot1.release(f);
        slot0.release(f);
        shape.clear(f);
        Ok(result)
    }

    /// Packed `EqRefLocal` counterpart of [`Self::emit_alloc_compact_data_descriptor_object`]:
    /// stores an already-packed `value_eq` directly into `SLOT0` with zero unpack/repack.
    pub(crate) fn emit_alloc_compact_data_descriptor_object_packed(
        &mut self,
        prototype: Option<&ValueLocals>,
        value_eq: &EqRefLocal,
        writable: crate::objects::DescriptorFlag,
        enumerable: crate::objects::DescriptorFlag,
        configurable: crate::objects::DescriptorFlag,
        f: &mut Function,
    ) -> Result<GcStackReference<OrdinaryObject>, EmitError> {
        let schema = self.runtime_schema();
        let shape = self.emit_cached_descriptor_shape(
            ["value", "writable", "enumerable", "configurable"],
            RuntimeSchema::load_data_descriptor_shape,
            RuntimeSchema::publish_data_descriptor_shape,
            f,
        )?;
        let slot1 = schema.reserve_eqref_local(f);
        let slot2 = schema.reserve_eqref_local(f);
        let slot3 = schema.reserve_eqref_local(f);
        Self::emit_pack_descriptor_flag(schema, writable, &slot1, f);
        Self::emit_pack_descriptor_flag(schema, enumerable, &slot2, f);
        Self::emit_pack_descriptor_flag(schema, configurable, &slot3, f);
        let result = self.emit_alloc_inline_compact_object_for_optional_prototype(
            prototype,
            &shape,
            &[Some(value_eq), Some(&slot1), Some(&slot2), Some(&slot3)],
            f,
        );
        slot3.release(f);
        slot2.release(f);
        slot1.release(f);
        shape.clear(f);
        Ok(result)
    }

    /// One-allocation complete accessor descriptor `{ get, set, enumerable, configurable }`
    /// using the shared `accessor_descriptor_shape` and inline `OrdinaryObject` slots.
    pub(in crate::objects) fn emit_alloc_compact_accessor_descriptor_object(
        &mut self,
        prototype: Option<&ValueLocals>,
        get: &ValueLocals,
        set: &ValueLocals,
        enumerable: crate::objects::DescriptorFlag,
        configurable: crate::objects::DescriptorFlag,
        f: &mut Function,
    ) -> Result<GcStackReference<OrdinaryObject>, EmitError> {
        let schema = self.runtime_schema();
        let shape = self.emit_cached_descriptor_shape(
            ["get", "set", "enumerable", "configurable"],
            RuntimeSchema::load_accessor_descriptor_shape,
            RuntimeSchema::publish_accessor_descriptor_shape,
            f,
        )?;
        let slot0 = schema.reserve_eqref_local(f);
        let slot1 = schema.reserve_eqref_local(f);
        let slot2 = schema.reserve_eqref_local(f);
        let slot3 = schema.reserve_eqref_local(f);
        self.emit_pack_value_to_eqref(get, &slot0, f);
        self.emit_pack_value_to_eqref(set, &slot1, f);
        Self::emit_pack_descriptor_flag(schema, enumerable, &slot2, f);
        Self::emit_pack_descriptor_flag(schema, configurable, &slot3, f);
        let result = self.emit_alloc_inline_compact_object_for_optional_prototype(
            prototype,
            &shape,
            &[Some(&slot0), Some(&slot1), Some(&slot2), Some(&slot3)],
            f,
        );
        slot3.release(f);
        slot2.release(f);
        slot1.release(f);
        slot0.release(f);
        shape.clear(f);
        Ok(result)
    }

    /// Direct own-data-descriptor probe for sealed `OrdinaryObject`s backed by
    /// compact data storage (inline `0..=4` keys or `ArrayCompactDataStorage`)
    /// when `key_value` is already a `String`. Branches to `fallback` for any
    /// non-string key, exotic/non-ordinary object, or non-compact storage.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn emit_compact_ordinary_own_data_descriptor_or_branch(
        &mut self,
        input: &ValueLocals,
        key_value: &ValueLocals,
        value_out: &ValueLocals,
        attributes_out: I32Local,
        found: I32Local,
        fallback: ControlTarget,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        key_value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(fallback, f);
        let object = schema.reserve_non_null_gc_local(f).initialize(
            input.sealed_reference_or_branch::<OrdinaryObject>(
                schema,
                self.local_branch_label(fallback),
                f,
            ),
            f,
        );
        let maybe_shape = schema
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize_null(schema, f);
        schema.emit_ordinary_compact_shape(&object, &maybe_shape, f);
        let shape = schema.reserve_non_null_gc_local(f).initialize(
            maybe_shape.non_null_or_branch(self.local_branch_label(fallback), f),
            f,
        );
        maybe_shape.clear(f);
        let name = schema
            .reserve_gc_local(f)
            .initialize(key_value.cast_reference::<StringValue>(schema, f), f);
        let hash = schema.reserve_i64_local(f);
        self.emit_string_key_hash(&name, hash, f);
        let slot = schema.reserve_i32_local(f);
        self.emit_compact_shape_probe_prepared(&shape, &name, hash, slot, found, f);
        found.load(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_compact_value_at_object(&object, slot, value_out, f);
        schema
            .field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&shape, schema, f)
            .store(attributes_out, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        schema.release_i32_local(slot, f);
        schema.release_i64_local(hash, f);
        name.clear(f);
        shape.clear(f);
        object.clear(f);
    }
}
