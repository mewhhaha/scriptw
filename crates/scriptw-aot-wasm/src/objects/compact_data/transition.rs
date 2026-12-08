//! Hidden-class transitions keep plain data adds compact.
//!
//! Only a complete default data definition (writable, enumerable and
//! configurable) of an absent non-index String key, on an extensible compact
//! object whose shape holds default data attributes, moves the object to the
//! canonical child shape. Every other definition leaves the object untouched
//! and reports itself unhandled, so the general [[DefineOwnProperty]] runs and
//! performs its existing dictionary promotion exactly where it did before.
use super::*;

/// Keys a shape may reach by transitions. Probes scan keys linearly, but a
/// prepared-hash mismatch rejects each other key without reading code units,
/// so a miss at this bound stays comparable to one dictionary insertion. It
/// matches the plain literal plan bound and admits constructors that assign a
/// few dozen fields; the next add promotes to a dictionary.
pub(crate) const MAX_COMPACT_SHAPE_KEYS: i32 = crate::SNAPSHOT_COMPACT_PROPERTY_LIMIT as i32;
/// Distinct one-key extensions one shape retains. Every fresh `{}` and `new F`
/// object shares the empty root, so its fan-out is the number of distinct first
/// keys. The bound keeps the linear transition scan short; a further new key
/// promotes that object instead. `COMPACT_SHAPE_BUDGET` bounds the whole graph.
const MAX_COMPACT_SHAPE_TRANSITIONS: i32 = 64;
const INITIAL_TRANSITION_CAPACITY: i32 = 4;
/// A growing object's SoA arrays carry spare slots, so its next adds publish
/// a new storage record over the same arrays instead of copying them.
const INITIAL_ARRAY_CAPACITY: i32 = 8;

pub(super) fn default_data_attributes() -> crate::heap::DescriptorWord {
    StoredPropertyAttributes::Data {
        writable: true,
        enumerable: true,
        configurable: true,
    }
    .descriptor_word()
}

