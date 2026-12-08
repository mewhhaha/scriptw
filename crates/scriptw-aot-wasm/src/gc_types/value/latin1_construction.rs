//! Latin-1 string construction, byte copy/widen helpers, and zero-copy slicing.
use super::*;

const INLINE_BYTE_FILL_LIMIT: i32 = 32;
const INLINE_BYTE_COPY_LIMIT: i32 = 8;
const ZERO_COPY_SLICE_SMALL_PARENT_LIMIT: i32 = 64;

/// Leaves a zero-filled `ByteArray` of `length` bytes on the stack.
pub(crate) fn emit_byte_array_new(
    length: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) -> GcStackReference<ByteArray> {
    let array = schema.array_type::<ByteArray>().type_index().raw();
    let output = schema.reference_type::<ByteArray>(GcNullability::NonNullable);
    length.load(function);
    function.instruction(&Instruction::I32Const(INLINE_BYTE_FILL_LIMIT));
    function.instruction(&Instruction::I32LeU);
    function.instruction(&Instruction::If(BlockType::Result(ValType::Ref(output))));
    // Zero for every length in this arm, without triggering a host memset call.
    length.load(function);
    function.instruction(&Instruction::I32Const(6));
    function.instruction(&Instruction::I32ShrU);
    length.load(function);
    function.instruction(&Instruction::ArrayNew(array));
    function.instruction(&Instruction::Else);
    function.instruction(&Instruction::I32Const(0));
    length.load(function);
    function.instruction(&Instruction::ArrayNew(array));
    function.instruction(&Instruction::End);
    GcStackReference::new()
}

/// Writes one UTF-16 unit into a private unpublished `CodeUnitArray` buffer.
pub(crate) fn emit_code_unit_write_unpublished(
    destination: &GcLocal<CodeUnitArray>,
    index: I32Local,
    unit: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    destination.load(schema, function);
    index.load(function);
    unit.load(function);
    schema.array_type::<CodeUnitArray>().emit_set(function);
}

/// Copies a slice into a private unpublished `CodeUnitArray` buffer.
pub(crate) fn emit_code_unit_copy_unpublished(
    destination: &GcLocal<CodeUnitArray>,
    destination_index: Option<I32Local>,
    source: &GcLocal<CodeUnitArray>,
    source_index: Option<I32Local>,
    length: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    super::emit_code_unit_copy(
        destination,
        destination_index,
        source,
        source_index,
        length,
        INLINE_CODE_UNIT_COPY_LIMIT,
        schema,
        function,
    );
}

/// Copies `length` bytes from `source[source_index..]` to `destination[destination_index..]`.
pub(crate) fn emit_byte_copy(
    destination: &GcLocal<ByteArray>,
    destination_index: Option<I32Local>,
    source: &GcLocal<ByteArray>,
    source_index: Option<I32Local>,
    length: I32Local,
    inline_limit: i32,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let array = schema.array_type::<ByteArray>();
    let start = |index: Option<I32Local>, function: &mut Function| match index {
        Some(index) => index.load(function),
        None => {
            function.instruction(&Instruction::I32Const(0));
        }
    };
    length.load(function);
    function.instruction(&Instruction::I32Const(inline_limit));
    function.instruction(&Instruction::I32LeU);
    function.instruction(&Instruction::If(BlockType::Empty));
    let offset = schema.reserve_i32_local(function);
    function.instruction(&Instruction::I32Const(0));
    offset.store(function);
    function.instruction(&Instruction::Block(BlockType::Empty));
    function.instruction(&Instruction::Loop(BlockType::Empty));
    offset.load(function);
    length.load(function);
    function.instruction(&Instruction::I32GeU);
    function.instruction(&Instruction::BrIf(1));
    destination.load(schema, function);
    start(destination_index, function);
    offset.load(function);
    function.instruction(&Instruction::I32Add);
    source.load(schema, function);
    start(source_index, function);
    offset.load(function);
    function.instruction(&Instruction::I32Add);
    array.emit_get(function);
    array.emit_set(function);
    offset.load(function);
    function.instruction(&Instruction::I32Const(1));
    function.instruction(&Instruction::I32Add);
    offset.store(function);
    function.instruction(&Instruction::Br(0));
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
    schema.release_i32_local(offset, function);
    function.instruction(&Instruction::Else);
    destination.load(schema, function);
    start(destination_index, function);
    source.load(schema, function);
    start(source_index, function);
    length.load(function);
    let index = array.type_index().raw();
    function.instruction(&Instruction::ArrayCopy {
        array_type_index_dst: index,
        array_type_index_src: index,
    });
    function.instruction(&Instruction::End);
}

