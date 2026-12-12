//! Parse another compact record with the last completed shape. Until the
//! closing brace matches, the only observable parser state moved is the cursor.
use super::super::parse_cursor::{json_cursor_digit, JsonCursor};
use super::*;

impl FunctionBuilder<'_> {
    /// This path has no reviver. The last shape came from a fresh JSON object
    /// with unique, default-data String keys. Match every plain key, in order,
    /// before publishing a new object with exactly those descriptors.
    pub(in super::super) fn emit_json_repeated_object_or_branch(
        &mut self,
        cursor: &JsonCursor<'_>,
        scratch: &JsonParseObjectScratch,
        realm: &GcLocal<RealmRecord>,
        value: &ValueLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let shape = s
            .reserve_gc_local(f)
            .initialize(scratch.previous_shape.load(s, f).require_non_null(f), f);
        let keys = s.reserve_gc_local(f).initialize(
            s.field(CompactDataShapeSchema::KEYS)
                .read(&shape, s, f)
                .reference(),
            f,
        );
        let count = s.reserve_i32_local(f);
        s.array_type::<CompactShapeKeys>().length(&keys, s, f);
        count.store(f);
        count.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(JSON_OBJECT_FIELDS));
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(miss, f);

        // Only packed immediates and runtime singletons are staged, so a
        // miss cannot keep a discarded allocation alive.
        let slots: [EqRefLocal; JSON_OBJECT_FIELDS as usize] = std::array::from_fn(|_| {
            let slot = s.reserve_eqref_local(f);
            slot.clear(f);
            slot
        });
        let unit = s.reserve_i32_local(f);
        let ordinal = s.reserve_i32_local(f);
        ordinal.set_constant(0, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        for delimiter in [b'"', b':'] {
            cursor.peek(unit, s, f);
            unit.load(f);
            f.instruction(&Instruction::I32Const(i32::from(delimiter)));
            f.instruction(&Instruction::I32Ne);
            self.emit_branch_if_to_target(miss, f);
            if delimiter == b'"' {
                let key = s.reserve_gc_local(f).initialize(
                    s.array_type::<CompactShapeKeys>()
                        .read(&keys, ordinal, s, f)
                        .reference(),
                    f,
                );
                self.emit_json_match_plain_key(cursor, &key, miss, f);
                key.clear(f);
            } else {
                cursor.advance(f);
            }
        }

        let packed = s.reserve_eqref_local(f);
        self.emit_json_immediate_or_branch(cursor, unit, realm, &packed, miss, f)?;
        for (i, slot) in slots.iter().enumerate() {
            if i + 1 < slots.len() {
                ordinal.load(f);
                f.instruction(&Instruction::I32Const(i as i32));
                f.instruction(&Instruction::I32Eq);
                f.instruction(&Instruction::If(BlockType::Empty));
            }
            slot.copy_from(&packed, f);
            if i + 1 < slots.len() {
                f.instruction(&Instruction::Else);
            }
        }
        for _ in 1..slots.len() {
            f.instruction(&Instruction::End);
        }
        packed.release(f);
        self.emit_json_next_key_index(ordinal, f);
        cursor.peek(unit, s, f);
        ordinal.load(f);
        count.load(f);
        f.instruction(&Instruction::I32LtU);
        self.open_frame(ControlFrameKind::If, f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b',')));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        cursor.advance(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        unit.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b'}')));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        cursor.advance(f);
        s.release_i32_local(ordinal, f);
        s.release_i32_local(unit, f);
        s.release_i32_local(count, f);
        keys.clear(f);

        let prototype = s.reserve_value_local(f);
        self.emit_load_non_array_realm_intrinsic(
            realm,
            NonArrayRealmIntrinsicSlot::ObjectPrototype,
            &prototype,
            f,
        );
        let object = s.reserve_gc_local(f).initialize(
            self.emit_alloc_inline_compact_object_with_prototype(
                &prototype,
                &shape,
                &slots.each_ref().map(Some),
                f,
            ),
            f,
        );
        value.set_reference(&object, s, f);
        object.clear(f);
        prototype.clear(f);
        shape.clear(f);
        for slot in slots {
            slot.release(f);
        }
        Ok(())
    }

    /// The caller validates the delimiter. This excludes fractions, exponents
    /// and leading zeroes even when the integer prefix was accepted here.
    fn emit_json_immediate_or_branch(
        &mut self,
        cursor: &JsonCursor<'_>,
        unit: I32Local,
        realm: &GcLocal<RealmRecord>,
        packed: &EqRefLocal,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, f);
        cursor.peek(unit, s, f);
        for token in [b"true".as_slice(), b"false", b"null"] {
            unit.load(f);
            f.instruction(&Instruction::I32Const(i32::from(token[0])));
            f.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, f);
            self.emit_json_expect_literal_tail(
                cursor,
                &token[1..],
                realm,
                RuntimeErrorMessage::INVALID_JSON_PARSE_TEXT,
                f,
            )?;
            let _ = match token {
                b"true" => s.packed_true(f),
                b"false" => s.packed_false(f),
                _ => s.packed_null(f),
            };
            packed.store(f);
            self.emit_branch_to_target(done, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        json_cursor_digit(unit, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let number = s.reserve_i32_local(f);
        number.set_constant(0, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        // The next digit must fit in a signed i31 even when it is nine.
        number.load(f);
        f.instruction(&Instruction::I32Const(100_000_000));
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(miss, f);
        number.load(f);
        f.instruction(&Instruction::I32Const(10));
        f.instruction(&Instruction::I32Mul);
        unit.load(f);
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Const(i32::from(b'0')));
        f.instruction(&Instruction::I32Sub);
        number.store(f);
        cursor.advance(f);
        cursor.peek(unit, s, f);
        json_cursor_digit(unit, f);
        number.load(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        self.emit_branch_if_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        number.load(f);
        f.instruction(&Instruction::RefI31);
        packed.store(f);
        s.release_i32_local(number, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }
}
