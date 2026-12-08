//! Convert each argument once, in order, then copy immutable parts once
//! (preserving Latin-1 when every part is Latin-1).
use super::*;
use crate::gc_types::{Latin1String, Latin1StringConstruction, Latin1StringSchema};

impl FunctionBuilder<'_> {
    pub(super) fn emit_batched_string_concat(
        &mut self,
        receiver: &GcLocal<StringValue>,
        arguments: &GcLocal<ValueArray>,
        count: I32Local,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let parts = s.reserve_gc_local(f).initialize(
            s.array_type::<PooledStringTable>()
                .filled(GcOperand::null(s), count, f),
            f,
        );
        let total = s.reserve_i32_local(f);
        let index = s.reserve_i32_local(f);
        let length = s.reserve_i32_local(f);
        let next_length = s.reserve_i32_local(f);
        let all_latin1 = s.reserve_i32_local(f);
        let argument = s.reserve_value_local(f);
        let pending = s.reserve_completion(f);
        self.emit_string_length_i32(receiver, f);
        total.store(f);
        self.emit_string_is_latin1_i32(receiver, f);
        all_latin1.store(f);
        index.set_constant(0, f);
        let converted = self.open_frame(ControlFrameKind::Block, f);
        let convert_next = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        count.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(converted, f);
        self.emit_argument_vector_entry_to_value(arguments, index, &argument, f);
        self.emit_value_to_string_payload(&argument, &pending, f)?;
        self.emit_native_string_abrupt_exit(&pending, output, exit, f);
        let part = s
            .reserve_gc_local(f)
            .initialize(pending.value().cast_reference::<StringValue>(s, f), f);
        self.emit_string_length_i32(&part, f);
        length.store(f);
        all_latin1.load(f);
        self.emit_string_is_latin1_i32(&part, f);
        f.instruction(&Instruction::I32And);
        all_latin1.store(f);
        total.load(f);
        length.load(f);
        f.instruction(&Instruction::I32Add);
        next_length.store(f);
        next_length.load(f);
        total.store(f);
        s.array_type::<PooledStringTable>().write(
            &parts,
            index,
            GcOperand::nullable_reference(&part, s),
            s,
            f,
        );
        part.clear(f);
        // R + nextString past the implementation's maximum String length is
        // a RangeError (`MAX_STRING_LENGTH`), thrown before a later
        // argument's observable ToString runs. Both lengths are at most
        // 2^31 - 1 and the running total at most the limit, so the unsigned
        // sum cannot wrap.
        next_length.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
        f.instruction(&Instruction::I64GtU);
        self.emit_native_string_error_if(
            RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
            NativeErrorKind::RangeError,
            output,
            exit,
            f,
        )?;
        argument.set_undefined(f);
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
        self.emit_branch_to_target(convert_next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // Only the completed conversion loop reaches this exact-size allocation.
        let destination = s.reserve_i32_local(f);
        let src_offset = s.reserve_i32_local(f);
        all_latin1.load(f);
        f.likely(&Instruction::If(BlockType::Empty));
        {
            let construction =
                Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), total, f);
            destination.set_constant(0, f);
            let l = s
                .reserve_gc_local(f)
                .initialize(receiver.load(s, f).cast_subtype::<Latin1String>(s, f), f);
            let bytes = s.reserve_gc_local(f).initialize(
                s.field(Latin1StringSchema::BYTES)
                    .read(&l, s, f)
                    .reference(),
                f,
            );
            s.field(Latin1StringSchema::OFFSET)
                .read(&l, s, f)
                .store(src_offset, f);
            s.field(Latin1StringSchema::LENGTH)
                .read(&l, s, f)
                .store(length, f);
            l.clear(f);
            construction.copy_concatenated_bytes_from(
                destination,
                &bytes,
                src_offset,
                length,
                s,
                f,
            );
            bytes.clear(f);
            length.load(f);
            destination.store(f);
            index.set_constant(0, f);
            f.instruction(&Instruction::Block(BlockType::Empty));
            f.instruction(&Instruction::Loop(BlockType::Empty));
            index.load(f);
            count.load(f);
            f.instruction(&Instruction::I32GeU);
            f.instruction(&Instruction::BrIf(1));
            let l = s.reserve_gc_local(f).initialize(
                s.array_type::<PooledStringTable>()
                    .read(&parts, index, s, f)
                    .reference()
                    .require_non_null(f)
                    .cast_subtype::<Latin1String>(s, f),
                f,
            );
            let bytes = s.reserve_gc_local(f).initialize(
                s.field(Latin1StringSchema::BYTES)
                    .read(&l, s, f)
                    .reference(),
                f,
            );
            s.field(Latin1StringSchema::OFFSET)
                .read(&l, s, f)
                .store(src_offset, f);
            s.field(Latin1StringSchema::LENGTH)
                .read(&l, s, f)
                .store(length, f);
            l.clear(f);
            construction.copy_concatenated_bytes_from(
                destination,
                &bytes,
                src_offset,
                length,
                s,
                f,
            );
            bytes.clear(f);
            destination.load(f);
            length.load(f);
            f.instruction(&Instruction::I32Add);
            destination.store(f);
            index.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            index.store(f);
            f.instruction(&Instruction::Br(0));
            f.instruction(&Instruction::End);
            f.instruction(&Instruction::End);
            let value = s
                .reserve_gc_local(f)
                .initialize(construction.publish(s, f), f);
            self.emit_native_string_normal_reference(&value, output, f);
            value.clear(f);
        }
        f.instruction(&Instruction::Else);
        {
            let construction = StringConstruction::allocate(s, s.reserve_gc_local(f), total, f);
            destination.set_constant(0, f);
            construction.copy_string_from(destination, receiver, self.runtime_helper_base, s, f);
            self.emit_string_length_i32(receiver, f);
            destination.store(f);
            index.set_constant(0, f);
            f.instruction(&Instruction::Block(BlockType::Empty));
            f.instruction(&Instruction::Loop(BlockType::Empty));
            index.load(f);
            count.load(f);
            f.instruction(&Instruction::I32GeU);
            f.instruction(&Instruction::BrIf(1));
            let retained = s.reserve_gc_local(f).initialize(
                s.array_type::<PooledStringTable>()
                    .read(&parts, index, s, f)
                    .reference()
                    .require_non_null(f),
                f,
            );
            construction.copy_string_from(destination, &retained, self.runtime_helper_base, s, f);
            self.emit_string_length_i32(&retained, f);
            length.store(f);
            destination.load(f);
            length.load(f);
            f.instruction(&Instruction::I32Add);
            destination.store(f);
            retained.clear(f);
            index.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            index.store(f);
            f.instruction(&Instruction::Br(0));
            f.instruction(&Instruction::End);
            f.instruction(&Instruction::End);
            let value = s
                .reserve_gc_local(f)
                .initialize(construction.publish(s, f), f);
            self.emit_native_string_normal_reference(&value, output, f);
            value.clear(f);
        }
        f.instruction(&Instruction::End);
        s.release_i32_local(src_offset, f);
        s.release_i32_local(destination, f);
        pending.clear(f);
        argument.clear(f);
        s.release_i32_local(all_latin1, f);
        s.release_i32_local(next_length, f);
        s.release_i32_local(length, f);
        s.release_i32_local(index, f);
        s.release_i32_local(total, f);
        parts.clear(f);
        Ok(())
    }
}
