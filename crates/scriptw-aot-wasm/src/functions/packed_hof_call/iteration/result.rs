use super::*;
use crate::gc_types::{ArrayIndexedStorageMode, EqRefLocal, GcOperand, RuntimeSchema};

/// Only the constructor/species proof can create a private Array. Until
/// publication the result needs just its backing and its actual occupancy.
pub(super) struct PackedResult {
    values: GcLocal<PackedValueTable, Nullable>,
    count: I32Local,
    capacity: I32Local,
}

impl PackedResult {
    pub(super) fn new(
        kind: PackedHof,
        length: I32Local,
        s: &RuntimeSchema,
        f: &mut Function,
    ) -> Self {
        debug_assert!(kind.allocates_result_array());
        let count = s.reserve_i32_local(f);
        count.set_constant(0, f);
        let capacity = s.reserve_i32_local(f);
        let values = s.reserve_gc_local(f).initialize_null(s, f);
        if kind == PackedHof::Map {
            // Packed allocations retain power-of-two capacity, independent
            // of the JS length. No map write can grow this private backing.
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Const(32));
            length.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Clz);
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Shl);
            capacity.store(f);
            values.replace(
                s.array_type::<PackedValueTable>()
                    .filled(GcOperand::null_eq(), capacity, f)
                    .nullable(),
                f,
            );
        } else {
            capacity.set_constant(0, f);
        }
        Self {
            values,
            count,
            capacity,
        }
    }

    pub(super) fn write_map(
        &self,
        builder: &FunctionBuilder<'_>,
        index: I32Local,
        value: &ValueLocals,
        s: &RuntimeSchema,
        f: &mut Function,
    ) {
        let packed = s.reserve_eqref_local(f);
        builder.emit_pack_value_to_eqref(value, &packed, f);
        s.array_type::<PackedValueTable>().write(
            &self.values,
            index,
            GcOperand::eq_reference(&packed),
            s,
            f,
        );
        packed.release(f);
        self.increment_count(f);
    }

    pub(super) fn append_filter(&self, packed: &EqRefLocal, s: &RuntimeSchema, f: &mut Function) {
        let table = s.array_type::<PackedValueTable>();
        self.count.load(f);
        self.capacity.load(f);
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::If(BlockType::Empty));
        self.capacity.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Shl);
        f.instruction(&Instruction::I32Const(4));
        self.capacity.load(f);
        f.instruction(&Instruction::Select);
        self.capacity.store(f);
        let next = s
            .reserve_gc_local(f)
            .initialize(table.filled(GcOperand::null_eq(), self.capacity, f), f);
        self.count.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let previous = s
            .reserve_gc_local(f)
            .initialize(self.values.load(s, f).require_non_null(f), f);
        table.copy_prefix_from(&next, &previous, self.count, s, f);
        previous.clear(f);
        f.instruction(&Instruction::End);
        self.values.replace(next.load(s, f).nullable(), f);
        next.clear(f);
        f.instruction(&Instruction::End);
        table.write(
            &self.values,
            self.count,
            GcOperand::eq_reference(packed),
            s,
            f,
        );
        self.increment_count(f);
    }

    fn increment_count(&self, f: &mut Function) {
        self.count.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        self.count.store(f);
    }

    pub(super) fn publish(
        &self,
        builder: &mut FunctionBuilder<'_>,
        kind: PackedHof,
        length: I64Local,
        prototype: &GcLocal<ArrayObject>,
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = builder.runtime_schema();
        let count = s.reserve_i64_local(f);
        self.count.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        count.store(f);
        let proto = s.reserve_value_local(f);
        proto.set_reference(prototype, s, f);
        let header = s.reserve_gc_local(f).initialize(
            builder.emit_alloc_plain_object_with_prototype(Some(&proto), f)?,
            f,
        );
        proto.clear(f);
        let array = s.reserve_gc_local(f).initialize(
            s.struct_type::<ArrayObject>().with_empty_index_storage(
                &header,
                if kind == PackedHof::Map {
                    length
                } else {
                    count
                },
                true,
                s,
                f,
            ),
            f,
        );
        header.clear(f);
        self.count.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        s.field(ArrayObjectSchema::COUNT)
            .write(&array, GcOperand::i64_local(count), s, f);
        s.field(ArrayObjectSchema::VALUES).write(
            &array,
            GcOperand::reference(&self.values, s),
            s,
            f,
        );
        s.set_array_storage_mode(&array, ArrayIndexedStorageMode::PackedValues, f);
        f.instruction(&Instruction::End);
        output.set_reference(&array, s, f);
        array.clear(f);
        s.release_i64_local(count, f);
        Ok(())
    }

    pub(super) fn clear(self, s: &RuntimeSchema, f: &mut Function) {
        self.values.clear(f);
        s.release_i32_local(self.capacity, f);
        s.release_i32_local(self.count, f);
    }
}
