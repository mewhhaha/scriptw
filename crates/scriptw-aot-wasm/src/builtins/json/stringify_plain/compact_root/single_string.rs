//! A single inline string property needs neither a sizing loop nor a slot dispatch.
use super::*;

impl FunctionBuilder<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_json_single_string_root(
        &mut self,
        header: &GcLocal<OrdinaryObject>,
        array_values: &GcLocal<PackedValueTable, Nullable>,
        key_cache: &GcLocal<CompactScalarArray>,
        count: I32Local,
        prefix: I64Local,
        result: &ValueLocals,
        growable: ControlTarget,
        finished: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let other = self.open_frame(ControlFrameKind::Block, f);
        count.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(other, f);
        array_values.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(other, f);
        let slot0 = s.reserve_eqref_local(f);
        s.emit_ordinary_inline_slot_read_const(header, 0, &slot0, f);
        let value = s.reserve_gc_local(f).initialize(
            slot0.sealed_reference_or_branch::<StringValue>(s, self.local_branch_label(other), f),
            f,
        );
        slot0.release(f);
        let fragment = super::super::key_cache::JsonKeyFragment::for_single(prefix, s, f);
        let value_length = s.reserve_i32_local(f);
        self.emit_string_length_i32(&value, f);
        value_length.store(f);
        // The cached key is already bounded. Only the value can be long.
        value_length.load(f);
        f.instruction(&Instruction::I32Const(127));
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(growable, f);
        let offset = s.reserve_i32_local(f);
        fragment.length().load(f);
        value_length.load(f);
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Const(4));
        f.instruction(&Instruction::I32Add);
        offset.store(f);

        super::super::key_cache::JsonKeyFragment::prefix_all_latin1(prefix, f);
        self.emit_string_is_latin1_i32(&value, f);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        {
            let output =
                Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), offset, f);
            offset.set_constant(0, f);
            let cursor = CompactJsonCursor {
                target: CompactJsonTarget::Latin1(&output),
                offset,
            };
            cursor.literal(b"{", s, f);
            super::super::key_output::KeyOutput::ExactLatin1(&output)
                .write(self, key_cache, &fragment, offset, f);
            self.emit_json_write_exact_latin1_string(
                &cursor,
                &output,
                &value,
                value_length,
                growable,
                f,
            );
            cursor.literal(b"}", s, f);
            let text = s.reserve_gc_local(f).initialize(output.publish(s, f), f);
            result.set_reference(&text, s, f);
            text.clear(f);
        }
        f.instruction(&Instruction::Else);
        {
            let output = StringConstruction::allocate(s, s.reserve_gc_local(f), offset, f);
            offset.set_constant(0, f);
            let cursor = CompactJsonCursor {
                target: CompactJsonTarget::Utf16(&output),
                offset,
            };
            cursor.literal(b"{", s, f);
            super::super::key_output::KeyOutput::Exact(&output)
                .write(self, key_cache, &fragment, offset, f);
            self.emit_json_write_exact_utf16_string(
                &cursor,
                &output,
                &value,
                value_length,
                growable,
                f,
            );
            cursor.literal(b"}", s, f);
            let text = s.reserve_gc_local(f).initialize(output.publish(s, f), f);
            result.set_reference(&text, s, f);
            text.clear(f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        value.clear(f);
        fragment.clear(s, f);
        for local in [offset, value_length] {
            s.release_i32_local(local, f);
        }
        self.emit_branch_to_target(finished, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }
}
