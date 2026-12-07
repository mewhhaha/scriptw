//! Builtin kernels borrow the canonical packed backing only after the ordinary
//! receiver/length work. No JavaScript runs inside the validated borrow.
use super::*;
use crate::gc_types::{
    pack_number_bits_to_eqref, pack_stored_value_to_eqref, unpack_eqref_to_stored_value,
    ArrayIndexedStorageMode, ArrayObject, ArrayObjectSchema, IntrinsicPropertyStorage,
    JavaScriptObject, NumberBitsI64Array, NumberPresenceU64Array, ObjectPropertyStorage,
    PackedValueTable, StoredValueSchema, ValueArray,
};

mod fixed_push;
mod numeric_sort;

/// Available only inside the concrete-Array, captured-length and packed-mode
/// guard. Packed modes contain default writable/enumerable/configurable data.
pub(crate) struct PackedArraySnapshot {
    array: GcLocal<ArrayObject>,
    storage: GcLocal<ArrayObject>,
}

impl PackedArraySnapshot {
    pub(crate) fn storage(&self) -> &GcLocal<ArrayObject> {
        &self.storage
    }

    pub(crate) fn read(
        &self,
        builder: &mut FunctionBuilder<'_>,
        index: I64Local,
        value: &ValueLocals,
        found: I32Local,
        f: &mut Function,
    ) {
        found.set_constant(0, f);
        builder.emit_packed_array_value(&self.storage, index, value, found, f);
    }
}

