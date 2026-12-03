//! Object field windows keep the first four fields in Wasm locals and spill nested windows.
use super::*;

pub(super) struct RootField {
    pub(super) key: GcLocal<StringValue, Nullable>,
    pub(super) value: ValueLocals,
}

pub(super) struct RootFields([RootField; JSON_OBJECT_FIELDS as usize]);

impl RootFields {
    pub(super) fn open(s: &RuntimeSchema, f: &mut Function) -> Self {
        Self(std::array::from_fn(|_| {
            let value = s.reserve_value_local(f);
            value.set_undefined(f);
            RootField {
                key: s.reserve_gc_local(f).initialize_null(s, f),
                value,
            }
        }))
    }

    /// The caller has bounded the ordinal by the four inline slots.
    pub(super) fn select(
        &self,
        ordinal: I32Local,
        f: &mut Function,
        mut emit: impl FnMut(&RootField, &mut Function),
    ) {
        for slot in 0..self.0.len() - 1 {
            ordinal.load(f);
            f.instruction(&Instruction::I32Const(slot as i32));
            f.instruction(&Instruction::I32Eq);
            f.instruction(&Instruction::If(BlockType::Empty));
            emit(&self.0[slot], f);
            f.instruction(&Instruction::Else);
        }
        emit(self.0.last().unwrap(), f);
        for _ in 1..self.0.len() {
            f.instruction(&Instruction::End);
        }
    }

    pub(super) fn reset(&self, s: &RuntimeSchema, f: &mut Function) {
        for field in &self.0 {
            field.key.set_null(s, f);
            field.value.reference().clear(f);
        }
    }

    pub(super) fn close(self, f: &mut Function) {
        for field in self.0 {
            field.value.clear(f);
            field.key.clear(f);
        }
    }
}

impl JsonParseObjectWindow<'_> {
    fn slot(&self, ordinal: I32Local, key: bool, s: &RuntimeSchema, f: &mut Function) -> I32Local {
        let slot = s.reserve_i32_local(f);
        self.base.load(f);
        ordinal.load(f);
        f.instruction(&Instruction::I32Add);
        if key {
            f.instruction(&Instruction::I32Const(JSON_OBJECT_FIELDS));
            f.instruction(&Instruction::I32Add);
        }
        slot.store(f);
        slot
    }

    pub(in super::super) fn append(
        &self,
        key: &GcLocal<StringValue>,
        value: &ValueLocals,
        s: &RuntimeSchema,
        f: &mut Function,
    ) {
        self.base.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let slot = self.slot(self.count, false, s, f);
        s.array_type::<CompactTagArray>().write(
            &self.scratch.tags,
            slot,
            GcOperand::i32_local(value.tag()),
            s,
            f,
        );
        s.array_type::<CompactScalarArray>().write(
            &self.scratch.scalars,
            slot,
            GcOperand::i64_local(value.scalar()),
            s,
            f,
        );
        s.array_type::<CompactReferenceArray>().write(
            &self.scratch.references,
            slot,
            GcOperand::eq_reference(value.reference()),
            s,
            f,
        );
        s.release_i32_local(slot, f);
        let slot = self.slot(self.count, true, s, f);
        let name = s.reserve_value_local(f);
        name.set_reference(key, s, f);
        s.array_type::<CompactReferenceArray>().write(
            &self.scratch.references,
            slot,
            GcOperand::eq_reference(name.reference()),
            s,
            f,
        );
        name.clear(f);
        s.release_i32_local(slot, f);
        f.instruction(&Instruction::Else);
        self.scratch.root.select(self.count, f, |field, f| {
            field.key.replace(key.load(s, f).nullable(), f);
            field.value.copy_from(value, f);
        });
        f.instruction(&Instruction::End);
    }

    pub(in super::super) fn key(
        &self,
        ordinal: I32Local,
        s: &RuntimeSchema,
        f: &mut Function,
    ) -> GcLocal<StringValue> {
        let selected = s
            .reserve_gc_local::<StringValue, Nullable>(f)
            .initialize_null(s, f);
        self.base.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let slot = self.slot(ordinal, true, s, f);
        let value = s.reserve_value_local(f);
        s.array_type::<CompactReferenceArray>()
            .read(&self.scratch.references, slot, s, f)
            .store_eq(value.reference(), f);
        selected.replace(value.cast_reference::<StringValue>(s, f).nullable(), f);
        value.clear(f);
        s.release_i32_local(slot, f);
        f.instruction(&Instruction::Else);
        self.scratch.root.select(ordinal, f, |field, f| {
            selected.replace(field.key.load(s, f), f);
        });
        f.instruction(&Instruction::End);
        let key = s
            .reserve_gc_local(f)
            .initialize(selected.load(s, f).require_non_null(f), f);
        selected.clear(f);
        key
    }

    pub(in super::super) fn read(
        &self,
        ordinal: I32Local,
        value: &ValueLocals,
        s: &RuntimeSchema,
        f: &mut Function,
    ) {
        self.base.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let slot = self.slot(ordinal, false, s, f);
        s.array_type::<CompactTagArray>()
            .read(&self.scratch.tags, slot, s, f)
            .store(value.tag(), f);
        s.array_type::<CompactScalarArray>()
            .read(&self.scratch.scalars, slot, s, f)
            .store_i64(value.scalar(), f);
        s.array_type::<CompactReferenceArray>()
            .read(&self.scratch.references, slot, s, f)
            .store_eq(value.reference(), f);
        s.release_i32_local(slot, f);
        f.instruction(&Instruction::Else);
        self.scratch
            .root
            .select(ordinal, f, |field, f| value.copy_from(&field.value, f));
        f.instruction(&Instruction::End);
    }
}
