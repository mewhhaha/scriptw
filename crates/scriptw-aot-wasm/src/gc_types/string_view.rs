//! String representation view helpers for sealed `Latin1String` + `Utf16String` <: `StringValue`.
use super::*;
use crate::runtime_helpers::RuntimeHelperFunctionBase;

const FNV1A_OFFSET_BASIS: i64 = -3750763034362895579;
const FNV1A_PRIME: i64 = 1099511628211;

/// Pushes the UTF-16 code-unit length (`i32`) of `string` in a single base load.
pub(crate) fn emit_string_length_i32(
    string: &GcLocal<StringValue>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let _ = schema
        .field(StringValueSchema::LENGTH)
        .read(string, schema, function);
}

/// Consumes a non-null `StringValue` on the stack and pushes its length (`i32`).
pub(crate) fn emit_string_length_top_i32(
    string: GcStackReference<StringValue>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let _ = schema
        .field(StringValueSchema::LENGTH)
        .read_top(string, function);
}

/// Pushes `1` if `string` is a `Latin1String`, `0` if `Utf16String`.
pub(crate) fn emit_string_is_latin1_i32(
    string: &GcLocal<StringValue>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let latin1_ty = schema.reference_type::<Latin1String>(GcNullability::NonNullable);
    let _ = string.load(schema, function);
    function.instruction(&Instruction::RefTestNonNull(latin1_ty.heap_type));
}

/// Body of `RuntimeHelperId::EnsureStringCodeUnits` (also used inline when `base.is_none()`).
/// Leaves a non-null `CodeUnitArray` with exact units `0..length` on the stack.
pub(crate) fn emit_ensure_string_code_units_body(
    string: &GcLocal<StringValue>,
    base: Option<RuntimeHelperFunctionBase>,
    schema: &RuntimeSchema,
    function: &mut Function,
) -> GcStackReference<CodeUnitArray> {
    let string_ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
    let latin1_ty = schema.reference_type::<Latin1String>(GcNullability::NonNullable);
    let utf16_ty = schema.reference_type::<Utf16String>(GcNullability::NonNullable);
    let code_units_ty = schema.reference_type::<CodeUnitArray>(GcNullability::NonNullable);

    let length = schema.reserve_i32_local(function);
    let offset = schema.reserve_i32_local(function);
    schema
        .field(StringValueSchema::LENGTH)
        .read(string, schema, function)
        .store(length, function);

    function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
        code_units_ty,
    ))));
    function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
        latin1_ty,
    ))));
    let _ = string.load(schema, function);
    function.likely(&Instruction::BrOnCast {
        relative_depth: 0,
        from_ref_type: string_ty,
        to_ref_type: latin1_ty,
    });
    // UTF-16 arm: return UNITS directly if unsliced and exact length, else slice-copy.
    function.instruction(&Instruction::RefCastNonNull(utf16_ty.heap_type));
    let u = schema
        .reserve_gc_local::<Utf16String, NonNullable>(function)
        .initialize(GcStackReference::new(), function);
    let units = schema.reserve_gc_local(function).initialize(
        schema
            .field(Utf16StringSchema::UNITS)
            .read(&u, schema, function)
            .reference(),
        function,
    );
    schema
        .field(Utf16StringSchema::OFFSET)
        .read(&u, schema, function)
        .store(offset, function);
    u.clear(function);

    offset.load(function);
    function.instruction(&Instruction::I32Eqz);
    schema
        .array_type::<CodeUnitArray>()
        .length(&units, schema, function);
    length.load(function);
    function.instruction(&Instruction::I32Eq);
    function.instruction(&Instruction::I32And);
    function.likely(&Instruction::If(BlockType::Result(ValType::Ref(
        code_units_ty,
    ))));
    let _ = units.load(schema, function);
    function.instruction(&Instruction::Else);
    let exact =
        StringConstruction::allocate(schema, schema.reserve_gc_local(function), length, function);
    let zero = schema.reserve_i32_local(function);
    zero.set_constant(0, function);
    exact.copy_units_range_from(zero, &units, offset, length, schema, function);
    schema.release_i32_local(zero, function);
    let _ = exact.publish_units(schema, function);
    function.instruction(&Instruction::End);
    units.clear(function);
    function.instruction(&Instruction::Br(1));
    function.instruction(&Instruction::End);

    // Latin-1 arm: allocate CodeUnitArray(length) and SIMD-widen BYTES[OFFSET..OFFSET+LENGTH].
    let l = schema
        .reserve_gc_local::<Latin1String, NonNullable>(function)
        .initialize(GcStackReference::new(), function);
    let bytes = schema.reserve_gc_local(function).initialize(
        schema
            .field(Latin1StringSchema::BYTES)
            .read(&l, schema, function)
            .reference(),
        function,
    );
    schema
        .field(Latin1StringSchema::OFFSET)
        .read(&l, schema, function)
        .store(offset, function);
    l.clear(function);
    let exact =
        StringConstruction::allocate(schema, schema.reserve_gc_local(function), length, function);
    let dst = exact.publish_units(schema, function);
    let dst_local = schema
        .reserve_gc_local::<CodeUnitArray, NonNullable>(function)
        .initialize(dst, function);
    let zero = schema.reserve_i32_local(function);
    zero.set_constant(0, function);
    emit_latin1_widen_range(&dst_local, zero, &bytes, offset, length, base, schema, function);
    schema.release_i32_local(zero, function);
    bytes.clear(function);
    let _ = dst_local.load(schema, function);
    dst_local.clear(function);
    function.instruction(&Instruction::End);

    schema.release_i32_local(offset, function);
    schema.release_i32_local(length, function);
    GcStackReference::new()
}

