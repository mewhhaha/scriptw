//! One live output cursor for packed Arrays and compact ordinary objects.
//! The fast loop calls no JavaScript. At an accessor, hole, changed compact
//! shape, or unsupported child, it publishes its cursor and completes just
//! that member. The continuation retains the fetched value or the exact
//! unread key, the parent's original extent, and the active ancestor path.
use super::*;
use crate::builtins::json::stringify::JSON_INITIAL_PATH_CAPACITY;

mod bounded;
mod flat_array;

struct JsonPrototypeWitnesses {
    object: GcLocal<OrdinaryObject, Nullable>,
    array: GcLocal<ArrayObject, Nullable>,
}

struct JsonTraversalParent {
    shape: GcLocal<CompactDataShape, Nullable>,
    extent: I32Local,
    next: I32Local,
}

struct JsonContainerSnapshot {
    // Null denotes an Array. Object shapes preserve the original key order
    // even if a descendant subsequently changes the object's properties.
    shape: GcLocal<CompactDataShape, Nullable>,
    storage: GcLocal<CompactDataStorage, Nullable>,
    array_values: GcLocal<PackedValueTable, Nullable>,
    extent: I32Local,
}

impl JsonContainerSnapshot {
    fn new(s: &RuntimeSchema, f: &mut Function) -> Self {
        Self {
            shape: s.reserve_gc_local(f).initialize_null(s, f),
            storage: s.reserve_gc_local(f).initialize_null(s, f),
            array_values: s.reserve_gc_local(f).initialize_null(s, f),
            extent: s.reserve_i32_local(f),
        }
    }

    fn copy_from(&self, other: &Self, s: &RuntimeSchema, f: &mut Function) {
        self.shape.replace(other.shape.load(s, f), f);
        self.storage.replace(other.storage.load(s, f), f);
        self.array_values.replace(other.array_values.load(s, f), f);
        other.extent.load(f);
        self.extent.store(f);
    }

    fn clear(self, s: &RuntimeSchema, f: &mut Function) {
        self.shape.clear(f);
        self.storage.clear(f);
        self.array_values.clear(f);
        s.release_i32_local(self.extent, f);
    }
}