impl FunctionBuilder<'_> {
    /// Copy a contiguous packed prefix into an independent, exact private
    /// List. No storage borrow or mutable slot reaches comparator execution.
    pub(crate) fn emit_try_packed_array_sort_snapshot(
        &mut self,
        receiver: &ValueLocals,
        length: I64Local,
        f: &mut Function,
    ) -> Result<GcLocal<ValueArray, Nullable>, EmitError> {
        let s = self.runtime_schema();
        let result = s
            .reserve_gc_local::<ValueArray, Nullable>(f)
            .initialize_null(s, f);
        self.emit_with_packed_array_snapshot(
            receiver,
            length,
            f,
            |builder, packed, decline, f| {
                // Canonical Array indices are below length. Occupancy equal to
                // length therefore proves every own index, including undefined.
                s.field(ArrayObjectSchema::COUNT)
                    .read(&packed.storage, s, f);
                length.load(f);
                f.instruction(&Instruction::I64Ne);
                builder.emit_branch_if_to_target(decline, f);
                let extent = s.reserve_i32_local(f);
                length.load(f);
                f.instruction(&Instruction::I32WrapI64);
                extent.store(f);
                let seed = s.reserve_gc_local(f).initialize(s.stored_undefined(f), f);
                let list = s.reserve_gc_local(f).initialize(
                    s.array_type::<ValueArray>()
                        .filled(GcOperand::reference(&seed, s), extent, f),
                    f,
                );
                seed.clear(f);
                let slot = s.reserve_i32_local(f);
                slot.set_constant(0, f);
                s.array_storage_mode_is(&packed.storage, ArrayIndexedStorageMode::PackedValues, f);
                builder.open_frame(ControlFrameKind::If, f);
                let values = s.reserve_gc_local(f).initialize(
                    s.field(ArrayObjectSchema::VALUES)
                        .read(&packed.storage, s, f)
                        .reference()
                        .require_non_null(f),
                    f,
                );
                let packed_slot = s.reserve_eqref_local(f);
                let finished = builder.open_frame(ControlFrameKind::Block, f);
                let next = builder.open_frame(ControlFrameKind::Loop, f);
                slot.load(f);
                extent.load(f);
                f.instruction(&Instruction::I32GeU);
                builder.emit_branch_if_to_target(finished, f);
                s.array_type::<PackedValueTable>()
                    .read(&values, slot, s, f)
                    .store_eq(&packed_slot, f);
                packed_slot.is_null(f);
                f.instruction(&Instruction::I32Eqz);
                builder.open_frame(ControlFrameKind::If, f);
                let stored = s.reserve_gc_local(f).initialize(
                    builder.emit_unpack_eqref_to_stored_value(&packed_slot, f),
                    f,
                );
                s.array_type::<ValueArray>().write(
                    &list,
                    slot,
                    GcOperand::reference(&stored, s),
                    s,
                    f,
                );
                stored.clear(f);
                builder.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                slot.load(f);
                f.instruction(&Instruction::I32Const(1));
                f.instruction(&Instruction::I32Add);
                slot.store(f);
                builder.emit_branch_to_target(next, f);
                builder.pop_control(ControlFrameKind::Loop);
                f.instruction(&Instruction::End);
                builder.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                packed_slot.release(f);
                values.clear(f);
                f.instruction(&Instruction::Else);
                let numbers = s.reserve_gc_local(f).initialize(
                    s.field(ArrayObjectSchema::NUMBERS)
                        .read(&packed.storage, s, f)
                        .reference(),
                    f,
                );
                let value = s.reserve_value_local(f);
                let finished = builder.open_frame(ControlFrameKind::Block, f);
                let next = builder.open_frame(ControlFrameKind::Loop, f);
                slot.load(f);
                extent.load(f);
                f.instruction(&Instruction::I32GeU);
                builder.emit_branch_if_to_target(finished, f);
                s.array_type::<NumberBitsI64Array>()
                    .read(&numbers, slot, s, f)
                    .store_i64(value.scalar(), f);
                value.set_number(value.scalar(), f);
                let stored = s
                    .reserve_gc_local(f)
                    .initialize(s.struct_type::<StoredValue>().from_value(&value, f), f);
                s.array_type::<ValueArray>().write(
                    &list,
                    slot,
                    GcOperand::reference(&stored, s),
                    s,
                    f,
                );
                stored.clear(f);
                slot.load(f);
                f.instruction(&Instruction::I32Const(1));
                f.instruction(&Instruction::I32Add);
                slot.store(f);
                builder.emit_branch_to_target(next, f);
                builder.pop_control(ControlFrameKind::Loop);
                f.instruction(&Instruction::End);
                builder.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                value.clear(f);
                numbers.clear(f);
                builder.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                result.replace(list.load(s, f).nullable(), f);
                list.clear(f);
                s.release_i32_local(slot, f);
                s.release_i32_local(extent, f);
                Ok(())
            },
        )?;
        Ok(result)
    }

    /// Reacquire the entire own WEC prefix after every comparator has finished.
    /// A miss leaves all receiver indices untouched for ordered generic Set.
    /// Existing own writable data needs neither extensibility nor writable
    /// length, and shadows every prototype indexed property.
    pub(crate) fn emit_try_packed_array_sort_writeback(
        &mut self,
        receiver: &ValueLocals,
        length: I64Local,
        count: I64Local,
        list: &GcLocal<ValueArray>,
        f: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let s = self.runtime_schema();
        let handled = s.reserve_i32_local(f);
        handled.set_constant(0, f);
        self.emit_with_packed_array_snapshot(
            receiver,
            length,
            f,
            |builder, packed, decline, f| {
                count.load(f);
                length.load(f);
                f.instruction(&Instruction::I64Ne);
                builder.emit_branch_if_to_target(decline, f);
                s.field(ArrayObjectSchema::COUNT)
                    .read(&packed.storage, s, f);
                length.load(f);
                f.instruction(&Instruction::I64Ne);
                builder.emit_branch_if_to_target(decline, f);
                // No user code or remaining admission check occurs after this point.
                let index = s.reserve_i64_local(f);
                index.set_constant(0, f);
                let slot = s.reserve_i32_local(f);
                let value = s.reserve_value_local(f);
                let finished = builder.open_frame(ControlFrameKind::Block, f);
                let next = builder.open_frame(ControlFrameKind::Loop, f);
                index.load(f);
                count.load(f);
                f.instruction(&Instruction::I64GeU);
                builder.emit_branch_if_to_target(finished, f);
                index.load(f);
                f.instruction(&Instruction::I32WrapI64);
                slot.store(f);
                builder.emit_argument_vector_entry_to_value(list, slot, &value, f);
                builder.emit_array_indexed_publish_default_data(&packed.array, index, &value, f)?;
                builder.emit_increment_local(index, 1, f);
                builder.emit_branch_to_target(next, f);
                builder.pop_control(ControlFrameKind::Loop);
                f.instruction(&Instruction::End);
                builder.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                value.clear(f);
                s.release_i32_local(slot, f);
                s.release_i64_local(index, f);
                handled.set_constant(1, f);
                Ok(())
            },
        )?;
        Ok(handled)
    }

    pub(crate) fn emit_with_packed_array_snapshot(
        &mut self,
        receiver: &ValueLocals,
        length: I64Local,
        f: &mut Function,
        consume: impl FnOnce(
            &mut Self,
            &PackedArraySnapshot,
            ControlTarget,
            &mut Function,
        ) -> Result<(), EmitError>,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        receiver.reference().load(f);
        f.instruction(&Instruction::RefTestNonNull(
            s.reference_type::<ArrayObject>(crate::gc_types::GcNullability::NonNullable)
                .heap_type,
        ));
        self.open_frame(ControlFrameKind::If, f);
        let array = s
            .reserve_gc_local(f)
            .initialize(receiver.cast_reference::<ArrayObject>(s, f), f);
        let storage = self.emit_array_index_storage(&array, f);
        let snapshot = PackedArraySnapshot { array, storage };
        let decline = self.open_frame(ControlFrameKind::Block, f);
        s.field(ArrayObjectSchema::LENGTH)
            .read(&snapshot.array, s, f);
        length.load(f);
        f.instruction(&Instruction::I64Ne);
        self.emit_branch_if_to_target(decline, f);
        s.array_storage_is_packed(&snapshot.storage, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        consume(self, &snapshot, decline, f)?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        snapshot.storage.clear(f);
        snapshot.array.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(())
    }

    /// Bounded and conservative: Array prototypes must have no indexed own
    /// properties; ordinary prototypes must have no descriptor for any append
    /// key, unless sealed intrinsic storage proves there are no Array-index keys.
    /// Mutation promotes that storage to a dictionary and restores those checks.
    /// Other exotics, proxies and longer chains decline without invoking traps.
    ///
    /// A receiver whose [[Prototype]] is the current Realm's %Array.prototype%
    /// is decided by its protector (`realm_protectors.rs`): no own index,
    /// then %Object.prototype% with its recorded index-free rows and null
    /// parent, the two steps the walk admits for that chain. Every other
    /// chain, and that one once a fact fails, takes the walk.
    pub(in crate::objects) fn emit_packed_push_prototypes_permit_append(
        &mut self,
        receiver: &GcLocal<ArrayObject>,
        start: I64Local,
        end: I64Local,
        f: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let s = self.runtime_schema();
        let permitted = s.reserve_i32_local(f);
        permitted.set_constant(0, f);
        let decided = self.open_frame(ControlFrameKind::Block, f);
        let walk = self.open_frame(ControlFrameKind::Block, f);
        let receiver_header = s
            .field(ArrayObjectSchema::OBJECT)
            .read(receiver, s, f)
            .reference();
        let prototype = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read_top(receiver_header, f)
                .reference(),
            f,
        );
        self.emit_array_prototype_chain_without_indices_or_branch(&prototype, walk, f);
        prototype.clear(f);
        permitted.set_constant(1, f);
        self.emit_branch_to_target(decided, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_packed_push_prototype_walk(receiver, start, end, permitted, f)?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(permitted)
    }

    /// The complete walk of `emit_packed_push_prototypes_permit_append`:
    /// sets `permitted` when the chain admits the append.
    fn emit_packed_push_prototype_walk(
        &mut self,
        receiver: &GcLocal<ArrayObject>,
        start: I64Local,
        end: I64Local,
        permitted: I32Local,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let header = s
            .reserve_gc_local::<OrdinaryObject, Nullable>(f)
            .initialize(
                s.field(ArrayObjectSchema::OBJECT)
                    .read(receiver, s, f)
                    .reference()
                    .nullable(),
                f,
            );
        let current = s
            .reserve_gc_local::<JavaScriptObject, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROTOTYPE)
                    .read(&header, s, f)
                    .reference(),
                f,
            );
        let depth = s.reserve_i32_local(f);
        depth.set_constant(0, f);
        let index = s.reserve_i64_local(f);
        let acceptable = s.reserve_i32_local(f);
        let finished = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        current.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        permitted.set_constant(1, f);
        self.emit_branch_to_target(finished, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        depth.load(f);
        f.instruction(&Instruction::I32Const(8));
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(finished, f);
        current.is_subtype::<ArrayObject>(s, f);
        self.open_frame(ControlFrameKind::If, f);
        let array = s
            .reserve_gc_local(f)
            .initialize(current.load(s, f).cast_subtype::<ArrayObject>(s, f), f);
        let storage = self.emit_array_index_storage(&array, f);
        s.field(ArrayObjectSchema::COUNT)
            .read(&storage, s, f)
            .store_i64(index, f);
        index.load(f);
        f.instruction(&Instruction::I64Eqz);
        acceptable.store(f);
        header.replace(
            s.field(ArrayObjectSchema::OBJECT)
                .read(&array, s, f)
                .reference()
                .nullable(),
            f,
        );
        storage.clear(f);
        array.clear(f);
        acceptable.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(finished, f);
        f.instruction(&Instruction::Else);
        current.is_subtype::<OrdinaryObject>(s, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(finished, f);
        header.replace(
            current
                .load(s, f)
                .cast_subtype::<OrdinaryObject>(s, f)
                .nullable(),
            f,
        );
        // The validated layout constructor excludes canonical Array-index keys.
        // Read the actual storage each time: any property mutation promotes it.
        let properties = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&header, s, f)
                    .reference(),
                f,
            );
        properties.is_subtype::<IntrinsicPropertyStorage>(s, f);
        properties.clear(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        start.load(f);
        index.store(f);
        let checked = self.open_frame(ControlFrameKind::Block, f);
        let check = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        end.load(f);
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(checked, f);
        let negative = s.reserve_i32_local(f);
        negative.set_constant(0, f);
        let text = s
            .call_helper(
                crate::runtime_helpers::IntegerDecimalStringArguments::new(index, negative),
                self.runtime_helper_base()?,
                f,
            )
            .bind(s, s.reserve_gc_local(f), f);
        let key = PropertyKeyLocals::from_string(s, &text, f);
        let ordinary = s
            .reserve_gc_local(f)
            .initialize(header.load(s, f).require_non_null(f), f);
        let descriptor = self.emit_ordinary_own_descriptor_reference(&ordinary, &key, f)?;
        descriptor.load(s, f).is_null(f);
        acceptable.store(f);
        descriptor.clear(f);
        ordinary.clear(f);
        key.clear(f);
        text.clear(f);
        s.release_i32_local(negative, f);
        acceptable.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(finished, f);
        self.emit_increment_local(index, 1, f);
        self.emit_branch_to_target(check, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        current.replace(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(&header, s, f)
                .reference(),
            f,
        );
        depth.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        depth.store(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        header.clear(f);
        current.clear(f);
        s.release_i32_local(acceptable, f);
        s.release_i64_local(index, f);
        s.release_i32_local(depth, f);
        Ok(())
    }

    pub(crate) fn emit_try_packed_array_push(
        &mut self,
        receiver: &ValueLocals,
        captured_length: I64Local,
        arguments: &GcLocal<ValueArray>,
        count: I32Local,
        length: I64Local,
        f: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let s = self.runtime_schema();
        let handled = s.reserve_i32_local(f);
        handled.set_constant(0, f);
        self.emit_with_packed_array_snapshot(
            receiver,
            captured_length,
            f,
            |builder, packed, decline, f| {
                // Zero arguments must still perform ordinary strict Set(length).
                count.load(f);
                f.instruction(&Instruction::I32Eqz);
                builder.emit_branch_if_to_target(decline, f);
                length.load(f);
                f.instruction(&Instruction::I64Const(u32::MAX as i64));
                f.instruction(&Instruction::I64GtU);
                builder.emit_branch_if_to_target(decline, f);
                s.field(ArrayObjectSchema::LENGTH_WRITABLE)
                    .read(&packed.array, s, f);
                f.instruction(&Instruction::I32Eqz);
                builder.emit_branch_if_to_target(decline, f);
                let header = s.reserve_gc_local(f).initialize(
                    s.field(ArrayObjectSchema::OBJECT)
                        .read(&packed.array, s, f)
                        .reference(),
                    f,
                );
                let extensible = s.reserve_i32_local(f);
                s.field(OrdinaryObjectSchema::EXTENSIBLE)
                    .read(&header, s, f)
                    .store(extensible, f);
                header.clear(f);
                extensible.load(f);
                f.instruction(&Instruction::I32Eqz);
                s.release_i32_local(extensible, f);
                builder.emit_branch_if_to_target(decline, f);
                // Every canonical Array index is below its length. Thus COUNT ==
                // length proves a contiguous prefix without an O(length) rescan.
                s.field(ArrayObjectSchema::COUNT)
                    .read(&packed.storage, s, f);
                captured_length.load(f);
                f.instruction(&Instruction::I64Ne);
                builder.emit_branch_if_to_target(decline, f);
                let permitted = builder.emit_packed_push_prototypes_permit_append(
                    &packed.array,
                    captured_length,
                    length,
                    f,
                )?;
                permitted.load(f);
                f.instruction(&Instruction::I32Eqz);
                s.release_i32_local(permitted, f);
                builder.emit_branch_if_to_target(decline, f);
                // No user code runs after admission and before publication.
                builder.emit_packed_bulk_append(
                    packed,
                    arguments,
                    captured_length,
                    count,
                    length,
                    decline,
                    f,
                );
                handled.set_constant(1, f);
                Ok(())
            },
        )?;
        Ok(handled)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_packed_bulk_append(
        &mut self,
        packed: &PackedArraySnapshot,
        arguments: &GcLocal<ValueArray>,
        captured_length: I64Local,
        count: I32Local,
        length: I64Local,
        decline: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let storage = packed.storage();
        let numbers = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBERS)
                .read(storage, s, f)
                .reference(),
            f,
        );
        let values = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::VALUES)
                .read(storage, s, f)
                .reference(),
            f,
        );
        let capacity = s.reserve_i32_local(f);
        values.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        capacity.store(f);
        f.instruction(&Instruction::Else);
        s.array_type::<PackedValueTable>().length(&values, s, f);
        capacity.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        let last = s.reserve_i64_local(f);
        length.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Sub);
        last.store(f);
        // All preceding slots will be occupied at the last append. Use the
        // normal packing bound with that prospective dense count.
        self.emit_packed_capacity_admission(last, capacity, last, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        let first = s.reserve_i32_local(f);
        captured_length.load(f);
        f.instruction(&Instruction::I32WrapI64);
        first.store(f);
        let reserved = s.reserve_i32_local(f);
        capacity.load(f);
        reserved.store(f);
        last.load(f);
        capacity.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64GeU);
        self.open_frame(ControlFrameKind::If, f);
        // Growing capacity is bounded by packed admission. Round up to the
        // usual power of two, starting at four.
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Const(32));
        last.load(f);
        f.instruction(&Instruction::I32WrapI64);
        f.instruction(&Instruction::I32Const(3));
        f.instruction(&Instruction::I32Or);
        f.instruction(&Instruction::I32Clz);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Shl);
        reserved.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i64_local(last, f);

        let commit = self.open_frame(ControlFrameKind::Block, f);
        let append_values = self.open_frame(ControlFrameKind::Block, f);
        values.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(append_values, f);
        self.emit_packed_append_loop(count, f, |builder, offset, f| {
            let argument = s
                .array_type::<ValueArray>()
                .read(arguments, offset, s, f)
                .reference();
            s.field(StoredValueSchema::TAG).read_top(argument, f);
            f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
            f.instruction(&Instruction::I32Ne);
            builder.emit_branch_if_to_target(append_values, f);
        });
        self.emit_packed_bulk_append_numbers(
            storage, &numbers, arguments, first, count, capacity, reserved, f,
        );
        self.emit_branch_to_target(commit, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        let value_table = s.array_type::<PackedValueTable>();
        values.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let promoted = s
            .reserve_gc_local(f)
            .initialize(value_table.filled(GcOperand::null_eq(), reserved, f), f);
        let bits = s.reserve_i64_local(f);
        let packed_slot = s.reserve_eqref_local(f);
        // The entire old prefix is present. Pack each number into a single-word
        // PackedEqValue (i31ref for Smis, BoxedNumber otherwise).
        self.emit_packed_append_loop(first, f, |builder, slot, f| {
            s.array_type::<NumberBitsI64Array>()
                .read(&numbers, slot, s, f)
                .store_i64(bits, f);
            builder.emit_pack_number_bits_to_eqref(bits, &packed_slot, f);
            value_table.write(&promoted, slot, GcOperand::eq_reference(&packed_slot), s, f);
        });
        packed_slot.release(f);
        s.release_i64_local(bits, f);
        values.replace(promoted.load(s, f).nullable(), f);
        promoted.clear(f);
        f.instruction(&Instruction::Else);
        capacity.load(f);
        reserved.load(f);
        f.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, f);
        let grown = s
            .reserve_gc_local(f)
            .initialize(value_table.filled(GcOperand::null_eq(), reserved, f), f);
        let old = s
            .reserve_gc_local(f)
            .initialize(values.load(s, f).require_non_null(f), f);
        value_table.copy_prefix_from(&grown, &old, first, s, f);
        values.replace(grown.load(s, f).nullable(), f);
        old.clear(f);
        grown.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let slot = s.reserve_i32_local(f);
        let packed_slot = s.reserve_eqref_local(f);
        self.emit_packed_append_loop(count, f, |builder, offset, f| {
            first.load(f);
            offset.load(f);
            f.instruction(&Instruction::I32Add);
            slot.store(f);
            let edge = s.reserve_gc_local(f).initialize(
                s.array_type::<ValueArray>()
                    .read(arguments, offset, s, f)
                    .reference(),
                f,
            );
            builder.emit_pack_stored_value_to_eqref(&edge, &packed_slot, f);
            value_table.write(&values, slot, GcOperand::eq_reference(&packed_slot), s, f);
            edge.clear(f);
        });
        packed_slot.release(f);
        s.field(ArrayObjectSchema::VALUES)
            .write(storage, GcOperand::reference(&values, s), s, f);
        s.array_storage_mode_is(storage, ArrayIndexedStorageMode::PackedNumbers, f);
        self.open_frame(ControlFrameKind::If, f);
        let empty_numbers = s.reserve_gc_local(f).initialize(s.empty_number_bits(f), f);
        let empty_presence = s
            .reserve_gc_local(f)
            .initialize(s.empty_number_presence(f), f);
        s.field(ArrayObjectSchema::NUMBERS).write(
            storage,
            GcOperand::reference(&empty_numbers, s),
            s,
            f,
        );
        s.field(ArrayObjectSchema::NUMBER_PRESENT).write(
            storage,
            GcOperand::reference(&empty_presence, s),
            s,
            f,
        );
        empty_presence.clear(f);
        empty_numbers.clear(f);
        s.set_array_storage_mode(storage, ArrayIndexedStorageMode::PackedValues, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(slot, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        s.field(ArrayObjectSchema::COUNT)
            .write(storage, GcOperand::i64_local(length), s, f);
        s.field(ArrayObjectSchema::LENGTH)
            .write(&packed.array, GcOperand::i64_local(length), s, f);
        s.release_i32_local(reserved, f);
        s.release_i32_local(capacity, f);
        s.release_i32_local(first, f);
        values.clear(f);
        numbers.clear(f);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_packed_bulk_append_numbers(
        &mut self,
        storage: &GcLocal<ArrayObject>,
        numbers: &GcLocal<NumberBitsI64Array>,
        arguments: &GcLocal<ValueArray>,
        first: I32Local,
        count: I32Local,
        capacity: I32Local,
        reserved: I32Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let bits = s.array_type::<NumberBitsI64Array>();
        let bitmap = s.array_type::<NumberPresenceU64Array>();
        let presence = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBER_PRESENT)
                .read(storage, s, f)
                .reference(),
            f,
        );
        capacity.load(f);
        reserved.load(f);
        f.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, f);
        let grown = s
            .reserve_gc_local(f)
            .initialize(bits.filled(GcOperand::i64(0), reserved, f), f);
        bits.copy_prefix_from(&grown, numbers, first, s, f);
        let words = s.reserve_i32_local(f);
        reserved.load(f);
        f.instruction(&Instruction::I32Const(63));
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        words.store(f);
        let grown_presence = s
            .reserve_gc_local(f)
            .initialize(bitmap.filled(GcOperand::i64(0), words, f), f);
        bitmap.length(&presence, s, f);
        words.store(f);
        bitmap.copy_prefix_from(&grown_presence, &presence, words, s, f);
        s.field(ArrayObjectSchema::NUMBERS)
            .write(storage, GcOperand::reference(&grown, s), s, f);
        s.field(ArrayObjectSchema::NUMBER_PRESENT).write(
            storage,
            GcOperand::reference(&grown_presence, s),
            s,
            f,
        );
        numbers.replace(grown.load(s, f), f);
        presence.replace(grown_presence.load(s, f), f);
        grown_presence.clear(f);
        grown.clear(f);
        s.release_i32_local(words, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        let slot = s.reserve_i32_local(f);
        let word = s.reserve_i32_local(f);
        let payload = s.reserve_i64_local(f);
        self.emit_packed_append_loop(count, f, |_, offset, f| {
            first.load(f);
            offset.load(f);
            f.instruction(&Instruction::I32Add);
            slot.store(f);
            let argument = s
                .array_type::<ValueArray>()
                .read(arguments, offset, s, f)
                .reference();
            s.field(StoredValueSchema::SCALAR)
                .read_top(argument, f)
                .store_i64(payload, f);
            bits.write(numbers, slot, GcOperand::i64_local(payload), s, f);
            slot.load(f);
            f.instruction(&Instruction::I32Const(6));
            f.instruction(&Instruction::I32ShrU);
            word.store(f);
            bitmap.read(&presence, word, s, f);
            f.instruction(&Instruction::I64Const(1));
            slot.load(f);
            f.instruction(&Instruction::I64ExtendI32U);
            f.instruction(&Instruction::I64Shl);
            f.instruction(&Instruction::I64Or);
            payload.store(f);
            bitmap.write(&presence, word, GcOperand::i64_local(payload), s, f);
        });
        s.release_i64_local(payload, f);
        s.release_i32_local(word, f);
        s.release_i32_local(slot, f);
        presence.clear(f);
    }

    fn emit_packed_append_loop(
        &mut self,
        count: I32Local,
        f: &mut Function,
        append: impl FnOnce(&mut Self, I32Local, &mut Function),
    ) {
        let s = self.runtime_schema();
        let offset = s.reserve_i32_local(f);
        offset.set_constant(0, f);
        let finished = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        offset.load(f);
        count.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(finished, f);
        append(self, offset, f);
        offset.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        offset.store(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(offset, f);
    }
}
