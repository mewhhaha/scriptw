//! Speculative SerializeJSONObject/SerializeJSONArray for small data trees.
//! Compact properties and present packed elements are internal data reads. No
//! JavaScript runs until this entire attempt succeeds or is discarded. A cycle
//! necessarily exceeds the depth bound and is diagnosed by the ordinary walk.
use super::*;

mod key;
mod publish;
mod quote;
mod replay;

// Keep speculative work finite even on dictionaries or observable values
// encountered late in a mostly plain tree.
const MAX_UNITS: i32 = 32 * 1024;
const MIN_UNITS: i32 = 512;

struct BoundedOutput {
    base: I32Local,
    limit: I32Local,
    offset: I32Local,
    unit: I32Local,
    has_utf16: I32Local,
}

impl BoundedOutput {
    fn require(&self, n: i32, decline: ControlTarget, b: &FunctionBuilder<'_>, f: &mut Function) {
        self.offset.load(f);
        f.instruction(&Instruction::I32Const(n));
        f.instruction(&Instruction::I32Add);
        self.limit.load(f);
        f.instruction(&Instruction::I32GtU);
        b.emit_branch_if_to_target(decline, f);
    }

    fn address(&self, index: I32Local, f: &mut Function) {
        self.base.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Shl);
        f.instruction(&Instruction::I32Add);
    }

    fn halfword() -> wasm_encoder::MemArg {
        wasm_encoder::MemArg {
            offset: 0,
            align: 1,
            memory_index: 0,
        }
    }

    fn push(&self, f: &mut Function) {
        self.unit.store(f);
        self.address(self.offset, f);
        self.unit.load(f);
        f.instruction(&Instruction::I32Store16(Self::halfword()));
        FunctionBuilder::emit_json_advance_member(self.offset, f);
    }

    fn integer(
        &self,
        b: &mut FunctionBuilder<'_>,
        value: &ValueLocals,
        decline: ControlTarget,
        f: &mut Function,
    ) {
        use super::super::compact_root::JsonIntegerPass;
        let write = |at, unit: I32Local, f: &mut Function| {
            self.address(at, f);
            unit.load(f);
            f.instruction(&Instruction::I32Store16(Self::halfword()));
        };
        b.emit_json_integer_decimal(
            self.offset,
            value,
            JsonIntegerPass::WriteChecked(write),
            decline,
            f,
        );
    }

    fn literal(&self, chars: &[u8], f: &mut Function) {
        let mut words = chars.chunks_exact(4);
        for word in &mut words {
            let lanes = word
                .iter()
                .enumerate()
                .fold(0_i64, |bits, (i, &c)| bits | (i64::from(c) << (16 * i)));
            self.address(self.offset, f);
            f.instruction(&Instruction::I64Const(lanes));
            f.instruction(&Instruction::I64Store(Self::halfword()));
            self.offset.load(f);
            f.instruction(&Instruction::I32Const(4));
            f.instruction(&Instruction::I32Add);
            self.offset.store(f);
        }
        for &c in words.remainder() {
            f.instruction(&Instruction::I32Const(i32::from(c)));
            self.push(f);
        }
    }

    fn delimiter(
        &self,
        snapshot: &JsonContainerSnapshot,
        object: u8,
        array: u8,
        s: &RuntimeSchema,
        f: &mut Function,
    ) {
        f.instruction(&Instruction::I32Const(i32::from(array)));
        f.instruction(&Instruction::I32Const(i32::from(object)));
        snapshot.shape.load(s, f).is_null(f);
        f.instruction(&Instruction::Select);
        self.push(f);
    }
}

/// A fully written compact object or packed array with only primitives. Its
/// serialization remains in private scratch and ordinary data cannot change
/// during an admitted walk. Repeated references may copy this prefix verbatim.
struct SerializedLeaf {
    value: ValueLocals,
    start: I32Local,
    length: I32Local,
}