impl FunctionBuilder<'_> {
    /// Offers a complete default data definition to the transition kernel.
    /// `None` means the descriptor can never qualify; otherwise the returned
    /// local is nonzero exactly when the kernel performed the definition.
    pub(in crate::objects) fn emit_try_compact_data_definition(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        key: &PropertyKeyLocals,
        descriptor: &WasmDescriptor<'_>,
        f: &mut Function,
    ) -> Result<Option<I32Local>, EmitError> {
        let fields = descriptor.as_partial();
        let Presence::Present(value) = &fields.value else {
            return Ok(None);
        };
        if !matches!(fields.get, Presence::Absent) || !matches!(fields.set, Presence::Absent) {
            return Ok(None);
        }
        let mut runtime = Vec::new();
        for flag in [&fields.writable, &fields.enumerable, &fields.configurable] {
            match flag {
                Presence::Present(DescriptorFlag::Known(true)) => {}
                Presence::Present(DescriptorFlag::BooleanPayload(local)) => runtime.push(*local),
                _ => return Ok(None),
            }
        }
        let schema = self.runtime_schema();
        let handled = schema.reserve_i32_local(f);
        handled.set_constant(0, f);
        if !runtime.is_empty() {
            f.instruction(&Instruction::I32Const(0));
            for flag in &runtime {
                flag.load(f);
                f.instruction(&Instruction::I32Eqz);
                f.instruction(&Instruction::I32Or);
            }
            f.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, f);
        }
        let called = self.emit_compact_data_define_call(object, key, value, f)?;
        called.load(f);
        handled.store(f);
        schema.release_i32_local(called, f);
        if !runtime.is_empty() {
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        Ok(Some(handled))
    }

    /// Defines `key` as a default data property holding `value` when the
    /// object is eligible; the returned local is zero, with no mutation,
    /// when the general algorithm must run instead.
    pub(in crate::objects) fn emit_compact_data_define_call(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        key: &PropertyKeyLocals,
        value: &ValueLocals,
        f: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let schema = self.runtime_schema();
        let handled = schema.reserve_i32_local(f);
        schema
            .call_helper(
                crate::runtime_helpers::CompactDataDefineArguments::new(object, key, value),
                self.runtime_helper_base()?,
                f,
            )
            .store(handled, f);
        Ok(handled)
    }

    pub(crate) fn compile_compact_data_define_helper(&mut self) -> Result<Function, EmitError> {
        let mut body = self.begin_helper_body(RuntimeHelperId::CompactDataDefine);
        let p = self
            .helper_parameters::<crate::runtime_helpers::CompactDataDefineParameters>(&mut body);
        let f = &mut body;
        let s = self.runtime_schema();
        let handled = s.reserve_i32_local(f);
        handled.set_constant(0, f);
        let maybe_shape = s
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize_null(s, f);
        let exit = self.open_frame(ControlFrameKind::Block, f);
        p.key.value().tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(exit, f);
        s.emit_ordinary_compact_shape(&p.object, &maybe_shape, f);
        maybe_shape.load(s, f).is_null(f);
        self.emit_branch_if_to_target(exit, f);
        let shape = s
            .reserve_gc_local(f)
            .initialize(maybe_shape.load(s, f).require_non_null(f), f);
        // Native metadata shapes carry other attributes; one word covers
        // every key, so only an all-default shape can take a default key.
        s.field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&shape, s, f);
        f.instruction(&Instruction::I32Const(default_data_attributes().as_i32()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(exit, f);
        let name = s
            .reserve_gc_local(f)
            .initialize(p.key.value().cast_reference::<StringValue>(s, f), f);
        let hash = s.reserve_i64_local(f);
        self.emit_string_key_hash(&name, hash, f);
        let slot = s.reserve_i32_local(f);
        let found = s.reserve_i32_local(f);
        self.emit_compact_shape_probe_prepared(&shape, &name, hash, slot, found, f);
        found.load(f);
        self.open_frame(ControlFrameKind::If, f);
        // The present property already has exactly these attributes, so the
        // complete definition replaces only its value.
        self.emit_compact_value_store(&p.object, slot, &p.value, f)?;
        handled.set_constant(1, f);
        self.emit_branch_to_target(exit, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.field(OrdinaryObjectSchema::EXTENSIBLE)
            .read(&p.object, s, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(exit, f);
        let keys = s.reserve_gc_local(f).initialize(
            s.field(CompactDataShapeSchema::KEYS)
                .read(&shape, s, f)
                .reference(),
            f,
        );
        let count = s.reserve_i32_local(f);
        s.array_type::<CompactShapeKeys>().length(&keys, s, f);
        count.store(f);
        let child = self.emit_compact_shape_child(&shape, &keys, count, &name, hash, &p.key, f)?;
        child.load(s, f).is_null(f);
        self.emit_branch_if_to_target(exit, f);
        let target = s
            .reserve_gc_local(f)
            .initialize(child.load(s, f).require_non_null(f), f);
        self.emit_compact_transition_with_shape(&p.object, &target, count, &p.value, f);
        handled.set_constant(1, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // These clears also run after a guard branch skipped initialization.
        target.clear(f);
        child.clear(f);
        s.release_i32_local(count, f);
        keys.clear(f);
        s.release_i32_local(found, f);
        s.release_i32_local(slot, f);
        s.release_i64_local(hash, f);
        name.clear(f);
        shape.clear(f);
        maybe_shape.clear(f);
        handled.load(f);
        s.release_i32_local(handled, f);
        p.release(f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(body))
    }

    /// The canonical child of `shape` for `name`, or null when a bound or an
    /// array-index key refuses it. Lookup is by key identity, then by equal
    /// contents, so objects built by the same adds share one shape.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_compact_shape_child(
        &mut self,
        shape: &GcLocal<CompactDataShape>,
        keys: &GcLocal<CompactShapeKeys>,
        count: I32Local,
        name: &GcLocal<StringValue>,
        hash: I64Local,
        key: &PropertyKeyLocals,
        f: &mut Function,
    ) -> Result<GcLocal<CompactDataShape, Nullable>, EmitError> {
        let s = self.runtime_schema();
        let table_type = s.array_type::<CompactShapeTable>();
        let child = s
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize_null(s, f);
        let table = s
            .reserve_gc_local::<CompactShapeTable, Nullable>(f)
            .initialize(
                s.field(CompactDataShapeSchema::TRANSITIONS)
                    .read(shape, s, f)
                    .reference(),
                f,
            );
        let used = s.reserve_i32_local(f);
        let capacity = s.reserve_i32_local(f);
        self.emit_compact_transition_scan(&table, count, name, hash, &child, used, capacity, f);

        child.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let refused = self.open_frame(ControlFrameKind::Block, f);
        count.load(f);
        f.instruction(&Instruction::I32Const(MAX_COMPACT_SHAPE_KEYS));
        f.instruction(&Instruction::I32GeU);
        used.load(f);
        f.instruction(&Instruction::I32Const(MAX_COMPACT_SHAPE_TRANSITIONS));
        f.instruction(&Instruction::I32GeU);
        f.instruction(&Instruction::I32Or);
        s.compact_shape_budget(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32LeS);
        f.instruction(&Instruction::I32Or);
        self.emit_branch_if_to_target(refused, f);
        // OwnPropertyKeys orders array indices numerically before other
        // Strings; those keys keep the dictionary that already orders them.
        let index = s.reserve_i32_local(f);
        let canonical = s.reserve_i32_local(f);
        self.emit_property_key_array_index(key, index, canonical, f)?;
        canonical.load(f);
        s.release_i32_local(canonical, f);
        s.release_i32_local(index, f);
        self.emit_branch_if_to_target(refused, f);
        let ordered = s.reserve_i32_local(f);
        s.field(CompactDataShapeSchema::OWN_KEYS_ORDERED)
            .read(shape, s, f)
            .store(ordered, f);
        let lacks_to_json = s.reserve_i32_local(f);
        s.field(CompactDataShapeSchema::LACKS_TO_JSON)
            .read(shape, s, f)
            .store(lacks_to_json, f);
        lacks_to_json.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let to_json = s
            .reserve_gc_local(f)
            .initialize(self.emit_interned_string_reference("toJSON", f)?, f);
        let is_to_json = s.reserve_i32_local(f);
        let no_fold = s.reserve_i32_local(f);
        no_fold.set_constant(0, f);
        self.emit_gc_string_equality(name, &to_json, no_fold, is_to_json, f);
        s.release_i32_local(no_fold, f);
        is_to_json.load(f);
        f.instruction(&Instruction::I32Eqz);
        lacks_to_json.store(f);
        s.release_i32_local(is_to_json, f);
        to_json.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let extended = s.compact_shape_keys_extended(s.reserve_gc_local(f), keys, count, name, f);
        // The caller admitted only an all-default parent; children inherit it.
        let fresh = s.reserve_gc_local(f).initialize(
            s.struct_type::<CompactDataShape>()
                .construct_with_key_cache(
                    (
                        GcOperand::reference(&extended, s),
                        GcOperand::descriptor_word(default_data_attributes()),
                        GcOperand::boolean_local(ordered),
                        GcOperand::boolean_local(lacks_to_json),
                        GcOperand::null(s),
                        GcOperand::null(s),
                        GcOperand::null(s),
                    ),
                    f,
                ),
            f,
        );
        s.release_i32_local(lacks_to_json, f);
        s.release_i32_local(ordered, f);
        extended.clear(f);
        s.spend_compact_shape_budget(f);
        // Publish the child in its parent's table, growing it geometrically.
        let length = s.reserve_i32_local(f);
        table.load(s, f).is_null(f);
        used.load(f);
        capacity.load(f);
        f.instruction(&Instruction::I32GeU);
        f.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, f);
        capacity.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Shl);
        length.store(f);
        length.load(f);
        f.instruction(&Instruction::I32Const(INITIAL_TRANSITION_CAPACITY));
        f.instruction(&Instruction::I32LtU);
        self.open_frame(ControlFrameKind::If, f);
        length.set_constant(INITIAL_TRANSITION_CAPACITY, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let grown = s
            .reserve_gc_local(f)
            .initialize(table_type.filled(GcOperand::null(s), length, f), f);
        table.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let previous = s
            .reserve_gc_local(f)
            .initialize(table.load(s, f).require_non_null(f), f);
        table_type.copy_prefix_from(&grown, &previous, used, s, f);
        previous.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.field(CompactDataShapeSchema::TRANSITIONS).write(
            shape,
            GcOperand::nullable_reference(&grown, s),
            s,
            f,
        );
        table.replace(grown.load(s, f).nullable(), f);
        grown.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(length, f);
        let published = s
            .reserve_gc_local(f)
            .initialize(table.load(s, f).require_non_null(f), f);
        table_type.write(
            &published,
            used,
            GcOperand::nullable_reference(&fresh, s),
            s,
            f,
        );
        published.clear(f);
        child.replace(fresh.load(s, f).nullable(), f);
        fresh.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(capacity, f);
        s.release_i32_local(used, f);
        table.clear(f);
        Ok(child)
    }

    /// The child of `shape`, which has `count` keys, already published for
    /// `name`, or null. Looking up creates and publishes nothing.
    pub(super) fn emit_compact_transition_lookup(
        &mut self,
        shape: &GcLocal<CompactDataShape>,
        count: I32Local,
        name: &GcLocal<StringValue>,
        hash: I64Local,
        f: &mut Function,
    ) -> GcLocal<CompactDataShape, Nullable> {
        let s = self.runtime_schema();
        let child = s
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize_null(s, f);
        let table = s
            .reserve_gc_local::<CompactShapeTable, Nullable>(f)
            .initialize(
                s.field(CompactDataShapeSchema::TRANSITIONS)
                    .read(shape, s, f)
                    .reference(),
                f,
            );
        let used = s.reserve_i32_local(f);
        let capacity = s.reserve_i32_local(f);
        self.emit_compact_transition_scan(&table, count, name, hash, &child, used, capacity, f);
        s.release_i32_local(capacity, f);
        s.release_i32_local(used, f);
        table.clear(f);
        child
    }

    /// Scans a parent's transition `table` for its child for `name` and
    /// leaves it, or null, in `child`. `used` ends at the first entry not
    /// scanned and `capacity` at the table length (both zero without one).
    #[allow(clippy::too_many_arguments)]
    fn emit_compact_transition_scan(
        &mut self,
        table: &GcLocal<CompactShapeTable, Nullable>,
        count: I32Local,
        name: &GcLocal<StringValue>,
        hash: I64Local,
        child: &GcLocal<CompactDataShape, Nullable>,
        used: I32Local,
        capacity: I32Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let table_type = s.array_type::<CompactShapeTable>();
        used.set_constant(0, f);
        capacity.set_constant(0, f);
        let scanned = self.open_frame(ControlFrameKind::Block, f);
        table.load(s, f).is_null(f);
        self.emit_branch_if_to_target(scanned, f);
        let present = s
            .reserve_gc_local(f)
            .initialize(table.load(s, f).require_non_null(f), f);
        table_type.length(&present, s, f);
        capacity.store(f);
        let scan = self.open_frame(ControlFrameKind::Loop, f);
        used.load(f);
        capacity.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(scanned, f);
        let entry = s
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize(table_type.read(&present, used, s, f).reference(), f);
        entry.load(s, f).is_null(f);
        self.emit_branch_if_to_target(scanned, f);
        let candidate = s
            .reserve_gc_local(f)
            .initialize(entry.load(s, f).require_non_null(f), f);
        let candidate_keys = s.reserve_gc_local(f).initialize(
            s.field(CompactDataShapeSchema::KEYS)
                .read(&candidate, s, f)
                .reference(),
            f,
        );
        // Every child extends this exact parent, so its new key is at `count`.
        let candidate_key = s.reserve_gc_local(f).initialize(
            s.array_type::<CompactShapeKeys>()
                .read(&candidate_keys, count, s, f)
                .reference(),
            f,
        );
        self.emit_compact_key_matches_i32(&candidate_key, name, hash, f);
        self.open_frame(ControlFrameKind::If, f);
        child.replace(candidate.load(s, f).nullable(), f);
        // The table is an unordered set of children, scanned from its start.
        // A found child changes places with the entry before it, so the
        // children that are asked for most are found soonest.
        used.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let before = s.reserve_i32_local(f);
        used.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        before.store(f);
        let earlier = s
            .reserve_gc_local::<CompactDataShape, Nullable>(f)
            .initialize(table_type.read(&present, before, s, f).reference(), f);
        table_type.write(&present, used, GcOperand::reference(&earlier, s), s, f);
        table_type.write(&present, before, GcOperand::reference(&entry, s), s, f);
        earlier.clear(f);
        s.release_i32_local(before, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_branch_to_target(scanned, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        used.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        used.store(f);
        self.emit_branch_to_target(scan, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        candidate_key.clear(f);
        candidate_keys.clear(f);
        candidate.clear(f);
        entry.clear(f);
        present.clear(f);
    }

    /// Transitions `object` from a compact shape of `count` keys to `child`
    /// (`count + 1` keys) with `value` stored at slot `count`:
    /// - `count < 4`: writes `SLOT[count]` and `INLINE_SHAPE = child` in place
    ///   with zero heap allocation.
    /// - `count == 4`: overflows inline `SLOT0..3` + `value` into a fresh
    ///   `PackedValueTable` (capacity 8) + `ArrayCompactDataStorage(child, values)`,
    ///   publishes `PROPERTIES`, and clears `INLINE_SHAPE` and `SLOT0..3`.
    /// - `count > 4`: appends into `ArrayCompactDataStorage.VALUES` (growing
    ///   geometrically when full) and publishes `ArrayCompactDataStorage(child, values)`.
    pub(super) fn emit_compact_transition_with_shape(
        &mut self,
        object: &GcLocal<OrdinaryObject>,
        child: &GcLocal<CompactDataShape>,
        count: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let packed = s.reserve_eqref_local(f);
        self.emit_pack_value_to_eqref(value, &packed, f);
        let values_type = s.array_type::<PackedValueTable>();

        count.load(f);
        f.instruction(&Instruction::I32Const(super::INLINE_COMPACT_FIELDS as i32));
        f.instruction(&Instruction::I32LtU);
        self.open_frame(ControlFrameKind::If, f);
        // Inline-compact in-place transition (0->1, 1->2, 2->3, 3->4): zero alloc!
        s.emit_ordinary_inline_slot_write_dynamic(object, count, &packed, f);
        s.field(OrdinaryObjectSchema::INLINE_SHAPE).write(
            object,
            GcOperand::nullable_reference(child, s),
            s,
            f,
        );
        f.instruction(&Instruction::Else);
        count.load(f);
        f.instruction(&Instruction::I32Const(super::INLINE_COMPACT_FIELDS as i32));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        // Overflow 4 -> 5: copy inline SLOT0..3 + packed into PackedValueTable(8).
        let capacity = s.reserve_i32_local(f);
        capacity.set_constant(INITIAL_ARRAY_CAPACITY, f);
        let values = s
            .reserve_gc_local(f)
            .initialize(values_type.filled(GcOperand::null_eq(), capacity, f), f);
        s.release_i32_local(capacity, f);
        let moved = s.reserve_eqref_local(f);
        for ordinal in 0..super::INLINE_COMPACT_FIELDS as u32 {
            s.emit_ordinary_inline_slot_read_const(object, ordinal, &moved, f);
            values_type.write(
                &values,
                GcIndex::Constant(ordinal),
                GcOperand::eq_reference(&moved),
                s,
                f,
            );
        }
        moved.release(f);
        values_type.write(
            &values,
            GcIndex::Constant(super::INLINE_COMPACT_FIELDS as u32),
            GcOperand::eq_reference(&packed),
            s,
            f,
        );
        let array = s.reserve_gc_local(f).initialize(
            s.struct_type::<ArrayCompactDataStorage>().construct(
                (
                    GcOperand::reference(child, s),
                    GcOperand::reference(&values, s),
                ),
                f,
            ),
            f,
        );
        self.emit_store_ordinary_properties(object, &array, f);
        s.emit_clear_ordinary_inline_slots(object, f);
        array.clear(f);
        values.clear(f);
        f.instruction(&Instruction::Else);
        // Out-of-line ArrayCompactDataStorage transition (>4 -> >5).
        let array = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROPERTIES)
                .read(object, s, f)
                .reference()
                .cast_subtype::<ArrayCompactDataStorage>(s, f),
            f,
        );
        let values = s.reserve_gc_local(f).initialize(
            s.field(ArrayCompactDataStorageSchema::VALUES)
                .read(&array, s, f)
                .reference(),
            f,
        );
        let target_values = s
            .reserve_gc_local::<PackedValueTable, NonNullable>(f)
            .initialize(values.load(s, f), f);
        count.load(f);
        values_type.length(&values, s, f);
        f.instruction(&Instruction::I32GeU);
        self.open_frame(ControlFrameKind::If, f);
        let new_capacity = s.reserve_i32_local(f);
        // count < MAX_COMPACT_SHAPE_KEYS, so doubling cannot wrap.
        count.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Shl);
        new_capacity.store(f);
        new_capacity.load(f);
        f.instruction(&Instruction::I32Const(INITIAL_ARRAY_CAPACITY));
        f.instruction(&Instruction::I32LtU);
        self.open_frame(ControlFrameKind::If, f);
        new_capacity.set_constant(INITIAL_ARRAY_CAPACITY, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        new_capacity.load(f);
        f.instruction(&Instruction::I32Const(MAX_COMPACT_SHAPE_KEYS));
        f.instruction(&Instruction::I32GtU);
        self.open_frame(ControlFrameKind::If, f);
        new_capacity.set_constant(MAX_COMPACT_SHAPE_KEYS, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let grown = s
            .reserve_gc_local(f)
            .initialize(values_type.filled(GcOperand::null_eq(), new_capacity, f), f);
        s.release_i32_local(new_capacity, f);
        values_type.copy_prefix_from(&grown, &values, count, s, f);
        target_values.replace(grown.load(s, f), f);
        grown.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        values_type.write(
            &target_values,
            count,
            GcOperand::eq_reference(&packed),
            s,
            f,
        );
        let next = s.reserve_gc_local(f).initialize(
            s.struct_type::<ArrayCompactDataStorage>().construct(
                (
                    GcOperand::reference(child, s),
                    GcOperand::reference(&target_values, s),
                ),
                f,
            ),
            f,
        );
        self.emit_store_ordinary_properties(object, &next, f);
        next.clear(f);
        target_values.clear(f);
        values.clear(f);
        array.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        packed.release(f);
    }
}
