use super::*;
use crate::gc_types::{
    ByteArray, Latin1String, Latin1StringSchema, Utf16String, Utf16StringSchema,
};

/// TrimString admits exactly these three boundary policies.
#[derive(Clone, Copy)]
pub(crate) enum EcmaTrimMode {
    Start,
    End,
    Both,
}

fn emit_latin1_whitespace_i32(byte: I32Local, function: &mut Function) {
    // ECMA-262 WhiteSpace + LineTerminator in 0x00..=0xFF: 0x09..=0x0D, 0x20, 0xA0.
    byte.load(function);
    function.instruction(&Instruction::I32Const(0x20));
    function.instruction(&Instruction::I32Eq);
    byte.load(function);
    function.instruction(&Instruction::I32Const(0x09));
    function.instruction(&Instruction::I32Sub);
    function.instruction(&Instruction::I32Const(4));
    function.instruction(&Instruction::I32LeU);
    function.instruction(&Instruction::I32Or);
    byte.load(function);
    function.instruction(&Instruction::I32Const(0xA0));
    function.instruction(&Instruction::I32Eq);
    function.instruction(&Instruction::I32Or);
}

impl FunctionBuilder<'_> {
    pub(crate) fn emit_gc_string_trim_range(
        &mut self,
        string: &GcLocal<StringValue>,
        start: I64Local,
        end: I64Local,
        function: &mut Function,
    ) {
        self.emit_gc_string_trim_range_mode(string, start, end, EcmaTrimMode::Both, function);
    }

    pub(crate) fn emit_gc_string_trim_range_mode(
        &mut self,
        string: &GcLocal<StringValue>,
        start: I64Local,
        end: I64Local,
        mode: EcmaTrimMode,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let cursor = schema.reserve_i64_local(function);
        let unit = schema.reserve_i64_local(function);
        let offset = schema.reserve_i32_local(function);
        let index = schema.reserve_i32_local(function);
        let byte = schema.reserve_i32_local(function);

        function.instruction(&Instruction::I64Const(0));
        start.store(function);
        self.emit_string_length_i32(string, function);
        function.instruction(&Instruction::I64ExtendI32U);
        end.store(function);

        string.if_subtype_else::<Latin1String, _>(
            schema,
            self,
            function,
            |l_ref, _builder, function| {
                // Latin-1 arm: compact 1-byte whitespace scan over BYTES[OFFSET..OFFSET+LENGTH].
                let l = schema
                    .reserve_gc_local(function)
                    .initialize(l_ref, function);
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
                if !matches!(mode, EcmaTrimMode::End) {
                    function.instruction(&Instruction::Block(BlockType::Empty));
                    function.instruction(&Instruction::Loop(BlockType::Empty));
                    start.load(function);
                    end.load(function);
                    function.instruction(&Instruction::I64GeU);
                    function.instruction(&Instruction::BrIf(1));
                    offset.load(function);
                    start.load(function);
                    function.instruction(&Instruction::I32WrapI64);
                    function.instruction(&Instruction::I32Add);
                    index.store(function);
                    schema
                        .array_type::<ByteArray>()
                        .read(&bytes, index, schema, function)
                        .store(byte, function);
                    emit_latin1_whitespace_i32(byte, function);
                    function.instruction(&Instruction::I32Eqz);
                    function.instruction(&Instruction::BrIf(1));
                    start.load(function);
                    function.instruction(&Instruction::I64Const(1));
                    function.instruction(&Instruction::I64Add);
                    start.store(function);
                    function.instruction(&Instruction::Br(0));
                    function.instruction(&Instruction::End);
                    function.instruction(&Instruction::End);
                }
                if !matches!(mode, EcmaTrimMode::Start) {
                    function.instruction(&Instruction::Block(BlockType::Empty));
                    function.instruction(&Instruction::Loop(BlockType::Empty));
                    start.load(function);
                    end.load(function);
                    function.instruction(&Instruction::I64GeU);
                    function.instruction(&Instruction::BrIf(1));
                    end.load(function);
                    function.instruction(&Instruction::I64Const(1));
                    function.instruction(&Instruction::I64Sub);
                    cursor.store(function);
                    offset.load(function);
                    cursor.load(function);
                    function.instruction(&Instruction::I32WrapI64);
                    function.instruction(&Instruction::I32Add);
                    index.store(function);
                    schema
                        .array_type::<ByteArray>()
                        .read(&bytes, index, schema, function)
                        .store(byte, function);
                    emit_latin1_whitespace_i32(byte, function);
                    function.instruction(&Instruction::I32Eqz);
                    function.instruction(&Instruction::BrIf(1));
                    cursor.load(function);
                    end.store(function);
                    function.instruction(&Instruction::Br(0));
                    function.instruction(&Instruction::End);
                    function.instruction(&Instruction::End);
                }
                bytes.clear(function);
            },
            |builder, function| {
                // UTF-16 arm: full ECMA-262 whitespace check over UNITS[OFFSET..OFFSET+LENGTH].
                let u = schema.reserve_gc_local(function).initialize(
                    string
                        .load(schema, function)
                        .cast_subtype::<Utf16String>(schema, function),
                    function,
                );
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
                if !matches!(mode, EcmaTrimMode::End) {
                    function.instruction(&Instruction::Block(BlockType::Empty));
                    function.instruction(&Instruction::Loop(BlockType::Empty));
                    start.load(function);
                    end.load(function);
                    function.instruction(&Instruction::I64GeU);
                    function.instruction(&Instruction::BrIf(1));
                    offset.load(function);
                    start.load(function);
                    function.instruction(&Instruction::I32WrapI64);
                    function.instruction(&Instruction::I32Add);
                    index.store(function);
                    schema
                        .array_type::<CodeUnitArray>()
                        .read(&units, index, schema, function);
                    function.instruction(&Instruction::I64ExtendI32U);
                    unit.store(function);
                    builder.emit_ecmascript_whitespace_i32(unit, function);
                    function.instruction(&Instruction::I32Eqz);
                    function.instruction(&Instruction::BrIf(1));
                    start.load(function);
                    function.instruction(&Instruction::I64Const(1));
                    function.instruction(&Instruction::I64Add);
                    start.store(function);
                    function.instruction(&Instruction::Br(0));
                    function.instruction(&Instruction::End);
                    function.instruction(&Instruction::End);
                }
                if !matches!(mode, EcmaTrimMode::Start) {
                    function.instruction(&Instruction::Block(BlockType::Empty));
                    function.instruction(&Instruction::Loop(BlockType::Empty));
                    start.load(function);
                    end.load(function);
                    function.instruction(&Instruction::I64GeU);
                    function.instruction(&Instruction::BrIf(1));
                    end.load(function);
                    function.instruction(&Instruction::I64Const(1));
                    function.instruction(&Instruction::I64Sub);
                    cursor.store(function);
                    offset.load(function);
                    cursor.load(function);
                    function.instruction(&Instruction::I32WrapI64);
                    function.instruction(&Instruction::I32Add);
                    index.store(function);
                    schema
                        .array_type::<CodeUnitArray>()
                        .read(&units, index, schema, function);
                    function.instruction(&Instruction::I64ExtendI32U);
                    unit.store(function);
                    builder.emit_ecmascript_whitespace_i32(unit, function);
                    function.instruction(&Instruction::I32Eqz);
                    function.instruction(&Instruction::BrIf(1));
                    cursor.load(function);
                    end.store(function);
                    function.instruction(&Instruction::Br(0));
                    function.instruction(&Instruction::End);
                    function.instruction(&Instruction::End);
                }
                units.clear(function);
            },
        );

        schema.release_i32_local(byte, function);
        schema.release_i32_local(index, function);
        schema.release_i32_local(offset, function);
        schema.release_i64_local(unit, function);
        schema.release_i64_local(cursor, function);
    }
}