impl SerializedLeaf {
    fn new(s: &RuntimeSchema, f: &mut Function) -> Self {
        let value = s.reserve_value_local(f);
        value.set_undefined(f);
        Self {
            value,
            start: s.reserve_i32_local(f),
            length: s.reserve_i32_local(f),
        }
    }

    fn copy_from(&self, other: &Self, f: &mut Function) {
        self.value.copy_from(&other.value, f);
        other.start.load(f);
        self.start.store(f);
        other.length.load(f);
        self.length.store(f);
    }

    fn clear(self, s: &RuntimeSchema, f: &mut Function) {
        self.value.clear(f);
        s.release_i32_local(self.start, f);
        s.release_i32_local(self.length, f);
    }
}

impl FunctionBuilder<'_> {
    pub(in super::super::super) fn emit_json_bounded_tree_or_branch(
        &mut self,
        root: &ValueLocals,
        realm: &GcLocal<RealmRecord>,
        result: &ValueLocals,
        decline: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        // Keep the recursion guard of the plain-helper edge this replaces.
        s.emit_native_recursion_exhausted_i32(f);
        self.emit_branch_if_to_target(decline, f);
        let prototypes = JsonPrototypeWitnesses {
            object: s.reserve_gc_local(f).initialize_null(s, f),
            array: s.reserve_gc_local(f).initialize_null(s, f),
        };
        self.emit_json_realm_prototype_witnesses(realm, &prototypes, f);
        let current = JsonContainerSnapshot::new(s, f);
        self.emit_json_capture_container(root, &prototypes, &current, decline, f);
        let leaf = SerializedLeaf::new(s, f);
        leaf.value.copy_from(root, f);
        let recent: [_; 2] = std::array::from_fn(|_| SerializedLeaf::new(s, f));
        // A disabled slot cannot match, but its scalars travel through the FIFO.
        for cell in &recent {
            cell.start.set_constant(0, f);
            cell.length.set_constant(0, f);
        }
        let entry = s.reserve_value_local(f);
        let index = s.reserve_i32_local(f);
        let depth = s.reserve_i32_local(f);
        depth.set_constant(0, f);
        let fragments = s
            .reserve_gc_local::<CompactScalarArray, Nullable>(f)
            .initialize_null(s, f);
        let parents: [_; (JSON_INITIAL_PATH_CAPACITY - 1) as usize] = std::array::from_fn(|_| {
            (
                JsonContainerSnapshot::new(s, f),
                s.reserve_i32_local(f),
                s.reserve_gc_local(f).initialize_null(s, f),
            )
        });
        let offset = s.reserve_i32_local(f);
        // The private arena is shared with nested native operations. Lease
        // only already-mapped space, and leave the cursor intact on a miss.
        // This walk stores raw UTF-16 only and cannot run JavaScript.
        let mark = s.reserve_i64_local(f);
        f.instruction(&Instruction::GlobalGet(PRIVATE_BYTE_CURSOR_GLOBAL_INDEX));
        mark.store(f);
        let available = s.reserve_i64_local(f);
        f.instruction(&Instruction::MemorySize(0));
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Const(65536));
        f.instruction(&Instruction::I64Mul);
        mark.load(f);
        f.instruction(&Instruction::I64Sub);
        // The private cursor is always within the memory. Leave it aligned
        // for nested users and cap both the lease and speculative output.
        f.instruction(&Instruction::I64Const(-8));
        f.instruction(&Instruction::I64And);
        available.store(f);
        available.load(f);
        f.instruction(&Instruction::I64Const(i64::from(MIN_UNITS) * 2));
        f.instruction(&Instruction::I64LtU);
        self.emit_branch_if_to_target(decline, f);
        let limit = s.reserve_i32_local(f);
        available.load(f);
        f.instruction(&Instruction::I64Const(i64::from(MAX_UNITS) * 2));
        available.load(f);
        f.instruction(&Instruction::I64Const(i64::from(MAX_UNITS) * 2));
        f.instruction(&Instruction::I64LtU);
        f.instruction(&Instruction::Select);
        available.store(f);
        available.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I32WrapI64);
        limit.store(f);
        mark.load(f);
        available.load(f);
        f.instruction(&Instruction::I64Add);
        f.instruction(&Instruction::GlobalSet(PRIVATE_BYTE_CURSOR_GLOBAL_INDEX));
        s.release_i64_local(available, f);
        let base = s.reserve_i32_local(f);
        mark.load(f);
        f.instruction(&Instruction::I32WrapI64);
        base.store(f);
        let has_utf16 = s.reserve_i32_local(f);
        has_utf16.set_constant(0, f);
        let output = BoundedOutput {
            base,
            limit,
            offset,
            unit: s.reserve_i32_local(f),
            has_utf16,
        };
        offset.set_constant(0, f);
        // All exits from the lease restore its original mark. Decimal and
        // other users of this arena initialize their own private spans.
        let fallback = decline;
        let release = self.open_frame(ControlFrameKind::Block, f);
        let decline = self.open_frame(ControlFrameKind::Block, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let open = self.open_frame(ControlFrameKind::Loop, f);
        // Every admitted member emits at least one unit. Reject a guaranteed
        // overflow before scanning a prefix of a wide container.
        current.extent.load(f);
        limit.load(f);
        offset.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(decline, f);
        output.require(1, decline, self, f);
        offset.load(f);
        leaf.start.store(f);
        output.delimiter(&current, b'{', b'[', s, f);
        fragments.set_null(s, f);
        let uncached = self.open_frame(ControlFrameKind::Block, f);
        let cache = self.emit_json_key_cache_or_branch(&current.shape, uncached, f);
        // Word 0 bit 31 is `all_keys_latin1`; if clear, mark output UTF-16.
        let prefix = s.reserve_i64_local(f);
        s.array_type::<CompactScalarArray>()
            .read(&cache, crate::gc_types::GcIndex::Constant(0), s, f)
            .store_i64(prefix, f);
        super::key_cache::JsonKeyFragment::prefix_all_latin1(prefix, f);
        f.instruction(&Instruction::I32Eqz);
        output.has_utf16.load(f);
        f.instruction(&Instruction::I32Or);
        output.has_utf16.store(f);
        s.release_i64_local(prefix, f);
        fragments.replace(cache.load(s, f).nullable(), f);
        cache.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        index.set_constant(0, f);

        let next = self.open_frame(ControlFrameKind::Loop, f);
        output.require(1, decline, self, f);
        index.load(f);
        current.extent.load(f);
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        output.delimiter(&current, b'}', b']', s, f);
        leaf.value.reference().load(f);
        f.instruction(&Instruction::RefIsNull);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        offset.load(f);
        leaf.start.load(f);
        f.instruction(&Instruction::I32Sub);
        leaf.length.store(f);
        recent[1].copy_from(&recent[0], f);
        recent[0].copy_from(&leaf, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        // Any resumed parent has a nonprimitive child.
        leaf.value.reference().clear(f);
        depth.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(done, f);
        depth.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        depth.store(f);
        self.emit_json_parent_at_depth(
            &parents,
            depth,
            f,
            |(parent, saved_index, saved_fragments), f| {
                current.copy_from(parent, s, f);
                fragments.replace(saved_fragments.load(s, f), f);
                saved_index.load(f);
                index.store(f);
            },
        );
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        index.load(f);
        self.open_frame(ControlFrameKind::If, f);
        output.literal(b",", f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        current.shape.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_packed_element(&current, index, &entry, decline, decline, f);
        f.instruction(&Instruction::Else);
        let key_done = self.open_frame(ControlFrameKind::Block, f);
        let quote_key = self.open_frame(ControlFrameKind::Block, f);
        output.cached_key(self, &fragments, index, quote_key, f);
        self.emit_branch_to_target(key_done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let keys = s
            .field(CompactDataShapeSchema::KEYS)
            .read(&current.shape, s, f)
            .reference();
        let key = s.reserve_gc_local(f).initialize(
            s.array_type::<CompactShapeKeys>()
                .read_top(keys, index, f)
                .reference(),
            f,
        );
        output.quote(self, &key, 1, decline, f);
        key.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_json_snapshot_compact_value_at(&current, index, &entry, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Self::emit_json_advance_member(index, f);

        self.emit_json_tag_test(&entry, WasmRuntimeValueTag::String, f);
        self.open_frame(ControlFrameKind::If, f);
        let value = s
            .reserve_gc_local(f)
            .initialize(entry.cast_reference::<StringValue>(s, f), f);
        output.quote(self, &value, 0, decline, f);
        value.clear(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        self.emit_json_tag_test(&entry, WasmRuntimeValueTag::Number, f);
        self.open_frame(ControlFrameKind::If, f);
        output.require(17, decline, self, f);
        output.integer(self, &entry, decline, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_json_tag_test(&entry, WasmRuntimeValueTag::Boolean, f);
        self.open_frame(ControlFrameKind::If, f);
        output.require(5, decline, self, f);
        entry.scalar().load(f);
        f.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, f);
        output.literal(b"false", f);
        f.instruction(&Instruction::Else);
        output.literal(b"true", f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_json_tag_test(&entry, WasmRuntimeValueTag::Null, f);
        self.open_frame(ControlFrameKind::If, f);
        output.require(4, decline, self, f);
        output.literal(b"null", f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        depth.load(f);
        f.instruction(&Instruction::I32Const(parents.len() as i32));
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(decline, f);
        let uncached = self.open_frame(ControlFrameKind::Block, f);
        let source = s.reserve_i32_local(f);
        let length = s.reserve_i32_local(f);
        let matched = self.open_frame(ControlFrameKind::Block, f);
        entry.reference().load(f);
        f.instruction(&Instruction::RefIsNull);
        self.emit_branch_if_to_target(uncached, f);
        for cell in &recent {
            entry.reference().load(f);
            cell.value.reference().load(f);
            f.instruction(&Instruction::RefEq);
            self.open_frame(ControlFrameKind::If, f);
            cell.start.load(f);
            source.store(f);
            cell.length.load(f);
            length.store(f);
            self.emit_branch_to_target(matched, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        self.emit_branch_to_target(uncached, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        output.replay(self, source, length, decline, f);
        leaf.value.reference().clear(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(source, f);
        s.release_i32_local(length, f);
        self.emit_json_parent_at_depth(
            &parents,
            depth,
            f,
            |(parent, saved_index, saved_fragments), f| {
                parent.copy_from(&current, s, f);
                saved_fragments.replace(fragments.load(s, f), f);
                index.load(f);
                saved_index.store(f);
            },
        );
        Self::emit_json_advance_member(depth, f);
        self.emit_json_capture_container(&entry, &prototypes, &current, decline, f);
        leaf.value.copy_from(&entry, f);
        self.emit_branch_to_target(open, f);
        for kind in [
            ControlFrameKind::Loop,
            ControlFrameKind::Loop,
            ControlFrameKind::Block,
        ] {
            self.pop_control(kind);
            f.instruction(&Instruction::End);
        }
        output.publish(self, result, f);
        mark.load(f);
        f.instruction(&Instruction::GlobalSet(PRIVATE_BYTE_CURSOR_GLOBAL_INDEX));
        self.emit_branch_to_target(release, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        mark.load(f);
        f.instruction(&Instruction::GlobalSet(PRIVATE_BYTE_CURSOR_GLOBAL_INDEX));
        self.emit_branch_to_target(fallback, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(limit, f);
        s.release_i32_local(base, f);
        s.release_i64_local(mark, f);
        for local in [output.has_utf16, output.unit, offset, depth, index] {
            s.release_i32_local(local, f);
        }
        for cell in recent {
            cell.clear(s, f);
        }
        leaf.clear(s, f);
        entry.clear(f);
        fragments.clear(f);
        for (frame, i, saved_fragments) in parents {
            saved_fragments.clear(f);
            frame.clear(s, f);
            s.release_i32_local(i, f);
        }
        current.clear(s, f);
        prototypes.object.clear(f);
        prototypes.array.clear(f);
    }
}
