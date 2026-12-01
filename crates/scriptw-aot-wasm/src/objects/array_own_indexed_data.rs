//! Own indexed data value probe; deferred property values resolve on demand. `found` is separate from the
//! value: a present undefined is never confused with a hole or an accessor.
use super::*;
use crate::gc_types::ArrayObject;

impl FunctionBuilder<'_> {
    /// A numeric key names a packed Array index only after exact conversion.
    /// Other keys and nondefault indexed storage use ordinary descriptor lookup.
    pub(crate) fn emit_packed_numeric_descriptor_value_or_branch(
        &mut self,
        target: &ValueLocals,
        key: &ValueLocals,
        output: &ValueLocals,
        found: I32Local,
        fallback: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        key.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(fallback, f);
        let array = s.reserve_gc_local(f).initialize(
            target.sealed_reference_or_branch::<ArrayObject>(
                s,
                self.local_branch_label(fallback),
                f,
            ),
            f,
        );
        let index = s.reserve_i64_local(f);
        key.scalar().load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        f.instruction(&Instruction::I64TruncSatF64U);
        index.store(f);
        index.load(f);
        f.instruction(&Instruction::I64Const(i64::from(u32::MAX)));
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(fallback, f);
        key.scalar().load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        index.load(f);
        f.instruction(&Instruction::F64ConvertI64U);
        f.instruction(&Instruction::F64Ne);
        self.emit_branch_if_to_target(fallback, f);

        let storage = self.emit_array_index_storage(&array, f);
        s.array_storage_is_packed(&storage, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, f);
        found.set_constant(0, f);
        self.emit_packed_array_value(&storage, index, output, found, f);
        storage.clear(f);
        s.release_i64_local(index, f);
        array.clear(f);
    }

    pub(crate) fn emit_array_own_indexed_value(
        &mut self,
        array: &GcLocal<ArrayObject>,
        index: I64Local,
        output: &ValueLocals,
        found: I32Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        found.set_constant(0, f);
        let storage = self.emit_array_index_storage(array, f);
        s.array_storage_is_packed(&storage, f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_packed_array_value(&storage, index, output, found, f);
        f.instruction(&Instruction::Else);
        let descriptor = self.emit_array_indexed_read_descriptor(array, index, f);
        descriptor.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let present = s
            .reserve_gc_local(f)
            .initialize(descriptor.load(s, f).require_non_null(f), f);
        let flags = s.reserve_i32_local(f);
        s.field(PropertyDescriptorSchema::FLAGS)
            .read(&present, s, f)
            .store(flags, f);
        flags.load(f);
        f.instruction(&Instruction::I32Const(DescriptorMask::ACCESSOR.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let stored = s.reserve_gc_local(f).initialize(
            s.field(PropertyDescriptorSchema::VALUE)
                .read(&present, s, f)
                .reference(),
            f,
        );
        self.emit_property_value_into(&stored, output, f);
        found.set_constant(1, f);
        stored.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(flags, f);
        present.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        descriptor.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        storage.clear(f);
    }
}
