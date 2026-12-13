//! Grow only unpublished dual-width (Latin-1-first, lazily UTF-16) storage;
//! never mutate a published StringValue. Appending at each original
//! concatenation point preserves getter/coercion and overflow order without
//! repeatedly copying the complete accumulated prefix.
use super::*;
use crate::gc_types::{
    emit_byte_copy, emit_latin1_widen_range, emit_string_length_i32, ByteArray, CodeUnitArray,
    GcLocal, GcNullability, GcOperand, GcStackReference, I32Local, Latin1String,
    Latin1StringConstruction, Latin1StringSchema, NonNullable, Nullable, RuntimeSchema,
    StringConstruction, StringValue, StringValueSchema, Utf16String, Utf16StringSchema,
};

#[must_use]
pub(super) struct ArrayStringBuffer {
    bytes: GcLocal<ByteArray, Nullable>,
    units: GcLocal<CodeUnitArray, Nullable>,
    length: I32Local,
    capacity: I32Local,
    utf16_only: bool,
    base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
}

impl ArrayStringBuffer {
    pub(super) fn new_with_mode(
        schema: &RuntimeSchema,
        utf16_only: bool,
        base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
        f: &mut Function,
    ) -> Self {
        let length = schema.reserve_i32_local(f);
        let capacity = schema.reserve_i32_local(f);
        length.set_constant(0, f);
        capacity.set_constant(0, f);
        let (bytes, units) = if utf16_only {
            let bytes = schema
                .reserve_gc_local::<ByteArray, Nullable>(f)
                .initialize_null(schema, f);
            let units = schema.reserve_gc_local(f).initialize(
                schema
                    .array_type::<CodeUnitArray>()
                    .filled(GcOperand::i32(0), capacity, f)
                    .nullable(),
                f,
            );
            (bytes, units)
        } else {
            let bytes = schema.reserve_gc_local(f).initialize(
                schema
                    .array_type::<ByteArray>()
                    .filled(GcOperand::i32(0), capacity, f)
                    .nullable(),
                f,
            );
            let units = schema
                .reserve_gc_local::<CodeUnitArray, Nullable>(f)
                .initialize_null(schema, f);
            (bytes, units)
        };
        Self {
            bytes,
            units,
            length,
            capacity,
            utf16_only,
            base,
        }
    }

    /// Leaves 1 when appending `part` would make the result longer than
    /// `MAX_STRING_LENGTH`; the caller throws the RangeError before
    /// appending, ahead of any later observable element read.
    pub(super) fn append_exceeds_limit_i32(
        &self,
        part: &GcLocal<StringValue>,
        schema: &RuntimeSchema,
        f: &mut Function,
    ) {
        self.length.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        emit_string_length_i32(part, schema, f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Add);
        f.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
        f.instruction(&Instruction::I64GtU);
    }

    fn compute_grown_capacity(&self, required: I32Local, grown: I32Local, f: &mut Function) {
        self.capacity.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Mul);
        grown.store(f);
        grown.load(f);
        self.capacity.load(f);
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        // At the final Wasm32 capacity boundary, grow exactly as required.
        required.load(f);
        grown.store(f);
        f.instruction(&Instruction::End);
        grown.load(f);
        f.instruction(&Instruction::I32Const(16));
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        grown.set_constant(16, f);
        f.instruction(&Instruction::End);
        grown.load(f);
        required.load(f);
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        required.load(f);
        grown.store(f);
        f.instruction(&Instruction::End);
        // Never reserve past the longest String a join may produce: the
        // caller checked `required` against it, and a doubled backing above
        // it could exhaust the heap a result within the limit fits.
        grown.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
        f.instruction(&Instruction::I64GtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        f.instruction(&Instruction::I32Const(
            i32::try_from(crate::gc_types::MAX_STRING_LENGTH).expect("the String limit is an i32"),
        ));
        grown.store(f);
        f.instruction(&Instruction::End);
    }