impl FunctionBuilder<'_> {
    fn emit_json_packed_element(
        &mut self,
        snapshot: &JsonContainerSnapshot,
        index: I32Local,
        entry: &ValueLocals,
        missing_backing: ControlTarget,
        hole: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let values = s.reserve_gc_local(f).initialize(
            snapshot
                .array_values
                .non_null_or_branch(self.local_branch_label(missing_backing), f),
            f,
        );
        index.load(f);
        s.array_type::<PackedValueTable>().length(&values, s, f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(hole, f);
        let element = s.reserve_gc_local(f).initialize(
            s.array_type::<PackedValueTable>()
                .read(&values, index, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(hole), f),
            f,
        );
        s.struct_type::<StoredValue>()
            .read_into(&element, entry, s, f);
        element.clear(f);
        values.clear(f);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_json_plain_traversal_or_branch(
        &mut self,
        value: &ValueLocals,
        root_key: &ValueLocals,
        root_member: I32Local,
        context: &GcLocal<JsonStringifyContext>,
        indent: I64Local,
        decline: ControlTarget,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        self.emit_json_tag_test(value, WasmRuntimeValueTag::Array, f);
        self.emit_json_tag_test(value, WasmRuntimeValueTag::Object, f);
        f.instruction(&Instruction::I32Or);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        indent.load(f);
        f.instruction(&Instruction::I64Const(i64::from(
            JSON_INITIAL_PATH_CAPACITY,
        )));
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(decline, f);
        let prototypes = JsonPrototypeWitnesses {
            object: s.reserve_gc_local(f).initialize_null(s, f),
            array: s.reserve_gc_local(f).initialize_null(s, f),
        };
        self.emit_json_refresh_prototype_witnesses(context, &prototypes, f);
        let current = JsonContainerSnapshot::new(s, f);
        self.emit_json_capture_container(value, &prototypes, &current, decline, f);
        let candidate = JsonContainerSnapshot::new(s, f);
        let output_owner = s.reserve_gc_local(f).initialize(
            s.field(JsonStringifyContextSchema::OUTPUT)
                .read(context, s, f)
                .reference(),
            f,
        );
        let path = s.reserve_gc_local(f).initialize(
            s.field(JsonStringifyContextSchema::STACK)
                .read(context, s, f)
                .reference(),
            f,
        );
        let start_depth = s.reserve_i32_local(f);
        let depth = s.reserve_i32_local(f);
        indent.load(f);
        f.instruction(&Instruction::I32WrapI64);
        start_depth.store(f);
        start_depth.load(f);
        depth.store(f);
        // The guard above confines the walk to the context's preallocated
        // prefix. There is enough room to publish this entry without growth.
        self.emit_json_cycle_check(value, context, &path, depth, f)?;
        s.array_type::<JsonStringifyStack>().write(
            &path,
            depth,
            GcOperand::eq_reference(value.reference()),
            s,
            f,
        );
        self.emit_json_append_plain_member_prefix(
            root_key,
            root_member,
            &output_owner,
            overflow,
            f,
        );
        // A descent is admitted only when its child depth is below the path
        // capacity. Save the seven possible parent frames in Wasm locals.
        let continuations: [_; (JSON_INITIAL_PATH_CAPACITY - 1) as usize] =
            std::array::from_fn(|_| JsonTraversalParent {
                shape: s.reserve_gc_local(f).initialize_null(s, f),
                extent: s.reserve_i32_local(f),
                next: s.reserve_i32_local(f),
            });
        let container = s.reserve_value_local(f);
        container.copy_from(value, f);
        let entry = s.reserve_value_local(f);
        let key = s.reserve_value_local(f);
        let result = s.reserve_value_local(f);
        let index = s.reserve_i32_local(f);
        index.set_constant(0, f);
        let child_depth = s.reserve_i32_local(f);
        let emitted = s.reserve_i32_local(f);
        emitted.set_constant(0, f);
        let opening = s.reserve_i32_local(f);
        opening.set_constant(1, f);
        let complete = s.reserve_i32_local(f);
        complete.set_constant(0, f);
        let needs_get = s.reserve_i32_local(f);
        let fetched = s.reserve_i32_local(f);
        fetched.set_constant(0, f);

        let done = self.open_frame(ControlFrameKind::Block, f);
        let resume = self.open_frame(ControlFrameKind::Loop, f);
        let output = StringAccumulatorCursor::open(&output_owner, s, f);
        let suspended = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        opening.load(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_container_delimiter(
            &current,
            &output_owner,
            &output,
            b'[',
            b'{',
            overflow,
            f,
        );
        opening.set_constant(0, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        index.load(f);
        current.extent.load(f);
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_container_delimiter(
            &current,
            &output_owner,
            &output,
            b']',
            b'}',
            overflow,
            f,
        );
        complete.set_constant(1, f);
        depth.load(f);
        start_depth.load(f);
        f.instruction(&Instruction::I32Eq);
        self.emit_branch_if_to_target(suspended, f);
        complete.set_constant(0, f);
        depth.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        depth.store(f);
        s.array_type::<JsonStringifyStack>()
            .read(&path, depth, s, f)
            .store_eq(container.reference(), f);
        self.emit_json_parent_at_depth(&continuations, depth, f, |parent, f| {
            current.shape.replace(parent.shape.load(s, f), f);
            parent.extent.load(f);
            current.extent.store(f);
            parent.next.load(f);
            index.store(f);
        });
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Array as i32));
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Object as i32));
        current.shape.load(s, f).is_null(f);
        f.instruction(&Instruction::Select);
        container.tag().store(f);
        self.emit_json_refresh_container_storage(&container, &current, f);
        // The accepted child just appended a value for this member.
        emitted.set_constant(1, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        fetched.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        needs_get.set_constant(1, f);
        self.emit_json_traversal_member(&container, &current, index, &key, &entry, suspended, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        fetched.set_constant(0, f);
        needs_get.set_constant(0, f);

        let advance = self.open_frame(ControlFrameKind::Block, f);
        self.emit_json_tag_test(&entry, WasmRuntimeValueTag::Undefined, f);
        self.emit_json_tag_test(&entry, WasmRuntimeValueTag::Symbol, f);
        f.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, f);
        current.shape.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_array_separator(emitted, &output_owner, &output, overflow, f);
        output.push_literal(&output_owner, "null", overflow, s, f);
        emitted.set_constant(1, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_branch_to_target(advance, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        self.emit_json_serializable_primitive_i32(&entry, f);
        self.open_frame(ControlFrameKind::If, f);
        current.shape.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_array_separator(emitted, &output_owner, &output, overflow, f);
        f.instruction(&Instruction::Else);
        let name = s
            .reserve_gc_local(f)
            .initialize(key.cast_reference::<StringValue>(s, f), f);
        self.emit_json_quote_into_cursor(&output_owner, &output, &name, Some(emitted), overflow, f);
        name.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_json_serialize_primitive_into_cursor(
            &entry,
            &output_owner,
            &output,
            overflow,
            f,
        )?;
        emitted.set_constant(1, f);
        self.emit_branch_to_target(advance, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        // The ordinary serializer owns paths beyond the initial capacity.
        // The hot scan therefore compares at most seven active ancestors.
        Self::emit_json_next_i32(depth, child_depth, f);
        child_depth.load(f);
        f.instruction(&Instruction::I32Const(JSON_INITIAL_PATH_CAPACITY));
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(suspended, f);
        self.emit_json_capture_container(&entry, &prototypes, &candidate, suspended, f);
        self.emit_json_cycle_check(&entry, context, &path, child_depth, f)?;

        current.shape.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_array_separator(emitted, &output_owner, &output, overflow, f);
        f.instruction(&Instruction::Else);
        let name = s
            .reserve_gc_local(f)
            .initialize(key.cast_reference::<StringValue>(s, f), f);
        self.emit_json_quote_into_cursor(&output_owner, &output, &name, Some(emitted), overflow, f);
        name.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        let descend = self.open_frame(ControlFrameKind::Block, f);
        let flat = self.open_frame(ControlFrameKind::Block, f);
        let compact = self.open_frame(ControlFrameKind::Block, f);
        self.emit_json_flat_value_array_or_branch(
            &candidate,
            &output_owner,
            &output,
            compact,
            descend,
            overflow,
            f,
        )?;
        self.emit_branch_to_target(flat, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_json_flat_compact_members_or_branch(
            &candidate,
            &output_owner,
            &output,
            descend,
            overflow,
            f,
        )?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        emitted.set_constant(1, f);
        self.emit_branch_to_target(advance, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        self.emit_json_parent_at_depth(&continuations, depth, f, |parent, f| {
            parent.shape.replace(current.shape.load(s, f), f);
            current.extent.load(f);
            parent.extent.store(f);
            Self::emit_json_next_i32(index, parent.next, f);
        });
        s.array_type::<JsonStringifyStack>().write(
            &path,
            child_depth,
            GcOperand::eq_reference(entry.reference()),
            s,
            f,
        );
        child_depth.load(f);
        depth.store(f);
        current.copy_from(&candidate, s, f);
        container.copy_from(&entry, f);
        index.set_constant(0, f);
        emitted.set_constant(0, f);
        opening.set_constant(1, f);
        self.emit_branch_to_target(next, f);

        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Self::emit_json_next_i32(index, index, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        output.close(&output_owner, s, f);

        complete.load(f);
        self.emit_branch_if_to_target(done, f);
        current.shape.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        Self::emit_json_traversal_index_key(index, &key, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        needs_get.load(f);
        self.open_frame(ControlFrameKind::If, f);
        // The key is qualified by the original extent or shape. A Get can
        // execute arbitrary JS; consume its result before any further Get.
        let name = s
            .reserve_gc_local::<StringValue, Nullable>(f)
            .initialize_null(s, f);
        current.shape.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        name.replace(self.emit_json_index_string(key.scalar(), f)?.nullable(), f);
        f.instruction(&Instruction::Else);
        name.replace(key.cast_reference::<StringValue>(s, f).nullable(), f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let name_for_get = s
            .reserve_gc_local(f)
            .initialize(name.load(s, f).require_non_null(f), f);
        self.emit_json_get(&container, &name_for_get, &entry, f)?;
        name_for_get.clear(f);
        name.clear(f);
        fetched.set_constant(1, f);
        f.instruction(&Instruction::Else);
        let nested_indent = s.reserve_i64_local(f);
        Self::emit_json_next_i32(depth, child_depth, f);
        child_depth.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        nested_indent.store(f);
        let member_flag = s.reserve_i32_local(f);
        current.shape.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let output = StringAccumulatorCursor::open(&output_owner, s, f);
        self.emit_json_array_separator(emitted, &output_owner, &output, overflow, f);
        output.close(&output_owner, s, f);
        member_flag.set_constant(0, f);
        f.instruction(&Instruction::Else);
        emitted.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        member_flag.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let already_fetched = s.reserve_i32_local(f);
        already_fetched.set_constant(1, f);
        self.emit_json_stringify_call(
            &entry,
            &key,
            already_fetched,
            member_flag,
            context,
            nested_indent,
            &result,
            f,
        )?;
        s.release_i32_local(already_fetched, f);
        s.release_i32_local(member_flag, f);
        s.release_i64_local(nested_indent, f);
        self.emit_json_tag_test(&result, WasmRuntimeValueTag::Undefined, f);
        self.open_frame(ControlFrameKind::If, f);
        current.shape.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let output = StringAccumulatorCursor::open(&output_owner, s, f);
        output.push_literal(&output_owner, "null", overflow, s, f);
        output.close(&output_owner, s, f);
        emitted.set_constant(1, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::Else);
        emitted.set_constant(1, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Self::emit_json_next_i32(index, index, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        // A general continuation may have grown the shared path. Either
        // opaque edge may have changed the intrinsics or their rows.
        path.replace(
            s.field(JsonStringifyContextSchema::STACK)
                .read(context, s, f)
                .reference(),
            f,
        );
        self.emit_json_refresh_prototype_witnesses(context, &prototypes, f);
        self.emit_json_refresh_container_storage(&container, &current, f);
        self.emit_branch_to_target(resume, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        for local in [
            fetched,
            needs_get,
            complete,
            opening,
            emitted,
            child_depth,
            depth,
            start_depth,
            index,
        ] {
            s.release_i32_local(local, f);
        }
        for value in [result, key, entry, container] {
            value.clear(f);
        }
        for parent in continuations {
            s.release_i32_local(parent.next, f);
            s.release_i32_local(parent.extent, f);
            parent.shape.clear(f);
        }
        path.clear(f);
        output_owner.clear(f);
        candidate.clear(s, f);
        current.clear(s, f);
        prototypes.array.clear(f);
        prototypes.object.clear(f);
        Ok(())
    }

    /// The caller has proved default ordered data, absent toJSON, and no
    /// ancestor cycle. Admit only leaves before writing the opening brace.
    fn emit_json_flat_compact_members_or_branch(
        &mut self,
        candidate: &JsonContainerSnapshot,
        owner: &GcLocal<StringAccumulator>,
        output: &StringAccumulatorCursor,
        descend: ControlTarget,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let inline = s.reserve_gc_local(f).initialize(
            candidate
                .storage
                .sealed_subtype_or_branch::<InlineCompactDataStorage>(
                    s,
                    self.local_branch_label(descend),
                    f,
                ),
            f,
        );
        candidate.extent.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(3));
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(descend, f);

        let tags = s.reserve_i32_local(f);
        s.field(InlineCompactDataStorageSchema::PACKED_TAGS)
            .read(&inline, s, f)
            .store(tags, f);
        let admitted = self.open_frame(ControlFrameKind::Block, f);
        for index in 0..4 {
            if index != 0 {
                candidate.extent.load(f);
                f.instruction(&Instruction::I32Const(index));
                f.instruction(&Instruction::I32Eq);
                self.emit_branch_if_to_target(admitted, f);
            }
            tags.load(f);
            if index != 0 {
                f.instruction(&Instruction::I32Const(index * 8));
                f.instruction(&Instruction::I32ShrU);
            }
            f.instruction(&Instruction::I32Const(255));
            f.instruction(&Instruction::I32And);
            f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Null.tag()));
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Const(
                WasmRuntimeValueTag::String.tag() - WasmRuntimeValueTag::Null.tag(),
            ));
            f.instruction(&Instruction::I32GtU);
            self.emit_branch_if_to_target(descend, f);
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(tags, f);

        let keys = s.reserve_gc_local(f).initialize(
            s.field(CompactDataShapeSchema::KEYS)
                .read(&candidate.shape, s, f)
                .reference(),
            f,
        );
        let storage = s
            .reserve_gc_local(f)
            .initialize(inline.load(s, f).upcast::<CompactDataStorage>(), f);
        inline.clear(f);
        let slot = s.reserve_i32_local(f);
        let value = s.reserve_value_local(f);
        slot.set_constant(0, f);
        output.push_literal(owner, "{", overflow, s, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        let name = s.reserve_gc_local(f).initialize(
            s.array_type::<CompactShapeKeys>()
                .read(&keys, slot, s, f)
                .reference(),
            f,
        );
        self.emit_json_quote_into_cursor(owner, output, &name, Some(slot), overflow, f);
        name.clear(f);
        s.emit_compact_recorded_value_at(&storage, slot, &value, f);
        self.emit_json_serialize_primitive_into_cursor(&value, owner, output, overflow, f)?;
        Self::emit_json_next_i32(slot, slot, f);
        slot.load(f);
        candidate.extent.load(f);
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        output.push_literal(owner, "}", overflow, s, f);
        value.clear(f);
        s.release_i32_local(slot, f);
        keys.clear(f);
        storage.clear(f);
        Ok(())
    }

    /// Select the Wasm locals for a suspended parent. The descent guard
    /// proves that depth fits; the last slot is the jump table default.
    fn emit_json_parent_at_depth<T>(
        &mut self,
        parents: &[T; (JSON_INITIAL_PATH_CAPACITY - 1) as usize],
        depth: I32Local,
        f: &mut Function,
        emit: impl Fn(&T, &mut Function),
    ) {
        let done = self.open_frame(ControlFrameKind::Block, f);
        let labels: Vec<_> = parents
            .iter()
            .rev()
            .map(|_| {
                let target = self.open_frame(ControlFrameKind::Block, f);
                self.local_branch_label(target)
            })
            .collect();
        depth.load(f);
        f.branch_table_to_labels(labels[1..].iter().rev().copied(), labels[0]);
        for parent in parents {
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            emit(parent, f);
            self.emit_branch_to_target(done, f);
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    fn emit_json_refresh_prototype_witnesses(
        &mut self,
        context: &GcLocal<JsonStringifyContext>,
        witnesses: &JsonPrototypeWitnesses,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let realm = s.reserve_gc_local(f).initialize(
            s.field(JsonStringifyContextSchema::REALM)
                .read(context, s, f)
                .reference(),
            f,
        );
        self.emit_json_realm_prototype_witnesses(&realm, witnesses, f);
        realm.clear(f);
    }

    fn emit_json_realm_prototype_witnesses(
        &mut self,
        realm: &GcLocal<RealmRecord>,
        witnesses: &JsonPrototypeWitnesses,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        witnesses.object.set_null(s, f);
        witnesses.array.set_null(s, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let protectors = s.reserve_gc_local(f).initialize(
            s.field(RealmRecordSchema::PROTECTORS)
                .read(realm, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(done), f),
            f,
        );
        let object = s.reserve_gc_local(f).initialize(
            s.field(RealmProtectorsSchema::OBJECT_PROTOTYPE)
                .read(&protectors, s, f)
                .reference(),
            f,
        );
        s.field(OrdinaryObjectSchema::PROPERTIES)
            .read(&object, s, f);
        s.field(RealmProtectorsSchema::OBJECT_PROTOTYPE_ROWS)
            .read(&protectors, s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(done, f);
        witnesses.object.replace(object.load(s, f).nullable(), f);
        let array = s.reserve_gc_local(f).initialize(
            s.field(RealmProtectorsSchema::ARRAY_PROTOTYPE)
                .read(&protectors, s, f)
                .reference(),
            f,
        );
        let header = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::OBJECT)
                .read(&array, s, f)
                .reference(),
            f,
        );
        s.field(OrdinaryObjectSchema::PROPERTIES)
            .read(&header, s, f);
        s.field(RealmProtectorsSchema::ARRAY_PROTOTYPE_ROWS)
            .read(&protectors, s, f);
        f.instruction(&Instruction::RefEq);
        s.field(OrdinaryObjectSchema::PROTOTYPE).read(&header, s, f);
        object.load(s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(done, f);
        witnesses.array.replace(array.load(s, f).nullable(), f);
        header.clear(f);
        array.clear(f);
        object.clear(f);
        protectors.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    fn emit_json_capture_container(
        &mut self,
        value: &ValueLocals,
        prototypes: &JsonPrototypeWitnesses,
        snapshot: &JsonContainerSnapshot,
        decline: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let accepted = self.open_frame(ControlFrameKind::Block, f);
        let ordinary = self.open_frame(ControlFrameKind::Block, f);
        let array = s.reserve_gc_local(f).initialize(
            value.sealed_reference_or_branch::<ArrayObject>(
                s,
                self.local_branch_label(ordinary),
                f,
            ),
            f,
        );
        self.emit_json_capture_array(&array, Some(&prototypes.array), snapshot, decline, f);
        array.clear(f);
        self.emit_branch_to_target(accepted, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        let header = s.reserve_gc_local(f).initialize(
            value.sealed_reference_or_branch::<OrdinaryObject>(
                s,
                self.local_branch_label(decline),
                f,
            ),
            f,
        );
        s.field(OrdinaryObjectSchema::PROTOTYPE).read(&header, s, f);
        prototypes.object.load(s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        let (storage, shape) = self.emit_json_ordered_compact_storage(&header, decline, f);
        let keys = s
            .field(CompactDataShapeSchema::KEYS)
            .read(&shape, s, f)
            .reference();
        s.array_type::<CompactShapeKeys>().length_top(keys, f);
        snapshot.extent.store(f);
        snapshot.storage.replace(storage.load(s, f).nullable(), f);
        snapshot.shape.replace(shape.load(s, f).nullable(), f);
        snapshot.array_values.set_null(s, f);
        shape.clear(f);
        storage.clear(f);
        header.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    fn emit_json_capture_array(
        &mut self,
        array: &GcLocal<ArrayObject>,
        prototype_witness: Option<&GcLocal<ArrayObject, Nullable>>,
        snapshot: &JsonContainerSnapshot,
        decline: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        s.array_storage_is_packed(array, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        let length = s.reserve_i64_local(f);
        s.field(ArrayObjectSchema::LENGTH)
            .read(array, s, f)
            .store_i64(length, f);
        length.load(f);
        f.instruction(&Instruction::I64Const(i64::from(i32::MAX)));
        f.instruction(&Instruction::I64GtU);
        self.emit_branch_if_to_target(decline, f);
        let header = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::OBJECT)
                .read(array, s, f)
                .reference(),
            f,
        );
        let prototype = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(&header, s, f)
                .reference(),
            f,
        );
        if let Some(witness) = prototype_witness {
            prototype.load(s, f);
            witness.load(s, f);
            f.instruction(&Instruction::RefEq);
            f.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(decline, f);
        } else {
            self.emit_prototype_chain_lacks_to_json_or_branch(&prototype, decline, f);
        }
        prototype.clear(f);
        let properties = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROPERTIES)
                .read(&header, s, f)
                .reference(),
            f,
        );
        let own_proved = self.open_frame(ControlFrameKind::Block, f);
        let compact = self.open_frame(ControlFrameKind::Block, f);
        let dictionary = s.reserve_gc_local(f).initialize(
            properties.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(
                s,
                self.local_branch_label(compact),
                f,
            ),
            f,
        );
        s.field(OrdinaryPropertyStorageSchema::LENGTH)
            .read(&dictionary, s, f);
        self.emit_branch_if_to_target(decline, f);
        dictionary.clear(f);
        self.emit_branch_to_target(own_proved, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let storage = self.emit_json_compact_storage_or_branch(&properties, decline, f);
        let shape = s.reserve_gc_local(f).initialize(
            s.field(CompactDataStorageSchema::SHAPE)
                .read(&storage, s, f)
                .reference(),
            f,
        );
        s.field(CompactDataShapeSchema::LACKS_TO_JSON)
            .read(&shape, s, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        shape.clear(f);
        storage.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        properties.clear(f);
        header.clear(f);
        length.load(f);
        f.instruction(&Instruction::I32WrapI64);
        snapshot.extent.store(f);
        s.release_i64_local(length, f);
        snapshot.shape.set_null(s, f);
        snapshot.storage.set_null(s, f);
        self.emit_json_capture_array_values(array, snapshot, f);
    }

    pub(super) fn emit_json_root_leaf_array_or_branch(
        &mut self,
        member: &ValueLocals,
        owner: &GcLocal<StringAccumulator>,
        output: &StringAccumulatorCursor,
        decline: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let array = s.reserve_gc_local(f).initialize(
            member.sealed_reference_or_branch::<ArrayObject>(
                s,
                self.local_branch_label(decline),
                f,
            ),
            f,
        );
        let snapshot = JsonContainerSnapshot::new(s, f);
        self.emit_json_capture_array(&array, None, &snapshot, decline, f);
        array.clear(f);
        self.emit_json_flat_value_array_or_branch(
            &snapshot,
            owner,
            output,
            decline,
            decline,
            self.local_branch_label(decline),
            f,
        )?;
        snapshot.clear(s, f);
        Ok(())
    }

    /// The object's own properties have their enumeration order in the shape
    /// and cannot invoke user code. The caller separately proves its prototype.
    pub(super) fn emit_json_ordered_compact_storage(
        &mut self,
        header: &GcLocal<OrdinaryObject>,
        decline: ControlTarget,
        f: &mut Function,
    ) -> (GcLocal<CompactDataStorage>, GcLocal<CompactDataShape>) {
        let s = self.runtime_schema();
        let properties = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROPERTIES)
                .read(header, s, f)
                .reference(),
            f,
        );
        let storage = self.emit_json_compact_storage_or_branch(&properties, decline, f);
        let shape = s.reserve_gc_local(f).initialize(
            s.field(CompactDataStorageSchema::SHAPE)
                .read(&storage, s, f)
                .reference(),
            f,
        );
        // A cache is published only after these immutable own-shape checks.
        // Prototype witnesses are per receiver and have already been checked.
        let verified = self.open_frame(ControlFrameKind::Block, f);
        s.field(CompactDataShapeSchema::JSON_KEY_CACHE)
            .read(&shape, s, f)
            .reference()
            .is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(verified, f);
        s.field(CompactDataShapeSchema::LACKS_TO_JSON)
            .read(&shape, s, f);
        s.field(CompactDataShapeSchema::OWN_KEYS_ORDERED)
            .read(&shape, s, f);
        f.instruction(&Instruction::I32And);
        s.field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&shape, s, f);
        let attributes = crate::heap::StoredPropertyAttributes::Data {
            writable: true,
            enumerable: true,
            configurable: true,
        }
        .descriptor_word()
        .as_i32();
        f.instruction(&Instruction::I32Const(attributes));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        properties.clear(f);
        (storage, shape)
    }

    fn emit_json_compact_storage_or_branch(
        &mut self,
        properties: &GcLocal<ObjectPropertyStorage>,
        decline: ControlTarget,
        f: &mut Function,
    ) -> GcLocal<CompactDataStorage> {
        let s = self.runtime_schema();
        s.reserve_gc_local(f).initialize(
            s.emit_compact_storage_or_branch(properties, self.local_branch_label(decline), f),
            f,
        )
    }

    fn emit_json_capture_array_values(
        &mut self,
        array: &GcLocal<ArrayObject>,
        current: &JsonContainerSnapshot,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        current.array_values.set_null(s, f);
        s.array_storage_mode_is(array, ArrayIndexedStorageMode::PackedValues, f);
        self.open_frame(ControlFrameKind::If, f);
        current.array_values.replace(
            s.field(ArrayObjectSchema::VALUES)
                .read(array, s, f)
                .reference(),
            f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    fn emit_json_refresh_container_storage(
        &mut self,
        container: &ValueLocals,
        current: &JsonContainerSnapshot,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        current.storage.set_null(s, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        current.shape.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let array = s
            .reserve_gc_local(f)
            .initialize(container.cast_reference::<ArrayObject>(s, f), f);
        self.emit_json_capture_array_values(&array, current, f);
        array.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        current.array_values.set_null(s, f);
        let header = s
            .reserve_gc_local(f)
            .initialize(container.cast_reference::<OrdinaryObject>(s, f), f);
        let properties = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROPERTIES)
                .read(&header, s, f)
                .reference(),
            f,
        );
        let storage = self.emit_json_compact_storage_or_branch(&properties, done, f);
        s.field(CompactDataStorageSchema::SHAPE)
            .read(&storage, s, f);
        current.shape.load(s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(done, f);
        current.storage.replace(storage.load(s, f).nullable(), f);
        storage.clear(f);
        properties.clear(f);
        header.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    fn emit_json_traversal_member(
        &mut self,
        container: &ValueLocals,
        snapshot: &JsonContainerSnapshot,
        index: I32Local,
        key: &ValueLocals,
        entry: &ValueLocals,
        needs_get: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        snapshot.shape.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let read = self.open_frame(ControlFrameKind::Block, f);
        let probe = self.open_frame(ControlFrameKind::Block, f);
        self.emit_json_packed_element(snapshot, index, entry, probe, needs_get, f);
        self.emit_branch_to_target(read, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let array = s
            .reserve_gc_local(f)
            .initialize(container.cast_reference::<ArrayObject>(s, f), f);
        let index64 = s.reserve_i64_local(f);
        index.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        index64.store(f);
        let found = s.reserve_i32_local(f);
        self.emit_array_own_indexed_value(&array, index64, entry, found, f);
        found.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(needs_get, f);
        s.release_i32_local(found, f);
        s.release_i64_local(index64, f);
        array.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::Else);
        let shape = s
            .reserve_gc_local(f)
            .initialize(snapshot.shape.load(s, f).require_non_null(f), f);
        let keys = s
            .field(CompactDataShapeSchema::KEYS)
            .read(&shape, s, f)
            .reference();
        let name = s.reserve_gc_local(f).initialize(
            s.array_type::<CompactShapeKeys>()
                .read_top(keys, index, f)
                .reference(),
            f,
        );
        key.set_reference(&name, s, f);
        name.clear(f);
        shape.clear(f);
        let storage = s.reserve_gc_local(f).initialize(
            snapshot
                .storage
                .non_null_or_branch(self.local_branch_label(needs_get), f),
            f,
        );
        // Capture or refresh proved the storage's shape. The fast loop runs
        // no JS, and refresh runs after every potentially observable edge.
        s.emit_compact_recorded_value_at(&storage, index, entry, f);
        storage.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    fn emit_json_container_delimiter(
        &mut self,
        snapshot: &JsonContainerSnapshot,
        owner: &GcLocal<StringAccumulator>,
        output: &StringAccumulatorCursor,
        array: u8,
        object: u8,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let unit = s.reserve_i32_local(f);
        unit.set_constant(1, f);
        output.reserve(owner, unit, overflow, s, f);
        f.instruction(&Instruction::I32Const(i32::from(array)));
        f.instruction(&Instruction::I32Const(i32::from(object)));
        snapshot.shape.load(s, f).is_null(f);
        f.instruction(&Instruction::Select);
        unit.store(f);
        output.push(unit, s, f);
        s.release_i32_local(unit, f);
    }

    fn emit_json_array_separator(
        &mut self,
        emitted: I32Local,
        accumulator: &GcLocal<StringAccumulator>,
        output: &StringAccumulatorCursor,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) {
        emitted.load(f);
        self.open_frame(ControlFrameKind::If, f);
        output.push_literal(accumulator, ",", overflow, self.runtime_schema(), f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    fn emit_json_traversal_index_key(index: I32Local, key: &ValueLocals, f: &mut Function) {
        index.load(f);
        f.instruction(&Instruction::F64ConvertI32U);
        f.instruction(&Instruction::I64ReinterpretF64);
        key.scalar().store(f);
        key.set_number(key.scalar(), f);
    }

    fn emit_json_next_i32(from: I32Local, to: I32Local, f: &mut Function) {
        from.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        to.store(f);
    }
}