/// Body of `RuntimeHelperId::StringRawHash`: computes and caches FNV-1a raw hash
/// across `Latin1String` or `Utf16String` (exact UTF-16 unit equivalence) and leaves `i64`.
pub(crate) fn emit_string_raw_hash_body(
    string: &GcLocal<StringValue>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let string_ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
    let latin1_ty = schema.reference_type::<Latin1String>(GcNullability::NonNullable);
    let utf16_ty = schema.reference_type::<Utf16String>(GcNullability::NonNullable);
    let hash = schema.reserve_i64_local(function);
    let index = schema.reserve_i32_local(function);
    let end = schema.reserve_i32_local(function);
    let unit = schema.reserve_i32_local(function);

    function.instruction(&Instruction::I64Const(FNV1A_OFFSET_BASIS));
    hash.store(function);
    schema
        .field(StringValueSchema::LENGTH)
        .read(string, schema, function)
        .store(end, function);

    function.instruction(&Instruction::Block(BlockType::Empty));
    function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
        latin1_ty,
    ))));
    let _ = string.load(schema, function);
    function.likely(&Instruction::BrOnCast {
        relative_depth: 0,
        from_ref_type: string_ty,
        to_ref_type: latin1_ty,
    });
    // UTF-16 loop
    function.instruction(&Instruction::RefCastNonNull(utf16_ty.heap_type));
    let u = schema
        .reserve_gc_local::<Utf16String, NonNullable>(function)
        .initialize(GcStackReference::new(), function);
    let units = schema.reserve_gc_local(function).initialize(
        schema
            .field(Utf16StringSchema::UNITS)
            .read(&u, schema, function)
            .reference(),
        function,
    );
    schema
        .field(Utf16StringSchema::OFFSET)
        .read(&u, schema, function)
        .store(index, function);
    u.clear(function);
    index.load(function);
    end.load(function);
    function.instruction(&Instruction::I32Add);
    end.store(function);
    function.instruction(&Instruction::Block(BlockType::Empty));
    function.instruction(&Instruction::Loop(BlockType::Empty));
    index.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.instruction(&Instruction::BrIf(1));
    schema
        .array_type::<CodeUnitArray>()
        .read(&units, index, schema, function)
        .store(unit, function);
    hash.load(function);
    unit.load(function);
    function.instruction(&Instruction::I64ExtendI32U);
    function.instruction(&Instruction::I64Xor);
    function.instruction(&Instruction::I64Const(FNV1A_PRIME));
    function.instruction(&Instruction::I64Mul);
    hash.store(function);
    index.load(function);
    function.instruction(&Instruction::I32Const(1));
    function.instruction(&Instruction::I32Add);
    index.store(function);
    function.instruction(&Instruction::Br(0));
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
    units.clear(function);
    function.instruction(&Instruction::Br(1));
    function.instruction(&Instruction::End);

    // Latin-1 loop
    let l = schema
        .reserve_gc_local::<Latin1String, NonNullable>(function)
        .initialize(GcStackReference::new(), function);
    let bytes = schema.reserve_gc_local(function).initialize(
        schema
            .field(Latin1StringSchema::BYTES)
            .read(&l, schema, function)
            .reference(),
        function,
    );
    schema
        .field(Latin1StringSchema::OFFSET)
        .read(&l, schema, function)
        .store(index, function);
    l.clear(function);
    index.load(function);
    end.load(function);
    function.instruction(&Instruction::I32Add);
    end.store(function);
    function.instruction(&Instruction::Block(BlockType::Empty));
    function.instruction(&Instruction::Loop(BlockType::Empty));
    index.load(function);
    end.load(function);
    function.instruction(&Instruction::I32GeU);
    function.instruction(&Instruction::BrIf(1));
    schema
        .array_type::<ByteArray>()
        .read(&bytes, index, schema, function)
        .store(unit, function);
    hash.load(function);
    unit.load(function);
    function.instruction(&Instruction::I64ExtendI32U);
    function.instruction(&Instruction::I64Xor);
    function.instruction(&Instruction::I64Const(FNV1A_PRIME));
    function.instruction(&Instruction::I64Mul);
    hash.store(function);
    index.load(function);
    function.instruction(&Instruction::I32Const(1));
    function.instruction(&Instruction::I32Add);
    index.store(function);
    function.instruction(&Instruction::Br(0));
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
    bytes.clear(function);
    function.instruction(&Instruction::End);

    schema
        .field(StringValueSchema::RAW_KEY_HASH)
        .write(string, GcOperand::i64_local(hash), schema, function);
    hash.load(function);
    schema.release_i32_local(unit, function);
    schema.release_i32_local(end, function);
    schema.release_i32_local(index, function);
    schema.release_i64_local(hash, function);
}

