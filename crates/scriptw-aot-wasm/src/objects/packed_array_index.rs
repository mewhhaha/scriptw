//! Packed ordinary data uses Number bits/presence or nullable immutable value
//! slots. No JavaScript value is a hole sentinel. Cold consumers retire the backing
//! before receiving any mutable descriptor reference.
use super::*;
use crate::gc_types::{
    ArrayIndexKeyConstruction, ArrayIndexedStorageMode, ArrayObject, ArrayObjectSchema, GcIndex,
    IndexedTable, NumberBitsI64Array, NumberPresenceU64Array, PackedValueTable, StoredValue,
};
use crate::heap::StoredPropertyAttributes;
use crate::runtime_helpers::{
    ArrayIndexedPublishDefaultDataArguments, ArrayIndexedPublishDefaultDataParameters,
    HelperParameters,
};
use values::PackedArrayWriteValue;

const PACKED_INDEX_LIMIT: i64 = 1 << 20;

impl FunctionBuilder<'_> {
    /// Packed entries are always configurable. Canonical missing indices are
    /// successful deletions too; named keys/proxies retain generic semantics.
    pub(crate) fn emit_packed_array_delete_property(
        &mut self,
        target: &ValueLocals,
        key: &PropertyKeyLocals,
        f: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let s = self.runtime_schema();
        let handled = s.reserve_i32_local(f);
        handled.set_constant(0, f);
        target.reference().load(f);
        f.instruction(&Instruction::RefTestNonNull(
            s.reference_type::<ArrayObject>(crate::gc_types::GcNullability::NonNullable)
                .heap_type,
        ));
        self.open_frame(ControlFrameKind::If, f);
        let array = s
            .reserve_gc_local(f)
            .initialize(target.cast_reference::<ArrayObject>(s, f), f);
        let storage = self.emit_array_index_storage(&array, f);
        s.array_storage_is_packed(&storage, f);
        self.open_frame(ControlFrameKind::If, f);
        let index32 = s.reserve_i32_local(f);
        let indexed = s.reserve_i32_local(f);
        self.emit_property_key_array_index(key, index32, indexed, f)?;
        indexed.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let index = s.reserve_i64_local(f);
        index32.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        index.store(f);
        let deleted = self.emit_packed_array_delete(&storage, index, f);
        deleted.load(f);
        handled.store(f);
        s.release_i32_local(deleted, f);
        s.release_i64_local(index, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(indexed, f);
        s.release_i32_local(index32, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        storage.clear(f);
        array.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(handled)
    }
    /// Ordinary Set can bypass descriptor/prototype work only for a present
    /// own packed data slot on the exact target/receiver reference.
    pub(crate) fn emit_packed_array_existing_data_write(
        &mut self,
        target: &ValueLocals,
        receiver: &ValueLocals,
        key: &PropertyKeyLocals,
        value: &ValueLocals,
        f: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let s = self.runtime_schema();
        let handled = s.reserve_i32_local(f);
        handled.set_constant(0, f);
        target.reference().load(f);
        f.instruction(&Instruction::RefTestNonNull(
            s.reference_type::<ArrayObject>(crate::gc_types::GcNullability::NonNullable)
                .heap_type,
        ));
        target.reference().load(f);
        receiver.reference().load(f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        let array = s
            .reserve_gc_local(f)
            .initialize(target.cast_reference::<ArrayObject>(s, f), f);
        let storage = self.emit_array_index_storage(&array, f);
        s.array_storage_is_packed(&storage, f);
        self.open_frame(ControlFrameKind::If, f);
        let index32 = s.reserve_i32_local(f);
        let indexed = s.reserve_i32_local(f);
        self.emit_property_key_array_index(key, index32, indexed, f)?;
        indexed.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let index = s.reserve_i64_local(f);
        index32.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        index.store(f);
        let found = s.reserve_i32_local(f);
        found.set_constant(0, f);
        self.emit_packed_array_present(&storage, index, found, f);
        found.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let published =
            self.emit_packed_array_write(&storage, index, PackedArrayWriteValue::Raw(value), f);
        published.load(f);
        handled.store(f);
        s.release_i32_local(published, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(found, f);
        s.release_i64_local(index, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(indexed, f);
        s.release_i32_local(index32, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        storage.clear(f);
        array.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(handled)
    }
    /// OrdinarySet(A, index, V, A) on a concrete packed Array with an array
    /// index below 2^32 - 1. A present element is writable default data, so
    /// it takes the value. An absent one has no own property, so the Set
    /// creates it on A when no prototype has the index (each Array
    /// prototype without indexed elements, each intrinsic layout without
    /// index keys, and each other ordinary prototype by lookup), with A
    /// extensible and, past its length, a writable "length" that then
    /// becomes index + 1: ArrayDefineOwnProperty's steps. Anything else
    /// branches to `general` before any effect.
    pub(in crate::objects) fn emit_packed_array_index_set_or_branch(
        &mut self,
        array: &GcLocal<ArrayObject>,
        index: I64Local,
        value: &ValueLocals,
        general: crate::emit::ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        s.array_storage_is_packed(array, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(general, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let length = s.reserve_i64_local(f);
        s.field(ArrayObjectSchema::LENGTH)
            .read(array, s, f)
            .store_i64(length, f);

        let absent = self.open_frame(ControlFrameKind::Block, f);
        // No own array index can be at or beyond the live length.
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(absent, f);
        let found = s.reserve_i32_local(f);
        found.set_constant(0, f);
        self.emit_packed_array_present(array, index, found, f);
        found.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(absent, f);
        s.release_i32_local(found, f);
        let published =
            self.emit_packed_array_write(array, index, PackedArrayWriteValue::Raw(value), f);
        published.load(f);
        f.instruction(&Instruction::I32Eqz);
        s.release_i32_local(published, f);
        self.emit_branch_if_to_target(general, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I64GeU);
        s.field(ArrayObjectSchema::LENGTH_WRITABLE)
            .read(array, s, f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        self.emit_branch_if_to_target(general, f);
        let header = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::OBJECT)
                .read(array, s, f)
                .reference(),
            f,
        );
        s.field(OrdinaryObjectSchema::EXTENSIBLE)
            .read(&header, s, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(general, f);
        let end = s.reserve_i64_local(f);
        index.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        end.store(f);

        let publish = self.open_frame(ControlFrameKind::Block, f);
        let walk = self.open_frame(ControlFrameKind::Block, f);
        // A dense packed array with its protected prototype can append
        // directly. Growth or promotion still uses the shared publication.
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I64Eq);
        s.field(ArrayObjectSchema::COUNT).read(array, s, f);
        length.load(f);
        f.instruction(&Instruction::I64Eq);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(walk, f);
        let prototype = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(&header, s, f)
                .reference(),
            f,
        );
        header.clear(f);
        self.emit_array_prototype_chain_without_indices_or_branch(&prototype, walk, f);
        prototype.clear(f);
        self.emit_packed_append_within_capacity_or_branch(array, index, value, publish, f);
        s.field(ArrayObjectSchema::COUNT)
            .write(array, GcOperand::i64_local(end), s, f);
        s.field(ArrayObjectSchema::LENGTH)
            .write(array, GcOperand::i64_local(end), s, f);
        self.emit_branch_to_target(done, f);

        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let permitted = self.emit_packed_push_prototypes_permit_append(array, index, end, f)?;
        permitted.load(f);
        f.instruction(&Instruction::I32Eqz);
        s.release_i32_local(permitted, f);
        self.emit_branch_if_to_target(general, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        self.emit_array_indexed_publish_default_data(array, index, value, f)?;
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I64GeU);
        f.instruction(&Instruction::If(BlockType::Empty));
        s.field(ArrayObjectSchema::LENGTH)
            .write(array, GcOperand::i64_local(end), s, f);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i64_local(end, f);
        s.release_i64_local(length, f);
        Ok(())
    }

    /// Fast path for `Array.prototype.fill(value, start, end)` on a packed
    /// `ArrayObject` with `start < end`. Branches to `general` without
    /// mutating the receiver whenever the write needs descriptor storage,
    /// length growth, prototype lookup on a holey array, or partial-range
    /// promotion/reallocation.
    pub(crate) fn emit_packed_array_fill_or_branch(
        &mut self,
        receiver: &ValueLocals,
        start: I64Local,
        end: I64Local,
        value: &ValueLocals,
        general: crate::emit::ControlTarget,
        f: &mut Function,
    ) {
        const PACKED_FILL_MAX_ELEMENTS: i64 = 1 << 24;
        let s = self.runtime_schema();
        let array = s.reserve_gc_local(f).initialize(
            receiver.sealed_reference_or_branch::<ArrayObject>(
                s,
                self.local_branch_label(general),
                f,
            ),
            f,
        );
        s.array_storage_is_packed(&array, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(general, f);
        let live_length = s.reserve_i64_local(f);
        let count = s.reserve_i64_local(f);
        s.field(ArrayObjectSchema::LENGTH)
            .read(&array, s, f)
            .store_i64(live_length, f);
        end.load(f);
        live_length.load(f);
        f.instruction(&Instruction::I64GtU);
        self.emit_branch_if_to_target(general, f);
        s.field(ArrayObjectSchema::COUNT)
            .read(&array, s, f)
            .store_i64(count, f);

        let done = self.open_frame(ControlFrameKind::Block, f);

        // Dense packed arrays (`count == live_length`): every index in
        // `[start, end)` is already an own writable default data property, so
        // Set neither consults the prototype chain nor checks extensibility
        // and leaves COUNT unchanged.
        count.load(f);
        live_length.load(f);
        f.instruction(&Instruction::I64Eq);
        self.open_frame(ControlFrameKind::If, f);
        s.array_storage_mode_is(&array, ArrayIndexedStorageMode::PackedValues, f);
        self.open_frame(ControlFrameKind::If, f);
        let values = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::VALUES)
                .read(&array, s, f)
                .reference()
                .require_non_null(f),
            f,
        );
        end.load(f);
        s.array_type::<PackedValueTable>().length(&values, s, f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64GtU);
        self.emit_branch_if_to_target(general, f);
        let start32 = s.reserve_i32_local(f);
        let fill_len = s.reserve_i32_local(f);
        start.load(f);
        f.instruction(&Instruction::I32WrapI64);
        start32.store(f);
        end.load(f);
        start.load(f);
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::I32WrapI64);
        fill_len.store(f);
        let packed = self.emit_packed_value_for_store(value, f);
        s.array_type::<PackedValueTable>().fill_range(
            &values,
            start32,
            GcOperand::eq_reference(&packed),
            fill_len,
            s,
            f,
        );
        packed.release(f);
        s.release_i32_local(fill_len, f);
        s.release_i32_local(start32, f);
        values.clear(f);
        self.emit_branch_to_target(done, f);
        f.instruction(&Instruction::Else);
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        let numbers = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBERS)
                .read(&array, s, f)
                .reference(),
            f,
        );
        end.load(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64GtU);
        self.emit_branch_if_to_target(general, f);
        let start32 = s.reserve_i32_local(f);
        let fill_len = s.reserve_i32_local(f);
        start.load(f);
        f.instruction(&Instruction::I32WrapI64);
        start32.store(f);
        end.load(f);
        start.load(f);
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::I32WrapI64);
        fill_len.store(f);
        s.array_type::<NumberBitsI64Array>().fill_range(
            &numbers,
            start32,
            GcOperand::i64_local(value.scalar()),
            fill_len,
            s,
            f,
        );
        s.release_i32_local(fill_len, f);
        s.release_i32_local(start32, f);
        numbers.clear(f);
        self.emit_branch_to_target(done, f);
        f.instruction(&Instruction::Else);
        // Non-Number fill over the entire dense PackedNumbers array replaces
        // the backing with one packed eqref value.
        start.load(f);
        f.instruction(&Instruction::I64Eqz);
        end.load(f);
        live_length.load(f);
        f.instruction(&Instruction::I64Eq);
        f.instruction(&Instruction::I32And);
        end.load(f);
        f.instruction(&Instruction::I64Const(PACKED_FILL_MAX_ELEMENTS));
        f.instruction(&Instruction::I64LeU);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(general, f);
        self.emit_packed_array_replace_prefix_with_values(&array, end, value, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        // Holey or empty packed array (`count < live_length`): filling any
        // hole requires an extensible receiver and an index-free prototype
        // chain.
        let header = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::OBJECT)
                .read(&array, s, f)
                .reference(),
            f,
        );
        s.field(OrdinaryObjectSchema::EXTENSIBLE)
            .read(&header, s, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(general, f);
        let prototype = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(&header, s, f)
                .reference(),
            f,
        );
        header.clear(f);
        self.emit_array_prototype_chain_without_indices_or_branch(&prototype, general, f);
        prototype.clear(f);

        // Empty-array prefix (`start == 0 && count == 0`) or full-array fill
        // on a holey array (`start == 0 && end == live_length`) leaves exact
        // occupancy `COUNT = end`.
        start.load(f);
        f.instruction(&Instruction::I64Eqz);
        count.load(f);
        f.instruction(&Instruction::I64Eqz);
        end.load(f);
        live_length.load(f);
        f.instruction(&Instruction::I64Eq);
        f.instruction(&Instruction::I32Or);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        // When `count > 0` (so `end == live_length`), fill existing capacity
        // in place whenever the backing already fits and matches value type.
        count.load(f);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        s.array_storage_mode_is(&array, ArrayIndexedStorageMode::PackedValues, f);
        self.open_frame(ControlFrameKind::If, f);
        let values = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::VALUES)
                .read(&array, s, f)
                .reference()
                .require_non_null(f),
            f,
        );
        end.load(f);
        s.array_type::<PackedValueTable>().length(&values, s, f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64LeU);
        self.open_frame(ControlFrameKind::If, f);
        let fill_len = s.reserve_i32_local(f);
        end.load(f);
        f.instruction(&Instruction::I32WrapI64);
        fill_len.store(f);
        let packed = self.emit_packed_value_for_store(value, f);
        s.array_type::<PackedValueTable>().fill_range(
            &values,
            GcIndex::Constant(0),
            GcOperand::eq_reference(&packed),
            fill_len,
            s,
            f,
        );
        s.field(ArrayObjectSchema::COUNT)
            .write(&array, GcOperand::i64_local(end), s, f);
        packed.release(f);
        s.release_i32_local(fill_len, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        values.clear(f);
        f.instruction(&Instruction::Else);
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        let (numbers, presence) = self.packed_backings(&array, f);
        end.load(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64LeU);
        self.open_frame(ControlFrameKind::If, f);
        let fill_len = s.reserve_i32_local(f);
        end.load(f);
        f.instruction(&Instruction::I32WrapI64);
        fill_len.store(f);
        s.array_type::<NumberBitsI64Array>().fill_range(
            &numbers,
            GcIndex::Constant(0),
            GcOperand::i64_local(value.scalar()),
            fill_len,
            s,
            f,
        );
        self.emit_packed_presence_fill_prefix(&presence, fill_len, f);
        s.field(ArrayObjectSchema::COUNT)
            .write(&array, GcOperand::i64_local(end), s, f);
        s.release_i32_local(fill_len, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        presence.clear(f);
        numbers.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        // Allocate a fresh packed backing covering `[0, end)`.
        end.load(f);
        f.instruction(&Instruction::I64Const(PACKED_FILL_MAX_ELEMENTS));
        f.instruction(&Instruction::I64GtU);
        self.emit_branch_if_to_target(general, f);
        self.emit_packed_array_replace_prefix(&array, end, value, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        // Partial-range fill on a holey `PackedNumbers` array within existing
        // capacity: bulk-fill `NUMBERS[start..end]` and update the presence
        // bitset and `COUNT`.
        s.array_storage_mode_is(&array, ArrayIndexedStorageMode::PackedNumbers, f);
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(general, f);
        let (numbers, presence) = self.packed_backings(&array, f);
        end.load(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64GtU);
        self.emit_branch_if_to_target(general, f);
        let start32 = s.reserve_i32_local(f);
        let end32 = s.reserve_i32_local(f);
        let fill_len = s.reserve_i32_local(f);
        start.load(f);
        f.instruction(&Instruction::I32WrapI64);
        start32.store(f);
        end.load(f);
        f.instruction(&Instruction::I32WrapI64);
        end32.store(f);
        end32.load(f);
        start32.load(f);
        f.instruction(&Instruction::I32Sub);
        fill_len.store(f);
        s.array_type::<NumberBitsI64Array>().fill_range(
            &numbers,
            start32,
            GcOperand::i64_local(value.scalar()),
            fill_len,
            s,
            f,
        );
        self.emit_packed_presence_fill_range(&presence, start32, end32, count, f);
        s.field(ArrayObjectSchema::COUNT)
            .write(&array, GcOperand::i64_local(count), s, f);
        s.release_i32_local(fill_len, f);
        s.release_i32_local(end32, f);
        s.release_i32_local(start32, f);
        presence.clear(f);
        numbers.clear(f);

        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i64_local(count, f);
        s.release_i64_local(live_length, f);
        array.clear(f);
    }

    /// Replaces `array`'s backing with a packed backing covering `[0, end)`
    /// (`1 <= end <= PACKED_FILL_MAX_ELEMENTS`). Numbers within
    /// `PACKED_INDEX_LIMIT` stay unboxed in `PackedNumbers`; other values or
    /// larger fills store one packed `eqref` in `PackedValues`.
    fn emit_packed_array_replace_prefix(
        &mut self,
        array: &GcLocal<ArrayObject>,
        end: I64Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        f.instruction(&Instruction::I32Eq);
        end.load(f);
        f.instruction(&Instruction::I64Const(PACKED_INDEX_LIMIT));
        f.instruction(&Instruction::I64LeU);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        let fill_len = s.reserve_i32_local(f);
        let capacity = s.reserve_i32_local(f);
        let words = s.reserve_i32_local(f);
        end.load(f);
        f.instruction(&Instruction::I32WrapI64);
        fill_len.store(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Const(32));
        fill_len.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Clz);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Shl);
        capacity.store(f);
        capacity.load(f);
        f.instruction(&Instruction::I32Const(63));
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        words.store(f);
        let numbers = s.reserve_gc_local(f).initialize(
            s.array_type::<NumberBitsI64Array>().filled(
                GcOperand::i64_local(value.scalar()),
                capacity,
                f,
            ),
            f,
        );
        let presence = s.reserve_gc_local(f).initialize(
            s.array_type::<NumberPresenceU64Array>()
                .filled(GcOperand::i64(0), words, f),
            f,
        );
        self.emit_packed_presence_fill_prefix(&presence, fill_len, f);
        s.field(ArrayObjectSchema::VALUES)
            .write(array, GcOperand::null(s), s, f);
        s.field(ArrayObjectSchema::NUMBERS)
            .write(array, GcOperand::reference(&numbers, s), s, f);
        s.field(ArrayObjectSchema::NUMBER_PRESENT).write(
            array,
            GcOperand::reference(&presence, s),
            s,
            f,
        );
        s.field(ArrayObjectSchema::COUNT)
            .write(array, GcOperand::i64_local(end), s, f);
        s.set_array_storage_mode(array, ArrayIndexedStorageMode::PackedNumbers, f);
        presence.clear(f);
        numbers.clear(f);
        s.release_i32_local(words, f);
        s.release_i32_local(capacity, f);
        s.release_i32_local(fill_len, f);
        f.instruction(&Instruction::Else);
        self.emit_packed_array_replace_prefix_with_values(array, end, value, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    /// Replaces `array`'s backing with a `PackedValueTable` whose `[0, end)`
    /// slots hold one packed `eqref` value and sets `COUNT = end`.
    /// Lengths within `PACKED_INDEX_LIMIT` keep power-of-two capacity; larger
    /// fills allocate exact capacity.
    fn emit_packed_array_replace_prefix_with_values(
        &mut self,
        array: &GcLocal<ArrayObject>,
        end: I64Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let packed = self.emit_packed_value_for_store(value, f);
        let fill_len = s.reserve_i32_local(f);
        end.load(f);
        f.instruction(&Instruction::I32WrapI64);
        fill_len.store(f);
        let built = self.open_reference_block(s, f);
        end.load(f);
        f.instruction(&Instruction::I64Const(PACKED_INDEX_LIMIT));
        f.instruction(&Instruction::I64LeU);
        self.open_frame(ControlFrameKind::If, f);
        let capacity = s.reserve_i32_local(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Const(32));
        fill_len.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Clz);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Shl);
        capacity.store(f);
        fill_len.load(f);
        capacity.load(f);
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        built.branch_with(
            s.array_type::<PackedValueTable>().filled(
                GcOperand::eq_reference(&packed),
                capacity,
                f,
            ),
            f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let table = s.reserve_gc_local(f).initialize(
            s.array_type::<PackedValueTable>()
                .filled(GcOperand::null_eq(), capacity, f),
            f,
        );
        s.array_type::<PackedValueTable>().fill_range(
            &table,
            GcIndex::Constant(0),
            GcOperand::eq_reference(&packed),
            fill_len,
            s,
            f,
        );
        let finished = table.load(s, f);
        table.clear(f);
        s.release_i32_local(capacity, f);
        built.branch_with(finished, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        built.branch_with(
            s.array_type::<PackedValueTable>().filled(
                GcOperand::eq_reference(&packed),
                fill_len,
                f,
            ),
            f,
        );
        let values = s.reserve_gc_local(f).initialize(built.close(f), f);
        self.pop_control(ControlFrameKind::Block);
        s.release_i32_local(fill_len, f);
        packed.release(f);
        self.clear_packed_backings(array, f);
        s.field(ArrayObjectSchema::VALUES).write(
            array,
            GcOperand::nullable_reference(&values, s),
            s,
            f,
        );
        s.field(ArrayObjectSchema::COUNT)
            .write(array, GcOperand::i64_local(end), s, f);
        s.set_array_storage_mode(array, ArrayIndexedStorageMode::PackedValues, f);
        values.clear(f);
    }

    /// Marks `[0, end)` present in `presence` when no bits at or beyond `end`
    /// can be set (either freshly zeroed or `end == live_length`).
    fn emit_packed_presence_fill_prefix(
        &mut self,
        presence: &GcLocal<NumberPresenceU64Array>,
        end: I32Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let whole_words = s.reserve_i32_local(f);
        end.load(f);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        whole_words.store(f);
        whole_words.load(f);
        self.open_frame(ControlFrameKind::If, f);
        s.array_type::<NumberPresenceU64Array>().fill_range(
            presence,
            GcIndex::Constant(0),
            GcOperand::i64(-1),
            whole_words,
            s,
            f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        end.load(f);
        f.instruction(&Instruction::I32Const(63));
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        let tail = s.reserve_i64_local(f);
        f.instruction(&Instruction::I64Const(1));
        end.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Shl);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Sub);
        tail.store(f);
        s.array_type::<NumberPresenceU64Array>().write(
            presence,
            whole_words,
            GcOperand::i64_local(tail),
            s,
            f,
        );
        s.release_i64_local(tail, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(whole_words, f);
    }

    /// Sets presence bits `[start, end)` (`0 <= start < end <= capacity`) in
    /// `presence`, adding the number of newly set bits to `count`.
    fn emit_packed_presence_fill_range(
        &mut self,
        presence: &GcLocal<NumberPresenceU64Array>,
        start: I32Local,
        end: I32Local,
        count: I64Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let first_word = s.reserve_i32_local(f);
        let last = s.reserve_i32_local(f);
        let last_word = s.reserve_i32_local(f);
        let start_mask = s.reserve_i64_local(f);
        let end_mask = s.reserve_i64_local(f);
        let old = s.reserve_i64_local(f);
        let mask = s.reserve_i64_local(f);

        start.load(f);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        first_word.store(f);

        end.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        last.store(f);
        last.load(f);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        last_word.store(f);

        // `start_mask` has bits `(start & 63)..64` set (Wasm shifts mod 64).
        f.instruction(&Instruction::I64Const(-1));
        start.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Shl);
        start_mask.store(f);

        // `end_mask` has bits `0..=(last & 63)` set.
        f.instruction(&Instruction::I64Const(-1));
        f.instruction(&Instruction::I64Const(63));
        last.load(f);
        f.instruction(&Instruction::I32Const(63));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::I64ShrU);
        end_mask.store(f);

        first_word.load(f);
        last_word.load(f);
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        start_mask.load(f);
        end_mask.load(f);
        f.instruction(&Instruction::I64And);
        mask.store(f);
        s.array_type::<NumberPresenceU64Array>()
            .read(presence, first_word, s, f)
            .store_i64(old, f);
        count.load(f);
        mask.load(f);
        old.load(f);
        f.instruction(&Instruction::I64Const(-1));
        f.instruction(&Instruction::I64Xor);
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Popcnt);
        f.instruction(&Instruction::I64Add);
        count.store(f);
        old.load(f);
        mask.load(f);
        f.instruction(&Instruction::I64Or);
        old.store(f);
        s.array_type::<NumberPresenceU64Array>().write(
            presence,
            first_word,
            GcOperand::i64_local(old),
            s,
            f,
        );
        f.instruction(&Instruction::Else);
        // Head word.
        s.array_type::<NumberPresenceU64Array>()
            .read(presence, first_word, s, f)
            .store_i64(old, f);
        count.load(f);
        start_mask.load(f);
        old.load(f);
        f.instruction(&Instruction::I64Const(-1));
        f.instruction(&Instruction::I64Xor);
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Popcnt);
        f.instruction(&Instruction::I64Add);
        count.store(f);
        old.load(f);
        start_mask.load(f);
        f.instruction(&Instruction::I64Or);
        old.store(f);
        s.array_type::<NumberPresenceU64Array>().write(
            presence,
            first_word,
            GcOperand::i64_local(old),
            s,
            f,
        );

        // Interior full words `(first_word + 1)..last_word`.
        let mid_start = s.reserve_i32_local(f);
        let mid_count = s.reserve_i32_local(f);
        first_word.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        mid_start.store(f);
        last_word.load(f);
        mid_start.load(f);
        f.instruction(&Instruction::I32Sub);
        mid_count.store(f);
        mid_count.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let cursor = s.reserve_i32_local(f);
        mid_start.load(f);
        cursor.store(f);
        let mid_done = self.open_frame(ControlFrameKind::Block, f);
        let mid_next = self.open_frame(ControlFrameKind::Loop, f);
        cursor.load(f);
        last_word.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(mid_done, f);
        s.array_type::<NumberPresenceU64Array>()
            .read(presence, cursor, s, f)
            .store_i64(old, f);
        count.load(f);
        old.load(f);
        f.instruction(&Instruction::I64Const(-1));
        f.instruction(&Instruction::I64Xor);
        f.instruction(&Instruction::I64Popcnt);
        f.instruction(&Instruction::I64Add);
        count.store(f);
        cursor.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        cursor.store(f);
        self.emit_branch_to_target(mid_next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(cursor, f);
        s.array_type::<NumberPresenceU64Array>().fill_range(
            presence,
            mid_start,
            GcOperand::i64(-1),
            mid_count,
            s,
            f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(mid_count, f);
        s.release_i32_local(mid_start, f);

        // Tail word.
        s.array_type::<NumberPresenceU64Array>()
            .read(presence, last_word, s, f)
            .store_i64(old, f);
        count.load(f);
        end_mask.load(f);
        old.load(f);
        f.instruction(&Instruction::I64Const(-1));
        f.instruction(&Instruction::I64Xor);
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Popcnt);
        f.instruction(&Instruction::I64Add);
        count.store(f);
        old.load(f);
        end_mask.load(f);
        f.instruction(&Instruction::I64Or);
        old.store(f);
        s.array_type::<NumberPresenceU64Array>().write(
            presence,
            last_word,
            GcOperand::i64_local(old),
            s,
            f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        for local in [mask, old, end_mask, start_mask] {
            s.release_i64_local(local, f);
        }
        for local in [last_word, last, first_word] {
            s.release_i32_local(local, f);
        }
    }

    /// Appends to a result whose existing elements form a dense prefix.
    /// The caller proves an array index and owns length publication.
    pub(crate) fn emit_dense_packed_value_append_or_branch(
        &mut self,
        array: &GcLocal<ArrayObject>,
        index: I64Local,
        value: &ValueLocals,
        fallback: crate::emit::ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        s.array_storage_mode_is(array, ArrayIndexedStorageMode::PackedValues, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, f);
        s.field(ArrayObjectSchema::COUNT).read(array, s, f);
        index.load(f);
        f.instruction(&Instruction::I64Ne);
        self.emit_branch_if_to_target(fallback, f);
        let slot = s.reserve_i32_local(f);
        index.load(f);
        f.instruction(&Instruction::I32WrapI64);
        slot.store(f);
        self.emit_packed_value_store_within_capacity_or_branch(array, slot, value, fallback, f);
        s.release_i32_local(slot, f);
        let end = s.reserve_i64_local(f);
        index.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        end.store(f);
        s.field(ArrayObjectSchema::COUNT)
            .write(array, GcOperand::i64_local(end), s, f);
        s.release_i64_local(end, f);
    }

    fn emit_packed_value_store_within_capacity_or_branch(
        &mut self,
        array: &GcLocal<ArrayObject>,
        slot: I32Local,
        value: &ValueLocals,
        publish: crate::emit::ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let values = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::VALUES)
                .read(array, s, f)
                .reference()
                .require_non_null(f),
            f,
        );
        slot.load(f);
        s.array_type::<PackedValueTable>().length(&values, s, f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(publish, f);
        let packed = self.emit_packed_value_for_store(value, f);
        s.array_type::<PackedValueTable>().write(
            &values,
            slot,
            GcOperand::eq_reference(&packed),
            s,
            f,
        );
        packed.release(f);
        values.clear(f);
    }

    /// The caller has proved that index is the first unoccupied slot and
    /// owns publication of length and count after the store.
    fn emit_packed_append_within_capacity_or_branch(
        &mut self,
        array: &GcLocal<ArrayObject>,
        index: I64Local,
        value: &ValueLocals,
        publish: crate::emit::ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let slot = s.reserve_i32_local(f);
        index.load(f);
        f.instruction(&Instruction::I32WrapI64);
        slot.store(f);
        s.array_storage_mode_is(array, ArrayIndexedStorageMode::PackedValues, f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_packed_value_store_within_capacity_or_branch(array, slot, value, publish, f);
        f.instruction(&Instruction::Else);
        // The packed admission left only PackedNumbers. Changing its value
        // type requires the existing promotion path.
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(publish, f);
        let (numbers, presence) = self.packed_backings(array, f);
        slot.load(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(publish, f);
        let word = s.reserve_i32_local(f);
        let mask = s.reserve_i64_local(f);
        let bits = s.reserve_i64_local(f);
        self.packed_presence(&presence, slot, word, mask, bits, f);
        s.array_type::<NumberBitsI64Array>().write(
            &numbers,
            slot,
            GcOperand::i64_local(value.scalar()),
            s,
            f,
        );
        bits.load(f);
        mask.load(f);
        f.instruction(&Instruction::I64Or);
        bits.store(f);
        s.array_type::<NumberPresenceU64Array>().write(
            &presence,
            word,
            GcOperand::i64_local(bits),
            s,
            f,
        );
        s.release_i64_local(bits, f);
        s.release_i64_local(mask, f);
        s.release_i32_local(word, f);
        presence.clear(f);
        numbers.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(slot, f);
    }

    fn packed_backings(
        &self,
        storage: &GcLocal<ArrayObject>,
        f: &mut Function,
    ) -> (GcLocal<NumberBitsI64Array>, GcLocal<NumberPresenceU64Array>) {
        let s = self.runtime_schema();
        let numbers = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBERS)
                .read(storage, s, f)
                .reference(),
            f,
        );
        let presence = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBER_PRESENT)
                .read(storage, s, f)
                .reference(),
            f,
        );
        (numbers, presence)
    }

    /// Caller proves the index is in the Number backing's capacity. Presence
    /// words cover exactly ceil(capacity/64), including capacity below 64.
    fn packed_presence(
        &self,
        presence: &GcLocal<NumberPresenceU64Array>,
        index: I32Local,
        word: I32Local,
        mask: I64Local,
        bits: I64Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        index.load(f);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        word.store(f);
        f.instruction(&Instruction::I64Const(1));
        index.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Shl);
        mask.store(f);
        s.array_type::<NumberPresenceU64Array>()
            .read(presence, word, s, f)
            .store_i64(bits, f);
    }

    pub(super) fn emit_packed_array_value(
        &mut self,
        storage: &GcLocal<ArrayObject>,
        index: I64Local,
        output: &ValueLocals,
        found: I32Local,
        f: &mut Function,
    ) {
        self.emit_packed_array_probe(storage, index, Some(output), found, f);
    }

    pub(super) fn emit_packed_array_value_inline_fast(
        &mut self,
        storage: &GcLocal<ArrayObject>,
        index: I64Local,
        output: &ValueLocals,
        found: I32Local,
        f: &mut Function,
    ) {
        self.emit_packed_array_probe_inline_fast(storage, index, output, found, f);
    }

    pub(super) fn emit_packed_array_present(
        &mut self,
        storage: &GcLocal<ArrayObject>,
        index: I64Local,
        found: I32Local,
        f: &mut Function,
    ) {
        self.emit_packed_array_probe(storage, index, None, found, f);
    }

    fn emit_packed_number_probe(
        &mut self,
        storage: &GcLocal<ArrayObject>,
        index: I64Local,
        output: Option<&ValueLocals>,
        found: I32Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let (numbers, presence) = self.packed_backings(storage, f);
        index.load(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64LtU);
        self.open_frame(ControlFrameKind::If, f);
        let slot = s.reserve_i32_local(f);
        index.load(f);
        f.instruction(&Instruction::I32WrapI64);
        slot.store(f);
        let word = s.reserve_i32_local(f);
        let mask = s.reserve_i64_local(f);
        let bits = s.reserve_i64_local(f);
        self.packed_presence(&presence, slot, word, mask, bits, f);
        bits.load(f);
        mask.load(f);
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        if let Some(output) = output {
            s.array_type::<NumberBitsI64Array>()
                .read(&numbers, slot, s, f)
                .store_i64(bits, f);
            output.set_number(bits, f);
        }
        found.set_constant(1, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i64_local(bits, f);
        s.release_i64_local(mask, f);
        s.release_i32_local(word, f);
        s.release_i32_local(slot, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        presence.clear(f);
        numbers.clear(f);
    }

    /// The caller proved Number storage and a Number payload.
    fn emit_packed_number_write(
        &mut self,
        storage: &GcLocal<ArrayObject>,
        index: I64Local,
        bits: I64Local,
        handled: I32Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let (numbers, presence) = self.packed_backings(storage, f);
        let capacity = s.reserve_i32_local(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        capacity.store(f);
        let count = s.reserve_i64_local(f);
        s.field(ArrayObjectSchema::COUNT)
            .read(storage, s, f)
            .store_i64(count, f);
        // Existing capacity may retain holes; new capacity is occupancy driven
        // and bounded independently of Array.length and distant index values.
        self.emit_packed_capacity_admission(index, capacity, count, f);
        self.open_frame(ControlFrameKind::If, f);
        index.load(f);
        capacity.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64GeU);
        self.open_frame(ControlFrameKind::If, f);
        let grown = s.reserve_i32_local(f);
        capacity.load(f);
        grown.store(f);
        grown.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        grown.set_constant(4, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let ready = self.open_frame(ControlFrameKind::Block, f);
        let grow = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        grown.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64LtU);
        self.emit_branch_if_to_target(ready, f);
        grown.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Shl);
        grown.store(f);
        self.emit_branch_to_target(grow, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let new_numbers = s.reserve_gc_local(f).initialize(
            s.array_type::<NumberBitsI64Array>()
                .filled(GcOperand::i64(0), grown, f),
            f,
        );
        s.array_type::<NumberBitsI64Array>().copy_prefix_from(
            &new_numbers,
            &numbers,
            capacity,
            s,
            f,
        );
        let words = s.reserve_i32_local(f);
        grown.load(f);
        f.instruction(&Instruction::I32Const(63));
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        words.store(f);
        let new_presence = s.reserve_gc_local(f).initialize(
            s.array_type::<NumberPresenceU64Array>()
                .filled(GcOperand::i64(0), words, f),
            f,
        );
        s.array_type::<NumberPresenceU64Array>()
            .length(&presence, s, f);
        words.store(f);
        s.array_type::<NumberPresenceU64Array>().copy_prefix_from(
            &new_presence,
            &presence,
            words,
            s,
            f,
        );
        // Both complete allocations exist before publication. All old/new
        // backing references remain strong roots across the second allocation.
        s.field(ArrayObjectSchema::NUMBERS).write(
            storage,
            GcOperand::reference(&new_numbers, s),
            s,
            f,
        );
        s.field(ArrayObjectSchema::NUMBER_PRESENT).write(
            storage,
            GcOperand::reference(&new_presence, s),
            s,
            f,
        );
        numbers.replace(new_numbers.load(s, f), f);
        presence.replace(new_presence.load(s, f), f);
        new_presence.clear(f);
        new_numbers.clear(f);
        s.release_i32_local(words, f);
        s.release_i32_local(grown, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let slot = s.reserve_i32_local(f);
        index.load(f);
        f.instruction(&Instruction::I32WrapI64);
        slot.store(f);
        let word = s.reserve_i32_local(f);
        let mask = s.reserve_i64_local(f);
        let occupied = s.reserve_i64_local(f);
        self.packed_presence(&presence, slot, word, mask, occupied, f);
        occupied.load(f);
        mask.load(f);
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, f);
        count.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        count.store(f);
        s.field(ArrayObjectSchema::COUNT)
            .write(storage, GcOperand::i64_local(count), s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.array_type::<NumberBitsI64Array>().write(
            &numbers,
            slot,
            GcOperand::i64_local(bits),
            s,
            f,
        );
        occupied.load(f);
        mask.load(f);
        f.instruction(&Instruction::I64Or);
        occupied.store(f);
        s.array_type::<NumberPresenceU64Array>().write(
            &presence,
            word,
            GcOperand::i64_local(occupied),
            s,
            f,
        );
        handled.set_constant(1, f);
        s.release_i64_local(occupied, f);
        s.release_i64_local(mask, f);
        s.release_i32_local(word, f);
        s.release_i32_local(slot, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i64_local(count, f);
        s.release_i32_local(capacity, f);
        presence.clear(f);
        numbers.clear(f);
    }

    /// All descriptor consumers must call this before obtaining a reference.
    /// Returned descriptors therefore remain the actual mutable store owners.
    fn emit_materialize_packed_numbers(
        &mut self,
        storage: &GcLocal<ArrayObject>,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        s.array_storage_mode_is(storage, ArrayIndexedStorageMode::PackedNumbers, f);
        self.open_frame(ControlFrameKind::If, f);
        let (numbers, presence) = self.packed_backings(storage, f);
        let capacity = s.reserve_i32_local(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        capacity.store(f);
        let dense = s.reserve_gc_local(f).initialize(
            s.array_type::<IndexedTable>()
                .filled(GcOperand::null(s), capacity, f),
            f,
        );
        let slot = s.reserve_i32_local(f);
        slot.set_constant(0, f);
        let word = s.reserve_i32_local(f);
        let mask = s.reserve_i64_local(f);
        let bits = s.reserve_i64_local(f);
        let value = s.reserve_value_local(f);
        let undefined = s.reserve_value_local(f);
        undefined.set_undefined(f);
        let exit = self.open_frame(ControlFrameKind::Block, f);
        let repeat = self.open_frame(ControlFrameKind::Loop, f);
        slot.load(f);
        capacity.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(exit, f);
        self.packed_presence(&presence, slot, word, mask, bits, f);
        bits.load(f);
        mask.load(f);
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        s.array_type::<NumberBitsI64Array>()
            .read(&numbers, slot, s, f)
            .store_i64(bits, f);
        value.set_number(bits, f);
        let descriptor = self.emit_alloc_property_descriptor(
            StoredPropertyAttributes::Data {
                writable: true,
                enumerable: true,
                configurable: true,
            },
            &value,
            &undefined,
            &undefined,
            f,
        );
        s.array_type::<IndexedTable>().write(
            &dense,
            slot,
            GcOperand::nullable_reference(&descriptor, s),
            s,
            f,
        );
        descriptor.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        slot.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        slot.store(f);
        self.emit_branch_to_target(repeat, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // No allocation or user code occurs between these publication writes.
        s.field(ArrayObjectSchema::DENSE)
            .write(storage, GcOperand::reference(&dense, s), s, f);
        self.clear_packed_backings(storage, f);
        s.set_array_storage_mode(storage, ArrayIndexedStorageMode::DenseDescriptors, f);
        undefined.clear(f);
        value.clear(f);
        s.release_i64_local(bits, f);
        s.release_i64_local(mask, f);
        s.release_i32_local(word, f);
        s.release_i32_local(slot, f);
        s.release_i32_local(capacity, f);
        dense.clear(f);
        presence.clear(f);
        numbers.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    fn clear_packed_backings(&self, storage: &GcLocal<ArrayObject>, f: &mut Function) {
        let s = self.runtime_schema();
        let numbers = s.reserve_gc_local(f).initialize(s.empty_number_bits(f), f);
        let presence = s
            .reserve_gc_local(f)
            .initialize(s.empty_number_presence(f), f);
        s.field(ArrayObjectSchema::NUMBERS)
            .write(storage, GcOperand::reference(&numbers, s), s, f);
        s.field(ArrayObjectSchema::NUMBER_PRESENT).write(
            storage,
            GcOperand::reference(&presence, s),
            s,
            f,
        );
        s.field(ArrayObjectSchema::VALUES)
            .write(storage, GcOperand::null(s), s, f);
        presence.clear(f);
        numbers.clear(f);
    }

    pub(super) fn emit_packed_array_publish_descriptor(
        &mut self,
        storage: &GcLocal<ArrayObject>,
        index: I64Local,
        descriptor: &GcLocal<PropertyDescriptor>,
        f: &mut Function,
    ) -> I32Local {
        let s = self.runtime_schema();
        let handled = s.reserve_i32_local(f);
        handled.set_constant(0, f);
        s.array_storage_is_packed(storage, f);
        self.open_frame(ControlFrameKind::If, f);
        let flags = s.reserve_i32_local(f);
        s.field(PropertyDescriptorSchema::FLAGS)
            .read(descriptor, s, f)
            .store(flags, f);
        flags.load(f);
        f.instruction(&Instruction::I32Const(
            DescriptorMask::WRITABLE
                .union(DescriptorMask::ENUMERABLE)
                .union(DescriptorMask::CONFIGURABLE)
                .as_i32(),
        ));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        let stored = s.reserve_gc_local(f).initialize(
            s.field(PropertyDescriptorSchema::VALUE)
                .read(descriptor, s, f)
                .reference(),
            f,
        );
        // Growing default-data backing comes through this descriptor path.
        // Its immutable value edge can become the element directly.
        let boxed = self.open_reference_block(s, f);
        let recipe = self.open_frame(ControlFrameKind::Block, f);
        boxed.branch_with(
            stored.sealed_subtype_or_branch::<StoredValue>(s, self.local_branch_label(recipe), f),
            f,
        );
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        boxed.branch_with(
            s.helper_reference_on_stack(
                s.call_helper(
                    crate::runtime_helpers::PropertyValueResolveArguments::new(&stored),
                    self.runtime_helper_base()
                        .expect("packed descriptor publication requires runtime helpers"),
                    f,
                ),
            ),
            f,
        );
        let reuse = s.reserve_gc_local(f).initialize(boxed.close(f), f);
        self.pop_control(ControlFrameKind::Block);
        let published =
            self.emit_packed_array_write(storage, index, PackedArrayWriteValue::Stored(&reuse), f);
        published.load(f);
        handled.store(f);
        s.release_i32_local(published, f);
        reuse.clear(f);
        stored.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        handled.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_materialize_packed_array(storage, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(flags, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        handled
    }

    /// This method is for proven CreateDataProperty contexts, never ordinary
    /// Set on a missing index (which may invoke an inherited indexed setter).
    /// The producer retains its own length/extensibility/error ordering.
    pub(crate) fn emit_array_indexed_publish_default_data(
        &mut self,
        array: &GcLocal<ArrayObject>,
        index: I64Local,
        value: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        // Keep geometric growth/copy and cold descriptor publication in one
        // shared R body. Repeating that CFG for every short source Array can
        // otherwise overwhelm native compilation of the containing P body.
        s.call_helper(
            ArrayIndexedPublishDefaultDataArguments::new(array, index, value),
            self.runtime_helper_base()?,
            f,
        );
        Ok(())
    }

    pub(crate) fn compile_array_indexed_publish_default_data_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::ArrayIndexedPublishDefaultData);
        let p = self.helper_parameters::<ArrayIndexedPublishDefaultDataParameters>(&mut f);
        let s = self.runtime_schema();
        // This body is the publication of every literal element and append,
        // so it holds only the store that needs no copy. The descriptor
        // publication repeats the packed admission with growth and
        // promotion before it retires a packed backing.
        let handled =
            self.emit_packed_array_store_within_capacity(&p.array, p.index, &p.value, &mut f);
        handled.load(&mut f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, &mut f);
        let absent = s.reserve_value_local(&mut f);
        absent.set_undefined(&mut f);
        let descriptor = self.emit_alloc_property_descriptor(
            StoredPropertyAttributes::Data {
                writable: true,
                enumerable: true,
                configurable: true,
            },
            &p.value,
            &absent,
            &absent,
            &mut f,
        );
        self.emit_array_indexed_publish_descriptor(&p.array, p.index, &descriptor, &mut f)?;
        descriptor.clear(&mut f);
        absent.clear(&mut f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(handled, &mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    fn emit_packed_number_delete(
        &mut self,
        storage: &GcLocal<ArrayObject>,
        index: I64Local,
        f: &mut Function,
    ) -> I32Local {
        let s = self.runtime_schema();
        let handled = s.reserve_i32_local(f);
        s.array_storage_mode_is(storage, ArrayIndexedStorageMode::PackedNumbers, f);
        handled.store(f);
        handled.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let (numbers, presence) = self.packed_backings(storage, f);
        index.load(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64LtU);
        self.open_frame(ControlFrameKind::If, f);
        let slot = s.reserve_i32_local(f);
        index.load(f);
        f.instruction(&Instruction::I32WrapI64);
        slot.store(f);
        let word = s.reserve_i32_local(f);
        let mask = s.reserve_i64_local(f);
        let bits = s.reserve_i64_local(f);
        self.packed_presence(&presence, slot, word, mask, bits, f);
        bits.load(f);
        mask.load(f);
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        bits.load(f);
        mask.load(f);
        f.instruction(&Instruction::I64Const(-1));
        f.instruction(&Instruction::I64Xor);
        f.instruction(&Instruction::I64And);
        bits.store(f);
        s.array_type::<NumberPresenceU64Array>().write(
            &presence,
            word,
            GcOperand::i64_local(bits),
            s,
            f,
        );
        s.array_type::<NumberBitsI64Array>()
            .write(&numbers, slot, GcOperand::i64(0), s, f);
        s.field(ArrayObjectSchema::COUNT)
            .read(storage, s, f)
            .store_i64(bits, f);
        bits.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Sub);
        bits.store(f);
        s.field(ArrayObjectSchema::COUNT)
            .write(storage, GcOperand::i64_local(bits), s, f);
        bits.load(f);
        f.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, f);
        self.clear_packed_backings(storage, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i64_local(bits, f);
        s.release_i64_local(mask, f);
        s.release_i32_local(word, f);
        s.release_i32_local(slot, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        presence.clear(f);
        numbers.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        handled
    }

    fn emit_packed_number_keys(
        &mut self,
        storage: &GcLocal<ArrayObject>,
        keys: &ArrayIndexKeyConstruction,
        output: I32Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let (numbers, presence) = self.packed_backings(storage, f);
        let capacity = s.reserve_i32_local(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        capacity.store(f);
        let slot = s.reserve_i32_local(f);
        slot.set_constant(0, f);
        let index = s.reserve_i64_local(f);
        let word = s.reserve_i32_local(f);
        let mask = s.reserve_i64_local(f);
        let bits = s.reserve_i64_local(f);
        let exit = self.open_frame(ControlFrameKind::Block, f);
        let repeat = self.open_frame(ControlFrameKind::Loop, f);
        slot.load(f);
        capacity.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(exit, f);
        self.packed_presence(&presence, slot, word, mask, bits, f);
        bits.load(f);
        mask.load(f);
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        slot.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        index.store(f);
        keys.write(output, index, s, f);
        output.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        output.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        slot.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        slot.store(f);
        self.emit_branch_to_target(repeat, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        for local in [bits, mask, index] {
            s.release_i64_local(local, f);
        }
        for local in [word, slot, capacity] {
            s.release_i32_local(local, f);
        }
        presence.clear(f);
        numbers.clear(f);
    }
}

mod values;
