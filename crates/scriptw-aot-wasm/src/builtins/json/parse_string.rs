//! JSON Strings: unescaped tokens copy straight from the source backing.
//! Escaped tokens decode into one backing, sized by the raw span.
use super::parse_cursor::JsonCursor;
use super::*;

pub(super) fn emit_json_string_run_stop(unit: I32Local, f: &mut Function) {
    unit.load(f);
    f.instruction(&Instruction::I32Const(0x20));
    f.instruction(&Instruction::I32LtU);
    for escaped in [b'"', b'\\'] {
        unit.load(f);
        f.instruction(&Instruction::I32Const(i32::from(escaped)));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32Or);
    }
}

impl FunctionBuilder<'_> {
    /// Parse the contents and closing quote after consuming the opening quote.
    pub(super) fn emit_json_parse_string_contents(
        &mut self,
        cursor: &JsonCursor<'_>,
        realm: &GcLocal<RealmRecord>,
        message: RuntimeErrorMessage,
        f: &mut Function,
    ) -> Result<GcLocal<StringValue>, EmitError> {
        let s = self.runtime_schema();
        let unit = s.reserve_i32_local(f);
        let start = s.reserve_i32_local(f);
        cursor.at.load(f);
        start.store(f);
        self.emit_json_string_run(cursor, unit, f);
        let result = s
            .reserve_gc_local::<StringValue, Nullable>(f)
            .initialize_null(s, f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(34));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        result.replace(
            cursor
                .copy_string_slice(start, cursor.at, self, f)?
                .nullable(),
            f,
        );
        cursor.advance(f);
        f.instruction(&Instruction::Else);
        let decoded = self.emit_json_escaped_string(cursor, start, unit, realm, message, f)?;
        result.replace(decoded.load(s, f).nullable(), f);
        decoded.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let string = s
            .reserve_gc_local(f)
            .initialize(result.load(s, f).require_non_null(f), f);
        result.clear(f);
        s.release_i32_local(start, f);
        s.release_i32_local(unit, f);
        Ok(string)
    }

    /// Advances over units that stand for themselves and leaves the first
    /// other one (`"`, `\`, a control unit, or -1 at the end) in `unit`.
    fn emit_json_string_run(&mut self, cursor: &JsonCursor<'_>, unit: I32Local, f: &mut Function) {
        self.emit_json_plain_run_from(&cursor.units, cursor.at, cursor.end, unit, f);
    }

    /// Advances `pos` (`pos <= end`) over plain JSON string units and leaves
    /// the first stopping unit (`"`, `\`, a control unit `< 0x20`, or -1 at
    /// `end`) in `unit`.
    fn emit_json_plain_run_from(
        &mut self,
        units: &GcLocal<CodeUnitArray>,
        pos: I32Local,
        end: I32Local,
        unit: I32Local,
        f: &mut Function,
    ) {
        const INLINE_PREFIX: i32 = 8;
        let s = self.runtime_schema();
        let limit = s.reserve_i32_local(f);
        end.load(f);
        if self.runtime_helper_base.is_some() {
            // Scan short keys, values and runs here. Hand off only after
            // seeing eight consecutive plain units rather than on every token
            // that happens to have at least eight source units remaining.
            pos.load(f);
            f.instruction(&Instruction::I32Const(INLINE_PREFIX));
            f.instruction(&Instruction::I32Add);
            end.load(f);
            pos.load(f);
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Const(INLINE_PREFIX));
            f.instruction(&Instruction::I32LeU);
            f.instruction(&Instruction::Select);
        }
        limit.store(f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let prefixed = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        pos.load(f);
        limit.load(f);
        f.instruction(&Instruction::I32Eq);
        self.emit_branch_if_to_target(prefixed, f);
        s.array_type::<CodeUnitArray>()
            .read(units, pos, s, f)
            .store(unit, f);
        emit_json_string_run_stop(unit, f);
        self.emit_branch_if_to_target(done, f);
        pos.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        pos.store(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        unit.set_constant(-1, f);
        if let Some(base) = self.runtime_helper_base {
            pos.load(f);
            end.load(f);
            f.instruction(&Instruction::I32LtU);
            self.open_frame(ControlFrameKind::If, f);
            s.call_helper(
                crate::runtime_helpers::JsonParsePlainRunArguments::new(units, pos, end),
                base,
                f,
            )
            .store(pos, f);
            pos.load(f);
            end.load(f);
            f.instruction(&Instruction::I32LtU);
            self.open_frame(ControlFrameKind::If, f);
            s.array_type::<CodeUnitArray>()
                .read(units, pos, s, f)
                .store(unit, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(limit, f);
    }

    /// Decodes a token whose first run, `start..at`, stopped at `unit`, which
    /// is not `"`. Every escape spans at least two raw units and decodes to
    /// one, so the raw span up to the first `"` or unescaped control unit
    /// outside a backslash pair bounds the units written before the closing
    /// quote or the first error.
    fn emit_json_escaped_string(
        &mut self,
        cursor: &JsonCursor<'_>,
        start: I32Local,
        unit: I32Local,
        realm: &GcLocal<RealmRecord>,
        message: RuntimeErrorMessage,
        f: &mut Function,
    ) -> Result<GcLocal<StringValue>, EmitError> {
        // The first plain run already ruled out `"` and plain units, so
        // anything other than `\` is an unescaped control unit or EOF.
        unit.load(f);
        f.instruction(&Instruction::I32Const(92));
        f.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_bad_text(realm, message, f)?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let s = self.runtime_schema();
        let scan = s.reserve_i32_local(f);
        let probe = s.reserve_i32_local(f);
        let escape_count = s.reserve_i32_local(f);
        escape_count.set_constant(1, f);
        cursor.at.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Add);
        scan.store(f);
        let scanned = self.open_frame(ControlFrameKind::Block, f);
        let step = self.open_frame(ControlFrameKind::Loop, f);
        scan.load(f);
        cursor.end.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(scanned, f);
        self.emit_json_plain_run_from(&cursor.units, scan, cursor.end, probe, f);
        probe.load(f);
        f.instruction(&Instruction::I32Const(92));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(scanned, f);
        escape_count.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        escape_count.store(f);
        scan.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Add);
        scan.store(f);
        self.emit_branch_to_target(step, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // A trailing backslash pair steps one unit past the end.
        let capacity = s.reserve_i32_local(f);
        scan.load(f);
        cursor.end.load(f);
        scan.load(f);
        cursor.end.load(f);
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::Select);
        start.load(f);
        f.instruction(&Instruction::I32Sub);
        capacity.store(f);
        // Sparse escapes leave long plain runs that are cheaper to copy in
        // bulk. The scan already counts escapes, so classify the token once.
        let copy_runs = s.reserve_i32_local(f);
        capacity.load(f);
        f.instruction(&Instruction::I32Const(4));
        f.instruction(&Instruction::I32ShrU);
        escape_count.load(f);
        f.instruction(&Instruction::I32GtU);
        copy_runs.store(f);
        s.release_i32_local(escape_count, f);
        s.release_i32_local(probe, f);
        s.release_i32_local(scan, f);
        let construction = StringConstruction::allocate(s, s.reserve_gc_local(f), capacity, f);
        let used = s.reserve_i32_local(f);
        let zero = s.reserve_i32_local(f);
        zero.set_constant(0, f);
        cursor.at.load(f);
        start.load(f);
        f.instruction(&Instruction::I32Sub);
        used.store(f);
        used.load(f);
        self.open_frame(ControlFrameKind::If, f);
        construction.copy_units_range_from(zero, &cursor.units, start, used, s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(34));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        cursor.advance(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        // Small runs between escapes are cheaper to write directly than
        // dispatching a scan and a bulk copy for each one.
        unit.load(f);
        f.instruction(&Instruction::I32Const(92));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        cursor.advance(f);
        let decoded = s.reserve_i32_local(f);
        self.emit_json_escape(cursor, unit, decoded, realm, message, f)?;
        decoded.load(f);
        unit.store(f);
        s.release_i32_local(decoded, f);
        f.instruction(&Instruction::Else);
        unit.load(f);
        f.instruction(&Instruction::I32Const(32));
        f.instruction(&Instruction::I32LtU);
        unit.load(f);
        f.instruction(&Instruction::I32Const(-1));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_bad_text(realm, message, f)?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        copy_runs.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let from = s.reserve_i32_local(f);
        cursor.at.load(f);
        from.store(f);
        self.emit_json_string_run(cursor, unit, f);
        let count = s.reserve_i32_local(f);
        cursor.at.load(f);
        from.load(f);
        f.instruction(&Instruction::I32Sub);
        count.store(f);
        construction.copy_units_range_from(used, &cursor.units, from, count, s, f);
        used.load(f);
        count.load(f);
        f.instruction(&Instruction::I32Add);
        used.store(f);
        s.release_i32_local(count, f);
        s.release_i32_local(from, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        cursor.advance(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        construction.write(used, unit, s, f);
        used.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        used.store(f);
        cursor.peek(unit, s, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let string = s
            .reserve_gc_local(f)
            .initialize(construction.publish_prefix(used, s, f), f);
        s.release_i32_local(zero, f);
        s.release_i32_local(used, f);
        s.release_i32_local(copy_runs, f);
        s.release_i32_local(capacity, f);
        Ok(string)
    }

    /// Decodes the escape after a consumed backslash into `decoded`.
    fn emit_json_escape(
        &mut self,
        cursor: &JsonCursor<'_>,
        unit: I32Local,
        decoded: I32Local,
        realm: &GcLocal<RealmRecord>,
        message: RuntimeErrorMessage,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, f);
        cursor.peek(unit, s, f);
        cursor.advance(f);

        // A quote, slash or backslash decodes to itself.
        for escape in [34, 47, 92] {
            unit.load(f);
            f.instruction(&Instruction::I32Const(escape));
            f.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, f);
            unit.load(f);
            decoded.store(f);
            self.emit_branch_to_target(done, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }

        // For 'b' through 't', three bits per ASCII position are enough to
        // encode the five control characters as (decoded - 7). A zero
        // entry is invalid. Range-check before shifting modulo 64.
        const CONTROL_ESCAPES: i64 = 1
            | (5 << ((b'f' - b'b') * 3))
            | (3 << ((b'n' - b'b') * 3))
            | (6 << ((b'r' - b'b') * 3))
            | (2 << ((b't' - b'b') * 3));
        let index = s.reserve_i32_local(f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b'b')));
        f.instruction(&Instruction::I32Sub);
        index.store(f);
        index.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b't' - b'b')));
        f.instruction(&Instruction::I32LeU);
        self.open_frame(ControlFrameKind::If, f);
        f.instruction(&Instruction::I64Const(CONTROL_ESCAPES));
        index.load(f);
        f.instruction(&Instruction::I32Const(3));
        f.instruction(&Instruction::I32Mul);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I32WrapI64);
        f.instruction(&Instruction::I32Const(7));
        f.instruction(&Instruction::I32And);
        decoded.store(f);
        decoded.load(f);
        self.open_frame(ControlFrameKind::If, f);
        decoded.load(f);
        f.instruction(&Instruction::I32Const(7));
        f.instruction(&Instruction::I32Add);
        decoded.store(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(index, f);

        unit.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b'u')));
        f.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_bad_text(realm, message, f)?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        cursor.end.load(f);
        cursor.at.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(4));
        f.instruction(&Instruction::I32LtU);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_bad_text(realm, message, f)?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        let numeric = s.reserve_i32_local(f);
        let alpha = s.reserve_i32_local(f);
        let is_numeric = s.reserve_i32_local(f);
        let invalid = s.reserve_i32_local(f);
        invalid.set_constant(0, f);
        decoded.set_constant(0, f);
        for _ in 0..4 {
            s.array_type::<CodeUnitArray>()
                .read(&cursor.units, cursor.at, s, f)
                .store(unit, f);
            cursor.advance(f);
            unit.load(f);
            f.instruction(&Instruction::I32Const(i32::from(b'0')));
            f.instruction(&Instruction::I32Sub);
            numeric.store(f);
            numeric.load(f);
            f.instruction(&Instruction::I32Const(9));
            f.instruction(&Instruction::I32LeU);
            is_numeric.store(f);
            unit.load(f);
            f.instruction(&Instruction::I32Const(0x20));
            f.instruction(&Instruction::I32Or);
            f.instruction(&Instruction::I32Const(i32::from(b'a')));
            f.instruction(&Instruction::I32Sub);
            alpha.store(f);
            alpha.load(f);
            f.instruction(&Instruction::I32Const(5));
            f.instruction(&Instruction::I32LeU);
            is_numeric.load(f);
            f.instruction(&Instruction::I32Or);
            f.instruction(&Instruction::I32Eqz);
            invalid.load(f);
            f.instruction(&Instruction::I32Or);
            invalid.store(f);

            decoded.load(f);
            f.instruction(&Instruction::I32Const(4));
            f.instruction(&Instruction::I32Shl);
            numeric.load(f);
            alpha.load(f);
            f.instruction(&Instruction::I32Const(10));
            f.instruction(&Instruction::I32Add);
            is_numeric.load(f);
            f.instruction(&Instruction::Select);
            f.instruction(&Instruction::I32Or);
            decoded.store(f);
        }
        invalid.load(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_bad_text(realm, message, f)?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        for local in [invalid, is_numeric, alpha, numeric] {
            s.release_i32_local(local, f);
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }
}