    fn grow_bytes(&self, required: I32Local, schema: &RuntimeSchema, f: &mut Function) {
        required.load(f);
        self.capacity.load(f);
        f.instruction(&Instruction::I32GtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        let grown_cap = schema.reserve_i32_local(f);
        self.compute_grown_capacity(required, grown_cap, f);
        let grown = schema.reserve_gc_local(f).initialize(
            schema
                .array_type::<ByteArray>()
                .filled(GcOperand::i32(0), grown_cap, f),
            f,
        );
        let old = schema
            .reserve_gc_local(f)
            .initialize(self.bytes.load(schema, f).require_non_null(f), f);
        schema
            .array_type::<ByteArray>()
            .copy_prefix_from(&grown, &old, self.length, schema, f);
        old.clear(f);
        self.bytes.replace(grown.load(schema, f).nullable(), f);
        grown.clear(f);
        grown_cap.load(f);
        self.capacity.store(f);
        schema.release_i32_local(grown_cap, f);
        f.instruction(&Instruction::End);
    }

    fn grow_units(&self, required: I32Local, schema: &RuntimeSchema, f: &mut Function) {
        required.load(f);
        self.capacity.load(f);
        f.instruction(&Instruction::I32GtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        let grown_cap = schema.reserve_i32_local(f);
        self.compute_grown_capacity(required, grown_cap, f);
        let grown = schema.reserve_gc_local(f).initialize(
            schema
                .array_type::<CodeUnitArray>()
                .filled(GcOperand::i32(0), grown_cap, f),
            f,
        );
        let old = schema
            .reserve_gc_local(f)
            .initialize(self.units.load(schema, f).require_non_null(f), f);
        crate::gc_types::emit_code_unit_copy_unpublished(
            &grown,
            None,
            &old,
            None,
            self.length,
            schema,
            f,
        );
        old.clear(f);
        self.units.replace(grown.load(schema, f).nullable(), f);
        grown.clear(f);
        grown_cap.load(f);
        self.capacity.store(f);
        schema.release_i32_local(grown_cap, f);
        f.instruction(&Instruction::End);
    }

    pub(super) fn append(
        &self,
        part: &GcLocal<StringValue>,
        schema: &RuntimeSchema,
        f: &mut Function,
    ) {
        let part_length = schema.reserve_i32_local(f);
        let required = schema.reserve_i32_local(f);
        schema
            .field(StringValueSchema::LENGTH)
            .read(part, schema, f)
            .store(part_length, f);
        self.length.load(f);
        part_length.load(f);
        f.instruction(&Instruction::I32Add);
        required.store(f);
        required.load(f);
        self.length.load(f);
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        // Unreachable: callers check `append_exceeds_limit_i32` first.
        f.instruction(&Instruction::Unreachable);
        f.instruction(&Instruction::End);

        part_length.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        if self.utf16_only {
            self.grow_units(required, schema, f);
            let src_units = schema.reserve_gc_local(f).initialize(
                crate::gc_types::emit_ensure_string_code_units(part, self.base, schema, f),
                f,
            );
            let dst_units = schema
                .reserve_gc_local(f)
                .initialize(self.units.load(schema, f).require_non_null(f), f);
            crate::gc_types::emit_code_unit_copy_unpublished(
                &dst_units,
                Some(self.length),
                &src_units,
                None,
                part_length,
                schema,
                f,
            );
            dst_units.clear(f);
            src_units.clear(f);
            required.load(f);
            self.length.store(f);
            f.instruction(&Instruction::End);
            schema.release_i32_local(required, f);
            schema.release_i32_local(part_length, f);
            return;
        }
        let src_offset = schema.reserve_i32_local(f);
        part.if_subtype_else::<Latin1String, _>(
            schema,
            &mut (),
            f,
            |latin1_ref, _, f| {
                // Latin-1 part arm: stay Latin-1 when buffer is Latin-1, else widen-append.
                let l = schema.reserve_gc_local(f).initialize(latin1_ref, f);
                let src_bytes = schema.reserve_gc_local(f).initialize(
                    schema
                        .field(Latin1StringSchema::BYTES)
                        .read(&l, schema, f)
                        .reference(),
                    f,
                );
                schema
                    .field(Latin1StringSchema::OFFSET)
                    .read(&l, schema, f)
                    .store(src_offset, f);
                l.clear(f);
                self.bytes.load(schema, f).is_null(f);
                f.unlikely(&Instruction::If(BlockType::Empty));
                self.grow_units(required, schema, f);
                let dst_units = schema
                    .reserve_gc_local(f)
                    .initialize(self.units.load(schema, f).require_non_null(f), f);
                emit_latin1_widen_range(
                    &dst_units,
                    self.length,
                    &src_bytes,
                    src_offset,
                    part_length,
                    None,
                    schema,
                    f,
                );
                dst_units.clear(f);
                f.instruction(&Instruction::Else);
                self.grow_bytes(required, schema, f);
                let dst_bytes = schema
                    .reserve_gc_local(f)
                    .initialize(self.bytes.load(schema, f).require_non_null(f), f);
                emit_byte_copy(
                    &dst_bytes,
                    Some(self.length),
                    &src_bytes,
                    Some(src_offset),
                    part_length,
                    8,
                    schema,
                    f,
                );
                dst_bytes.clear(f);
                f.instruction(&Instruction::End);
                src_bytes.clear(f);
            },
            |_, f| {
                // UTF-16 part arm: widen buffer if still Latin-1 (combining grow), else grow units.
                let u = schema
                    .reserve_gc_local(f)
                    .initialize(part.cast_subtype::<Utf16String>(schema, f), f);
                let src_units = schema.reserve_gc_local(f).initialize(
                    schema
                        .field(Utf16StringSchema::UNITS)
                        .read(&u, schema, f)
                        .reference(),
                    f,
                );
                schema
                    .field(Utf16StringSchema::OFFSET)
                    .read(&u, schema, f)
                    .store(src_offset, f);
                u.clear(f);
                self.bytes.load(schema, f).is_null(f);
                f.instruction(&Instruction::If(BlockType::Empty));
                self.grow_units(required, schema, f);
                f.instruction(&Instruction::Else);
                let new_cap = schema.reserve_i32_local(f);
                self.capacity.load(f);
                new_cap.store(f);
                required.load(f);
                self.capacity.load(f);
                f.instruction(&Instruction::I32GtU);
                f.instruction(&Instruction::If(BlockType::Empty));
                self.compute_grown_capacity(required, new_cap, f);
                f.instruction(&Instruction::End);
                let new_units = schema.reserve_gc_local(f).initialize(
                    schema
                        .array_type::<CodeUnitArray>()
                        .filled(GcOperand::i32(0), new_cap, f),
                    f,
                );
                let old_bytes = schema
                    .reserve_gc_local(f)
                    .initialize(self.bytes.load(schema, f).require_non_null(f), f);
                let zero = schema.reserve_i32_local(f);
                zero.set_constant(0, f);
                emit_latin1_widen_range(
                    &new_units,
                    zero,
                    &old_bytes,
                    zero,
                    self.length,
                    None,
                    schema,
                    f,
                );
                schema.release_i32_local(zero, f);
                old_bytes.clear(f);
                self.bytes.set_null(schema, f);
                self.units.replace(new_units.load(schema, f).nullable(), f);
                new_units.clear(f);
                new_cap.load(f);
                self.capacity.store(f);
                schema.release_i32_local(new_cap, f);
                f.instruction(&Instruction::End);
                let dst_units = schema
                    .reserve_gc_local(f)
                    .initialize(self.units.load(schema, f).require_non_null(f), f);
                crate::gc_types::emit_code_unit_copy_unpublished(
                    &dst_units,
                    Some(self.length),
                    &src_units,
                    Some(src_offset),
                    part_length,
                    schema,
                    f,
                );
                dst_units.clear(f);
                src_units.clear(f);
            },
        );

        required.load(f);
        self.length.store(f);
        schema.release_i32_local(src_offset, f);
        f.instruction(&Instruction::End);
        schema.release_i32_local(required, f);
        schema.release_i32_local(part_length, f);
    }

    pub(super) fn finish(self, schema: &RuntimeSchema, f: &mut Function) -> GcLocal<StringValue> {
        let out = schema
            .reserve_gc_local::<StringValue, Nullable>(f)
            .initialize_null(schema, f);
        let zero = schema.reserve_i32_local(f);
        zero.set_constant(0, f);
        if !self.utf16_only {
            self.bytes.load(schema, f).is_null(f);
            f.unlikely(&Instruction::If(BlockType::Empty));
        }
        {
            let src_units = schema
                .reserve_gc_local(f)
                .initialize(self.units.load(schema, f).require_non_null(f), f);
            self.capacity.load(f);
            self.length.load(f);
            f.instruction(&Instruction::I32Eq);
            f.instruction(&Instruction::If(BlockType::Empty));
            out.replace(
                schema
                    .struct_type::<Utf16String>()
                    .publish_units(
                        GcOperand::i64(0),
                        GcOperand::i32_local(self.length),
                        GcOperand::i32(-1),
                        GcOperand::reference(&src_units, schema),
                        GcOperand::i32(0),
                        f,
                    )
                    .nullable(),
                f,
            );
            f.instruction(&Instruction::Else);
            let exact =
                StringConstruction::allocate(schema, schema.reserve_gc_local(f), self.length, f);
            exact.copy_units_from(zero, &src_units, self.length, schema, f);
            out.replace(exact.publish(schema, f).nullable(), f);
            f.instruction(&Instruction::End);
            src_units.clear(f);
        }
        if !self.utf16_only {
            f.instruction(&Instruction::Else);
            {
                let src_bytes = schema
                    .reserve_gc_local(f)
                    .initialize(self.bytes.load(schema, f).require_non_null(f), f);
                self.capacity.load(f);
                self.length.load(f);
                f.instruction(&Instruction::I32Eq);
                f.instruction(&Instruction::If(BlockType::Empty));
                out.replace(
                    schema
                        .struct_type::<Latin1String>()
                        .publish_bytes(
                            GcOperand::i64(0),
                            GcOperand::i32_local(self.length),
                            GcOperand::i32(-1),
                            GcOperand::reference(&src_bytes, schema),
                            GcOperand::i32(0),
                            f,
                        )
                        .nullable(),
                    f,
                );
                f.instruction(&Instruction::Else);
                let exact = Latin1StringConstruction::allocate(
                    schema,
                    schema.reserve_gc_local(f),
                    self.length,
                    f,
                );
                exact.copy_bytes_from(zero, &src_bytes, self.length, schema, f);
                out.replace(exact.publish(schema, f).nullable(), f);
                f.instruction(&Instruction::End);
                src_bytes.clear(f);
            }
            f.instruction(&Instruction::End);
        }
        let result = schema
            .reserve_gc_local::<StringValue, NonNullable>(f)
            .initialize(out.load(schema, f).require_non_null(f), f);
        out.clear(f);
        schema.release_i32_local(zero, f);
        schema.release_i32_local(self.capacity, f);
        schema.release_i32_local(self.length, f);
        self.units.clear(f);
        self.bytes.clear(f);
        result
    }
}
