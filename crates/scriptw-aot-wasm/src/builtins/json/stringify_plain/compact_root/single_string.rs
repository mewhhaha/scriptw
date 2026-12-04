//! A single inline string property needs neither a sizing loop nor a slot dispatch.
use super::*;

impl FunctionBuilder<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_json_single_string_root(
        &mut self,
        storage: &GcLocal<CompactDataStorage>,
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
        let inline = s.reserve_gc_local(f).initialize(
            storage.sealed_subtype_or_branch::<InlineCompactDataStorage>(
                s,
                self.local_branch_label(other),
                f,
            ),
            f,
        );
        s.field(InlineCompactDataStorageSchema::PACKED_TAGS)
            .read(&inline, s, f);
        f.instruction(&Instruction::I32Const(255));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(other, f);
        let member = s.reserve_value_local(f);
        s.field(InlineCompactDataStorageSchema::REFERENCE0)
            .read(&inline, s, f)
            .store_eq(member.reference(), f);
        inline.clear(f);
        let value = member.cast_reference::<StringValue>(s, f);
        let value = s.reserve_gc_local(f).initialize(
            s.field(StringValueSchema::CODE_UNITS)
                .read_top(value, f)
                .reference(),
            f,
        );
        member.clear(f);
        let fragment = super::super::key_cache::JsonKeyFragment::for_single(prefix, s, f);
        let value_length = s.reserve_i32_local(f);
        s.array_type::<CodeUnitArray>().length(&value, s, f);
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
        let output = StringConstruction::allocate(s, s.reserve_gc_local(f), offset, f);
        offset.set_constant(0, f);
        let cursor = CompactJsonCursor {
            text: Some(&output),
            offset,
        };
        cursor.literal(b"{", s, f);
        super::super::key_output::KeyOutput::Exact(&output)
            .write(self, key_cache, &fragment, offset, f);
        self.emit_json_write_exact_string(&cursor, &output, &value, value_length, growable, f);
        cursor.literal(b"}", s, f);
        let text = s.reserve_gc_local(f).initialize(output.publish(s, f), f);
        result.set_reference(&text, s, f);
        text.clear(f);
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