/// Returns a non-null `CodeUnitArray` containing the exact UTF-16 code units `0..length`.
pub(crate) fn emit_ensure_string_code_units(
    string: &GcLocal<StringValue>,
    base: Option<RuntimeHelperFunctionBase>,
    schema: &RuntimeSchema,
    function: &mut Function,
) -> GcStackReference<CodeUnitArray> {
    if let Some(base) = base {
        let units = schema
            .call_helper(
                crate::runtime_helpers::EnsureStringCodeUnitsArguments::new(string),
                base,
                function,
            )
            .bind(schema, schema.reserve_gc_local(function), function);
        let result = units.load(schema, function);
        units.clear(function);
        result
    } else {
        emit_ensure_string_code_units_body(string, None, schema, function)
    }
}

/// Consumes a non-null `StringValue` on the stack and returns its `CodeUnitArray`.
pub(crate) fn emit_ensure_string_code_units_top(
    string: GcStackReference<StringValue>,
    base: Option<RuntimeHelperFunctionBase>,
    schema: &RuntimeSchema,
    function: &mut Function,
) -> GcStackReference<CodeUnitArray> {
    let local = schema
        .reserve_gc_local::<StringValue, NonNullable>(function)
        .initialize(string, function);
    let result = emit_ensure_string_code_units(&local, base, schema, function);
    local.clear(function);
    result
}