/// Widens `length` bytes from `source[source_start..source_start+length]` into
/// `destination[dst_start..dst_start+length]` (unsigned 0..255 -> u16).
pub(crate) fn emit_latin1_widen_range(
    destination: &GcLocal<CodeUnitArray>,
    dst_start: I32Local,
    source: &GcLocal<ByteArray>,
    source_start: I32Local,
    length: I32Local,
    base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let emit_inline = |function: &mut Function| {
        let byte_array = schema.array_type::<ByteArray>();
        let unit_array = schema.array_type::<CodeUnitArray>();
        let offset = schema.reserve_i32_local(function);
        offset.set_constant(0, function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        offset.load(function);
        length.load(function);
        function.instruction(&Instruction::I32GeU);
        function.instruction(&Instruction::BrIf(1));
        destination.load(schema, function);
        dst_start.load(function);
        offset.load(function);
        function.instruction(&Instruction::I32Add);
        source.load(schema, function);
        source_start.load(function);
        offset.load(function);
        function.instruction(&Instruction::I32Add);
        byte_array.emit_get(function);
        unit_array.emit_set(function);
        offset.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        offset.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        schema.release_i32_local(offset, function);
    };
    if let Some(base) = base {
        // Short spans (< 16 bytes) widen inline without a Wasm call; longer
        // spans delegate to the SIMD-accelerated `Latin1Widen` leaf helper.
        length.load(function);
        function.instruction(&Instruction::I32Const(16));
        function.instruction(&Instruction::I32GeU);
        function.instruction(&Instruction::If(BlockType::Empty));
        let end = schema.reserve_i32_local(function);
        source_start.load(function);
        length.load(function);
        function.instruction(&Instruction::I32Add);
        end.store(function);
        schema.call_helper(
            crate::runtime_helpers::Latin1WidenArguments::new(
                source,
                source_start,
                end,
                destination,
                dst_start,
            ),
            base,
            function,
        );
        schema.release_i32_local(end, function);
        function.instruction(&Instruction::Else);
        emit_inline(function);
        function.instruction(&Instruction::End);
        return;
    }
    emit_inline(function);
}

impl GcStructType<Latin1String> {
    /// Publish a sealed 1-byte Latin-1 `StringValue`.
    pub(crate) fn publish_bytes(
        self,
        raw_hash: GcOperand<'_, I64Value, NonNullable>,
        length: GcOperand<'_, I32Value, NonNullable>,
        entry_hint: GcOperand<'_, I32Value, NonNullable>,
        bytes: GcOperand<'_, GcRef<ByteArray>, NonNullable>,
        offset: GcOperand<'_, I32Value, NonNullable>,
        function: &mut Function,
    ) -> GcStackReference<StringValue> {
        self.construct_raw((raw_hash, length, entry_hint, bytes, offset), function)
            .upcast()
    }
}

impl GcStructType<Utf16String> {
    /// Publish a sealed 2-byte UTF-16 `StringValue`.
    pub(crate) fn publish_units(
        self,
        raw_hash: GcOperand<'_, I64Value, NonNullable>,
        length: GcOperand<'_, I32Value, NonNullable>,
        entry_hint: GcOperand<'_, I32Value, NonNullable>,
        units: GcOperand<'_, GcRef<CodeUnitArray>, NonNullable>,
        offset: GcOperand<'_, I32Value, NonNullable>,
        function: &mut Function,
    ) -> GcStackReference<StringValue> {
        self.construct_raw((raw_hash, length, entry_hint, units, offset), function)
            .upcast()
    }
}

/// Private unpublished 1-byte Latin-1 string builder.
pub(crate) struct Latin1StringConstruction {
    pub(super) bytes: GcLocal<ByteArray>,
}

impl Latin1StringConstruction {
    pub(crate) fn allocate(
        schema: &RuntimeSchema,
        slot: GcLocalSlot<ByteArray>,
        length: I32Local,
        function: &mut Function,
    ) -> Self {
        let _ = emit_byte_array_new(length, schema, function);
        Self {
            bytes: slot.initialize(GcStackReference::new(), function),
        }
    }

    pub(crate) fn from_byte(
        schema: &RuntimeSchema,
        slot: GcLocalSlot<ByteArray>,
        byte: I32Local,
        function: &mut Function,
    ) -> Self {
        Self {
            bytes: slot.initialize(
                schema
                    .array_type::<ByteArray>()
                    .fixed([GcOperand::i32_local(byte)], function),
                function,
            ),
        }
    }

    pub(crate) fn from_byte_pair(
        schema: &RuntimeSchema,
        slot: GcLocalSlot<ByteArray>,
        first: I32Local,
        second: I32Local,
        function: &mut Function,
    ) -> Self {
        Self {
            bytes: slot.initialize(
                schema.array_type::<ByteArray>().fixed(
                    [GcOperand::i32_local(first), GcOperand::i32_local(second)],
                    function,
                ),
                function,
            ),
        }
    }

    pub(crate) fn write(
        &self,
        index: I32Local,
        byte: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        self.bytes.load(schema, function);
        index.load(function);
        byte.load(function);
        schema.array_type::<ByteArray>().emit_set(function);
    }

    pub(crate) fn copy_bytes_from(
        &self,
        destination_index: I32Local,
        source: &GcLocal<ByteArray>,
        length: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        emit_byte_copy(
            &self.bytes,
            Some(destination_index),
            source,
            None,
            length,
            INLINE_BYTE_COPY_LIMIT,
            schema,
            function,
        );
    }

    pub(crate) fn copy_bytes_range_from(
        &self,
        destination_index: I32Local,
        source: &GcLocal<ByteArray>,
        source_index: I32Local,
        length: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        emit_byte_copy(
            &self.bytes,
            Some(destination_index),
            source,
            Some(source_index),
            length,
            INLINE_BYTE_COPY_LIMIT,
            schema,
            function,
        );
    }

    pub(crate) fn copy_concatenated_bytes_from(
        &self,
        destination_index: I32Local,
        source: &GcLocal<ByteArray>,
        source_index: I32Local,
        length: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        emit_byte_copy(
            &self.bytes,
            Some(destination_index),
            source,
            Some(source_index),
            length,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
    }

    pub(crate) fn fill_bytes(
        &self,
        destination_index: impl Into<GcIndex>,
        byte: I32Local,
        length: impl Into<GcIndex>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        self.bytes.load(schema, function);
        destination_index.into().emit(function);
        byte.load(function);
        length.into().emit(function);
        function.instruction(&Instruction::ArrayFill(
            schema.array_type::<ByteArray>().type_index().raw(),
        ));
    }

    /// Fill `extent` bytes starting at `destination_index` with a repeated
    /// slice `source[source_offset..source_offset+pattern_length]`.
    pub(crate) fn copy_repeated_bytes_from(
        &self,
        destination_index: I32Local,
        source: &GcLocal<ByteArray>,
        source_offset: I32Local,
        pattern_length: I32Local,
        extent: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let copied = schema.reserve_i32_local(function);
        let count = schema.reserve_i32_local(function);
        let position = schema.reserve_i32_local(function);
        extent.load(function);
        function.instruction(&Instruction::If(BlockType::Empty));
        pattern_length.load(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::Unreachable);
        function.instruction(&Instruction::End);
        pattern_length.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Empty));
        extent.load(function);
        function.instruction(&Instruction::I32Const(64));
        extent.load(function);
        function.instruction(&Instruction::I32Const(64));
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::Select);
        count.store(function);
        self.bytes.load(schema, function);
        destination_index.load(function);
        source.load(schema, function);
        source_offset.load(function);
        schema.array_type::<ByteArray>().emit_get(function);
        count.load(function);
        function.instruction(&Instruction::ArrayFill(
            schema.array_type::<ByteArray>().type_index().raw(),
        ));
        function.instruction(&Instruction::Else);
        extent.load(function);
        pattern_length.load(function);
        extent.load(function);
        pattern_length.load(function);
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::Select);
        count.store(function);
        self.copy_bytes_range_from(destination_index, source, source_offset, count, schema, function);
        function.instruction(&Instruction::End);
        count.load(function);
        copied.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        copied.load(function);
        extent.load(function);
        function.instruction(&Instruction::I32GeU);
        function.instruction(&Instruction::BrIf(1));
        extent.load(function);
        copied.load(function);
        function.instruction(&Instruction::I32Sub);
        count.store(function);
        count.load(function);
        copied.load(function);
        count.load(function);
        copied.load(function);
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::Select);
        count.store(function);
        destination_index.load(function);
        copied.load(function);
        function.instruction(&Instruction::I32Add);
        position.store(function);
        self.bytes.load(schema, function);
        position.load(function);
        self.bytes.load(schema, function);
        destination_index.load(function);
        count.load(function);
        let array = schema.array_type::<ByteArray>().type_index().raw();
        function.instruction(&Instruction::ArrayCopy {
            array_type_index_dst: array,
            array_type_index_src: array,
        });
        copied.load(function);
        count.load(function);
        function.instruction(&Instruction::I32Add);
        copied.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        schema.release_i32_local(position, function);
        schema.release_i32_local(count, function);
        schema.release_i32_local(copied, function);
    }

    pub(crate) fn grow(
        &self,
        capacity: I32Local,
        used_length: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let grown = schema.reserve_gc_local(function).initialize(
            schema
                .array_type::<ByteArray>()
                .filled(GcOperand::i32(0), capacity, function),
            function,
        );
        grown.load(schema, function);
        function.instruction(&Instruction::I32Const(0));
        self.bytes.load(schema, function);
        function.instruction(&Instruction::I32Const(0));
        used_length.load(function);
        let index = schema.array_type::<ByteArray>().type_index().raw();
        function.instruction(&Instruction::ArrayCopy {
            array_type_index_dst: index,
            array_type_index_src: index,
        });
        self.bytes.replace(grown.load(schema, function), function);
        grown.clear(function);
    }

    pub(crate) fn publish_prefix(
        self,
        length: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcStackReference<StringValue> {
        let backing_len = schema.reserve_i32_local(function);
        schema
            .array_type::<ByteArray>()
            .length(&self.bytes, schema, function);
        backing_len.store(function);
        // Reuse the buffer directly when within the zero-copy retention bound
        // (`backing_len <= 64 || (backing_len >> 2) <= length`); only shrink
        // genuinely oversized spare capacity.
        backing_len.load(function);
        function.instruction(&Instruction::I32Const(ZERO_COPY_SLICE_SMALL_PARENT_LIMIT));
        function.instruction(&Instruction::I32GtU);
        backing_len.load(function);
        function.instruction(&Instruction::I32Const(2));
        function.instruction(&Instruction::I32ShrU);
        length.load(function);
        function.instruction(&Instruction::I32GtU);
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::If(BlockType::Empty));
        let exact = Self::allocate(schema, schema.reserve_gc_local(function), length, function);
        let zero = schema.reserve_i32_local(function);
        zero.set_constant(0, function);
        exact.copy_bytes_from(zero, &self.bytes, length, schema, function);
        self.bytes
            .replace(exact.publish_bytes(schema, function), function);
        schema.release_i32_local(zero, function);
        function.instruction(&Instruction::End);
        schema.release_i32_local(backing_len, function);
        let result = schema.struct_type::<Latin1String>().publish_bytes(
            GcOperand::i64(0),
            GcOperand::i32_local(length),
            GcOperand::i32(-1),
            GcOperand::reference(&self.bytes, schema),
            GcOperand::i32(0),
            function,
        );
        self.bytes.clear(function);
        result
    }

    pub(crate) fn publish_bytes(
        self,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcStackReference<ByteArray> {
        let result = self.bytes.load(schema, function);
        self.bytes.clear(function);
        result
    }

    pub(crate) fn publish(
        self,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcStackReference<StringValue> {
        function.instruction(&Instruction::I64Const(0));
        schema
            .array_type::<ByteArray>()
            .length(&self.bytes, schema, function);
        function.instruction(&Instruction::I32Const(-1));
        let _ = self.bytes.load(schema, function);
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::StructNew(
            schema.struct_type::<Latin1String>().type_index().raw(),
        ));
        self.bytes.clear(function);
        GcStackReference::new()
    }
}

