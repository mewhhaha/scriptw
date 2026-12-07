//! The own data properties of a plain object, read from its compact shape.
//!
//! A serializer that lists an object's enumerable own String keys and then
//! reads each of them needs neither an OwnPropertyKeys list nor a lookup per
//! key while the object is an actual OrdinaryObject on compact storage whose
//! shape lists its keys in OwnPropertyKeys order with the uniform writable,
//! enumerable, configurable data attributes. Such a shape holds only String
//! keys, every one an enumerable own data property, and the slot of a key is
//! its position among them. Every structural mutation (an add advances to a
//! distinct child shape; a delete or redefinition promotes one-way to a
//! dictionary) changes the object's active `CompactDataShape`, so the identity
//! of the object's active shape is the complete guard of a later read: the
//! same shape still proves the same keys and slots, and those slots hold the
//! live values. This is the proof of for-in's compact own-key phase.
use super::*;
use crate::emit::ControlTarget;

impl FunctionBuilder<'_> {
    /// The active compact shape of `value` when the shape's keys, in order, are
    /// exactly its enumerable own property keys and every one names a data
    /// property; null for every other value. Observes nothing.
    pub(crate) fn emit_plain_data_object_storage(
        &mut self,
        value: &ValueLocals,
        f: &mut Function,
    ) -> GcLocal<CompactDataShape, Nullable> {
        let s = self.runtime_schema();
        let shape_out = s
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize_null(s, f);
        let candidate = s
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize_null(s, f);
        let declined = self.open_frame(ControlFrameKind::Block, f);
        value.reference().load(f);
        f.instruction(&Instruction::RefTestNonNull(
            s.reference_type::<OrdinaryObject>(GcNullability::NonNullable)
                .heap_type,
        ));
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(declined, f);
        let object = s
            .reserve_gc_local(f)
            .initialize(value.cast_reference::<OrdinaryObject>(s, f), f);
        s.emit_ordinary_compact_shape(&object, &candidate, f);
        let shape = s.reserve_gc_local(f).initialize(
            candidate.non_null_or_branch(self.local_branch_label(declined), f),
            f,
        );
        s.field(CompactDataShapeSchema::OWN_KEYS_ORDERED)
            .read(&shape, s, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(declined, f);
        s.field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&shape, s, f);
        let attributes = StoredPropertyAttributes::Data {
            writable: true,
            enumerable: true,
            configurable: true,
        }
        .descriptor_word();
        f.instruction(&Instruction::I32Const(attributes.as_i32()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(declined, f);
        shape_out.replace(shape.load(s, f).nullable(), f);
        shape.clear(f);
        object.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        candidate.clear(f);
        shape_out
    }

    /// The live value of the property at `slot` of `shape`, which
    /// `emit_plain_data_object_storage` returned for `header`: branches to
    /// `changed`, having observed nothing, unless `shape` is still the
    /// object's active compact shape. `slot` is below the shape's key count.
    pub(crate) fn emit_plain_data_header_value_or_branch(
        &mut self,
        header: &GcLocal<OrdinaryObject>,
        shape: &GcLocal<CompactDataShape>,
        slot: I32Local,
        value: &ValueLocals,
        changed: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let _ = s
            .field(OrdinaryObjectSchema::INLINE_SHAPE)
            .read(header, s, f)
            .reference();
        let _ = shape.load(s, f);
        f.instruction(&Instruction::RefEq);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_inline_compact_value_at(header, slot, value, f);
        f.instruction(&Instruction::Else);
        let props = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(header, s, f)
                    .reference(),
                f,
            );
        let array = s.reserve_non_null_gc_local(f).initialize(
            props.sealed_subtype_or_branch::<ArrayCompactDataStorage>(
                s,
                self.local_branch_label(changed),
                f,
            ),
            f,
        );
        props.clear(f);
        let _ = s
            .field(ArrayCompactDataStorageSchema::SHAPE)
            .read(&array, s, f)
            .reference();
        let _ = shape.load(s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(changed, f);
        self.emit_array_compact_value_at(&array, slot, value, f);
        array.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }
}