/// Reads code unit `index` (`0 <= index < length`) of `string` as unsigned `i32`.
pub(crate) fn emit_string_code_unit_at_i32(
    string: &GcLocal<StringValue>,
    index: impl Into<GcIndex>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let idx = index.into();
    let string_ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
    let latin1_ty = schema.reference_type::<Latin1String>(GcNullability::NonNullable);
    let utf16_ty = schema.reference_type::<Utf16String>(GcNullability::NonNullable);
    let emit_added_offset = |offset: I32Local, function: &mut Function| {
        offset.load(function);
        if !matches!(idx, GcIndex::Constant(0)) {
            idx.emit(function);
            function.instruction(&Instruction::I32Add);
        }
    };
    let offset = schema.reserve_i32_local(function);

    function.instruction(&Instruction::Block(BlockType::Result(ValType::I32)));
    function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
        latin1_ty,
    ))));
    let _ = string.load(schema, function);
    function.likely(&Instruction::BrOnCast {
        relative_depth: 0,
        from_ref_type: string_ty,
        to_ref_type: latin1_ty,
    });
    // UTF-16 arm
    function.instruction(&Instruction::RefCastNonNull(utf16_ty.heap_type));
    let u = schema
        .reserve_gc_local::<Utf16String, NonNullable>(function)
        .initialize(GcStackReference::new(), function);
    schema
        .field(Utf16StringSchema::OFFSET)
        .read(&u, schema, function)
        .store(offset, function);
    let _ = schema
        .field(Utf16StringSchema::UNITS)
        .read(&u, schema, function)
        .reference();
    u.clear(function);
    emit_added_offset(offset, function);
    schema.array_type::<CodeUnitArray>().emit_get(function);
    function.instruction(&Instruction::Br(1));
    function.instruction(&Instruction::End);

    // Latin-1 arm
    let l = schema
        .reserve_gc_local::<Latin1String, NonNullable>(function)
        .initialize(GcStackReference::new(), function);
    schema
        .field(Latin1StringSchema::OFFSET)
        .read(&l, schema, function)
        .store(offset, function);
    let _ = schema
        .field(Latin1StringSchema::BYTES)
        .read(&l, schema, function)
        .reference();
    l.clear(function);
    emit_added_offset(offset, function);
    schema.array_type::<ByteArray>().emit_get(function);
    function.instruction(&Instruction::End);

    schema.release_i32_local(offset, function);
}

impl crate::FunctionBuilder<'_> {
    pub(crate) fn emit_string_length_i32(
        &self,
        string: &GcLocal<StringValue>,
        function: &mut Function,
    ) {
        emit_string_length_i32(string, self.runtime_schema(), function);
    }

    pub(crate) fn emit_string_length_top_i32(
        &self,
        string: GcStackReference<StringValue>,
        function: &mut Function,
    ) {
        emit_string_length_top_i32(string, self.runtime_schema(), function);
    }

    pub(crate) fn emit_string_is_latin1_i32(
        &self,
        string: &GcLocal<StringValue>,
        function: &mut Function,
    ) {
        emit_string_is_latin1_i32(string, self.runtime_schema(), function);
    }

    pub(crate) fn emit_string_code_units(
        &self,
        string: &GcLocal<StringValue>,
        function: &mut Function,
    ) -> GcStackReference<CodeUnitArray> {
        emit_ensure_string_code_units(
            string,
            self.runtime_helper_base,
            self.runtime_schema(),
            function,
        )
    }

    pub(crate) fn emit_string_code_units_top(
        &self,
        string: GcStackReference<StringValue>,
        function: &mut Function,
    ) -> GcStackReference<CodeUnitArray> {
        emit_ensure_string_code_units_top(
            string,
            self.runtime_helper_base,
            self.runtime_schema(),
            function,
        )
    }

    pub(crate) fn emit_string_code_unit_at_i32(
        &self,
        string: &GcLocal<StringValue>,
        index: impl Into<GcIndex>,
        function: &mut Function,
    ) {
        emit_string_code_unit_at_i32(string, index, self.runtime_schema(), function);
    }
}