/// Emits a 1-unit `StringValue` (`Latin1String` if `unit <= 0xFF`, else `Utf16String`).
pub(crate) fn emit_single_code_unit_string(
    unit: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) -> GcStackReference<StringValue> {
    let string_ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
    unit.load(function);
    function.instruction(&Instruction::I32Const(0xFF));
    function.instruction(&Instruction::I32LeU);
    function.likely(&Instruction::If(BlockType::Result(ValType::Ref(string_ty))));
    let c = Latin1StringConstruction::from_byte(schema, schema.reserve_gc_local(function), unit, function);
    let _ = c.publish(schema, function);
    function.instruction(&Instruction::Else);
    let c = StringConstruction::from_code_unit(schema, schema.reserve_gc_local(function), unit, function);
    let _ = c.publish(schema, function);
    function.instruction(&Instruction::End);
    GcStackReference::new()
}

/// Slices a non-empty strict subrange `start..end` (`0 < end - start < length`)
/// of `string`. Uses a zero-copy `Latin1String`/`Utf16String` slice when
/// `backing_len <= 64 || (backing_len >> 2) <= span`, and copies into an exact
/// backing otherwise so tiny substrings never pin huge parent buffers.
pub(crate) fn emit_non_empty_string_subslice(
    string: &GcLocal<StringValue>,
    start: I32Local,
    span: I32Local,
    schema: &RuntimeSchema,
    function: &mut Function,
) -> GcStackReference<StringValue> {
    let string_ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
    let latin1_ty = schema.reference_type::<Latin1String>(GcNullability::NonNullable);
    let utf16_ty = schema.reference_type::<Utf16String>(GcNullability::NonNullable);
    let backing_len = schema.reserve_i32_local(function);
    let new_offset = schema.reserve_i32_local(function);

    function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(string_ty))));
    function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(latin1_ty))));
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
        .store(new_offset, function);
    u.clear(function);
    new_offset.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Add);
    new_offset.store(function);
    schema
        .array_type::<CodeUnitArray>()
        .length(&units, schema, function);
    backing_len.store(function);
    emit_should_zero_copy_slice_i32(backing_len, span, function);
    function.instruction(&Instruction::If(BlockType::Result(ValType::Ref(string_ty))));
    let _ = schema.struct_type::<Utf16String>().publish_units(
        GcOperand::i64(0),
        GcOperand::i32_local(span),
        GcOperand::i32(-1),
        GcOperand::reference(&units, schema),
        GcOperand::i32_local(new_offset),
        function,
    );
    function.instruction(&Instruction::Else);
    let exact = StringConstruction::allocate(schema, schema.reserve_gc_local(function), span, function);
    let zero = schema.reserve_i32_local(function);
    zero.set_constant(0, function);
    exact.copy_units_range_from(zero, &units, new_offset, span, schema, function);
    schema.release_i32_local(zero, function);
    let _ = exact.publish(schema, function);
    function.instruction(&Instruction::End);
    units.clear(function);
    function.instruction(&Instruction::Br(1));
    function.instruction(&Instruction::End);

    // Latin-1 arm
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
        .store(new_offset, function);
    l.clear(function);
    new_offset.load(function);
    start.load(function);
    function.instruction(&Instruction::I32Add);
    new_offset.store(function);
    schema
        .array_type::<ByteArray>()
        .length(&bytes, schema, function);
    backing_len.store(function);
    emit_should_zero_copy_slice_i32(backing_len, span, function);
    function.instruction(&Instruction::If(BlockType::Result(ValType::Ref(string_ty))));
    let _ = schema.struct_type::<Latin1String>().publish_bytes(
        GcOperand::i64(0),
        GcOperand::i32_local(span),
        GcOperand::i32(-1),
        GcOperand::reference(&bytes, schema),
        GcOperand::i32_local(new_offset),
        function,
    );
    function.instruction(&Instruction::Else);
    let exact =
        Latin1StringConstruction::allocate(schema, schema.reserve_gc_local(function), span, function);
    let zero = schema.reserve_i32_local(function);
    zero.set_constant(0, function);
    exact.copy_bytes_range_from(zero, &bytes, new_offset, span, schema, function);
    schema.release_i32_local(zero, function);
    let _ = exact.publish(schema, function);
    function.instruction(&Instruction::End);
    bytes.clear(function);
    function.instruction(&Instruction::End);

    schema.release_i32_local(new_offset, function);
    schema.release_i32_local(backing_len, function);
    GcStackReference::new()
}

fn emit_should_zero_copy_slice_i32(backing_len: I32Local, span: I32Local, function: &mut Function) {
    backing_len.load(function);
    function.instruction(&Instruction::I32Const(ZERO_COPY_SLICE_SMALL_PARENT_LIMIT));
    function.instruction(&Instruction::I32LeU);
    backing_len.load(function);
    function.instruction(&Instruction::I32Const(2));
    function.instruction(&Instruction::I32ShrU);
    span.load(function);
    function.instruction(&Instruction::I32LeU);
    function.instruction(&Instruction::I32Or);
}
