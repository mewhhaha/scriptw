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

    /// The inline storage is built holding both values, as the two compact
    /// stores into a fresh two-key storage would leave it: slot 0 `value`,
    /// slot 1 the Boolean `done`, each a complete scalar/tag/reference tuple.
    pub(crate) fn emit_alloc_iterator_result_object(
        &mut self,
        prototype: &ValueLocals,
        value: &ValueLocals,
        done: I32Local,
        f: &mut Function,
    ) -> Result<GcLocal<OrdinaryObject>, EmitError> {
        let schema = self.runtime_schema();
        let shape = self.emit_iterator_result_shape(f)?;
        let tags = schema.reserve_i32_local(f);
        let undefined = WasmRuntimeValueTag::Undefined as i32;
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(255));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Const(
            ((WasmRuntimeValueTag::Boolean as i32) << 8) | (undefined << 16) | (undefined << 24),
        ));
        f.instruction(&Instruction::I32Or);
        tags.store(f);
        let boolean = schema.reserve_value_local(f);
        boolean.set_boolean(done, f);
        let inline = schema.reserve_gc_local(f).initialize(
            schema.struct_type::<InlineCompactDataStorage>().construct(
                (
                    GcOperand::reference(&shape, schema),
                    GcOperand::i32_local(tags),
                    GcOperand::i64_local(value.scalar()),
                    GcOperand::i64_local(boolean.scalar()),
                    GcOperand::i64(0),
                    GcOperand::i64(0),
                    GcOperand::eq_reference(value.reference()),
                    GcOperand::eq_reference(boolean.reference()),
                    GcOperand::null_eq(),
                    GcOperand::null_eq(),
                ),
                f,
            ),
            f,
        );
        let base = schema
            .reserve_gc_local::<ObjectPropertyStorage, NonNullable>(f)
            .initialize(
                inline
                    .load(schema, f)
                    .upcast::<CompactDataStorage>()
                    .upcast(),
                f,
            );
        let immutable = schema.reserve_i32_local(f);
        immutable.set_constant(0, f);
        let object = schema.reserve_gc_local(f).initialize(
            self.emit_alloc_object_header_with_storage(prototype, immutable, &base, f),
            f,
        );
        schema.release_i32_local(immutable, f);
        base.clear(f);
        inline.clear(f);
        boolean.clear(f);
        schema.release_i32_local(tags, f);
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

    fn emit_descriptor_flag_scalar(
        flag: crate::objects::DescriptorFlag,
        destination: I64Local,
        f: &mut Function,
    ) {
        match flag {
            crate::objects::DescriptorFlag::Known(value) => {
                f.instruction(&Instruction::I64Const(i64::from(value)));
                destination.store(f);
            }
            crate::objects::DescriptorFlag::BooleanPayload(local) => {
                local.load(f);
                f.instruction(&Instruction::I32Eqz);
                f.instruction(&Instruction::I32Eqz);
                f.instruction(&Instruction::I64ExtendI32U);
                destination.store(f);
            }
        }
    }

    fn emit_alloc_object_header_for_optional_prototype(
        &self,
        prototype: Option<&ValueLocals>,
        storage: &GcLocal<ObjectPropertyStorage>,
        f: &mut Function,
    ) -> GcLocal<OrdinaryObject> {
        let schema = self.runtime_schema();
        match prototype {
            Some(prototype) => {
                let immutable = schema.reserve_i32_local(f);
                immutable.set_constant(0, f);
                let object = schema.reserve_gc_local(f).initialize(
                    self.emit_alloc_object_header_with_storage(prototype, immutable, storage, f),
                    f,
                );
                schema.release_i32_local(immutable, f);
                object
            }
            None => {
                let null_prototype = schema
                    .reserve_gc_local::<JavaScriptObject, Nullable>(f)
                    .initialize_null(schema, f);
                let object = schema.reserve_gc_local(f).initialize(
                    self.emit_alloc_object_header_with_prototype_reference(
                        &null_prototype,
                        GcOperand::boolean(false),
                        storage,
                        f,
                    ),
                    f,
                );
                null_prototype.clear(f);
                object
            }
        }
    }

    /// Two-allocation complete data descriptor `{ value, writable, enumerable, configurable }`
    /// using the shared `data_descriptor_shape` and `InlineCompactDataStorage`.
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
        let tags = schema.reserve_i32_local(f);
        let boolean_tag = WasmRuntimeValueTag::Boolean as i32;
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(255));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Const(
            (boolean_tag << 8) | (boolean_tag << 16) | (boolean_tag << 24),
        ));
        f.instruction(&Instruction::I32Or);
        tags.store(f);
        let writable_scalar = schema.reserve_i64_local(f);
        let enumerable_scalar = schema.reserve_i64_local(f);
        let configurable_scalar = schema.reserve_i64_local(f);
        Self::emit_descriptor_flag_scalar(writable, writable_scalar, f);
        Self::emit_descriptor_flag_scalar(enumerable, enumerable_scalar, f);
        Self::emit_descriptor_flag_scalar(configurable, configurable_scalar, f);
        let inline = schema.reserve_gc_local(f).initialize(
            schema.struct_type::<InlineCompactDataStorage>().construct(
                (
                    GcOperand::reference(&shape, schema),
                    GcOperand::i32_local(tags),
                    GcOperand::i64_local(value.scalar()),
                    GcOperand::i64_local(writable_scalar),
                    GcOperand::i64_local(enumerable_scalar),
                    GcOperand::i64_local(configurable_scalar),
                    GcOperand::eq_reference(value.reference()),
                    GcOperand::null_eq(),
                    GcOperand::null_eq(),
                    GcOperand::null_eq(),
                ),
                f,
            ),
            f,
        );
        let base = schema
            .reserve_gc_local::<ObjectPropertyStorage, NonNullable>(f)
            .initialize(
                inline
                    .load(schema, f)
                    .upcast::<CompactDataStorage>()
                    .upcast(),
                f,
            );
        let object = self.emit_alloc_object_header_for_optional_prototype(prototype, &base, f);
        base.clear(f);
        inline.clear(f);
        schema.release_i64_local(configurable_scalar, f);
        schema.release_i64_local(enumerable_scalar, f);
        schema.release_i64_local(writable_scalar, f);
        schema.release_i32_local(tags, f);
        shape.clear(f);
        let result = object.load(schema, f);
        object.clear(f);
        Ok(result)
    }

    /// Two-allocation complete accessor descriptor `{ get, set, enumerable, configurable }`
    /// using the shared `accessor_descriptor_shape` and `InlineCompactDataStorage`.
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
        let tags = schema.reserve_i32_local(f);
        let boolean_tag = WasmRuntimeValueTag::Boolean as i32;
        get.tag().load(f);
        f.instruction(&Instruction::I32Const(255));
        f.instruction(&Instruction::I32And);
        set.tag().load(f);
        f.instruction(&Instruction::I32Const(255));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Const(8));
        f.instruction(&Instruction::I32Shl);
        f.instruction(&Instruction::I32Or);
        f.instruction(&Instruction::I32Const(
            (boolean_tag << 16) | (boolean_tag << 24),
        ));
        f.instruction(&Instruction::I32Or);
        tags.store(f);
        let enumerable_scalar = schema.reserve_i64_local(f);
        let configurable_scalar = schema.reserve_i64_local(f);
        Self::emit_descriptor_flag_scalar(enumerable, enumerable_scalar, f);
        Self::emit_descriptor_flag_scalar(configurable, configurable_scalar, f);
        let inline = schema.reserve_gc_local(f).initialize(
            schema.struct_type::<InlineCompactDataStorage>().construct(
                (
                    GcOperand::reference(&shape, schema),
                    GcOperand::i32_local(tags),
                    GcOperand::i64_local(get.scalar()),
                    GcOperand::i64_local(set.scalar()),
                    GcOperand::i64_local(enumerable_scalar),
                    GcOperand::i64_local(configurable_scalar),
                    GcOperand::eq_reference(get.reference()),
                    GcOperand::eq_reference(set.reference()),
                    GcOperand::null_eq(),
                    GcOperand::null_eq(),
                ),
                f,
            ),
            f,
        );
        let base = schema
            .reserve_gc_local::<ObjectPropertyStorage, NonNullable>(f)
            .initialize(
                inline
                    .load(schema, f)
                    .upcast::<CompactDataStorage>()
                    .upcast(),
                f,
            );
        let object = self.emit_alloc_object_header_for_optional_prototype(prototype, &base, f);
        base.clear(f);
        inline.clear(f);
        schema.release_i64_local(configurable_scalar, f);
        schema.release_i64_local(enumerable_scalar, f);
        schema.release_i32_local(tags, f);
        shape.clear(f);
        let result = object.load(schema, f);
        object.clear(f);
        Ok(result)
    }

    /// Direct own-data-descriptor probe for sealed `OrdinaryObject`s backed by
    /// `CompactDataStorage` (`InlineCompactDataStorage` or `ArrayCompactDataStorage`)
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
        let properties = schema.reserve_gc_local(f).initialize(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(&object, schema, f)
                .reference(),
            f,
        );
        let compact = schema.reserve_non_null_gc_local(f).initialize(
            schema.emit_compact_storage_or_branch(
                &properties,
                self.local_branch_label(fallback),
                f,
            ),
            f,
        );
        let name = schema
            .reserve_gc_local(f)
            .initialize(key_value.cast_reference::<StringValue>(schema, f), f);
        let hash = schema.reserve_i64_local(f);
        self.emit_string_key_hash(&name, hash, f);
        let shape = schema.reserve_gc_local(f).initialize(
            schema
                .field(CompactDataStorageSchema::SHAPE)
                .read(&compact, schema, f)
                .reference(),
            f,
        );
        let slot = schema.reserve_i32_local(f);
        self.emit_compact_shape_probe_prepared(&shape, &name, hash, slot, found, f);
        found.load(f);
        self.open_frame(ControlFrameKind::If, f);
        schema.emit_compact_recorded_value_at(&compact, slot, value_out, f);
        schema
            .field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&shape, schema, f)
            .store(attributes_out, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        schema.release_i32_local(slot, f);
        shape.clear(f);
        schema.release_i64_local(hash, f);
        name.clear(f);
        compact.clear(f);
        properties.clear(f);
        object.clear(f);
    }
}
