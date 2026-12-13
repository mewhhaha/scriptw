//! JSON Strings: unescaped tokens copy straight from the source backing.
//! Escaped tokens decode via the shared runtime helper into an exact-length
//! backing with zero over-allocation or prefix trimming.
use super::parse_cursor::JsonCursor;
use super::*;

const JSON_ESCAPED_ERROR_UNTERMINATED: i64 = 1;
const JSON_ESCAPED_ERROR_CONTROL: i64 = 2;
const JSON_ESCAPED_ERROR_INVALID_ESCAPE: i64 = 3;
const JSON_ESCAPED_ERROR_INVALID_UNICODE: i64 = 4;

/// For `'b'` through `'t'`, three bits per ASCII position encode the five
/// control escapes (`\b`, `\f`, `\n`, `\r`, `\t`) as `(decoded - 7)`. A zero
/// entry is invalid. Range-check `(unit - b'b') <= (b't' - b'b')` before
/// shifting modulo 64.
const JSON_CONTROL_ESCAPES: i64 = 1
    | (5 << ((b'f' - b'b') * 3))
    | (3 << ((b'n' - b'b') * 3))
    | (6 << ((b'r' - b'b') * 3))
    | (2 << ((b't' - b'b') * 3));

/// Single-bit validity mask for `'b'..='t'` control escapes in Pass 1
/// (`\b`=0, `\f`=4, `\n`=12, `\r`=16, `\t`=18). Range-check
/// `(unit - b'b') <= (b't' - b'b')` before shifting modulo 32.
const JSON_CONTROL_ESCAPE_MASK: i32 = (1 << 0)
    | (1 << (b'f' - b'b'))
    | (1 << (b'n' - b'b'))
    | (1 << (b'r' - b'b'))
    | (1 << (b't' - b'b'));

fn emit_json_escaped_error(
    out: &ValueLocals,
    error_code: i64,
    done: crate::LabelDepth,
    f: &mut Function,
) {
    out.tag()
        .set_constant(WasmRuntimeValueTag::Undefined.tag(), f);
    out.scalar().set_constant(error_code, f);
    out.reference().clear(f);
    f.branch_to_label(done);
}

fn emit_json_escaped_success(
    out: &ValueLocals,
    closing_quote: I32Local,
    construction: StringConstruction,
    s: &RuntimeSchema,
    f: &mut Function,
) {
    out.tag().set_constant(WasmRuntimeValueTag::String.tag(), f);
    closing_quote.load(f);
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32Add);
    f.instruction(&Instruction::I64ExtendI32U);
    out.scalar().store(f);
    let _ = construction.publish(s, f);
    out.reference().store(f);
}

/// Validates and decodes the escape starting at `bs` (`source[bs] == '\\'`).
/// On success, writes the decoded UTF-16 code unit to `decoded` and the index
/// immediately after the escape (`bs + 2` or `bs + 6`) to `after`. On syntax
/// error, writes the error status into `out` and branches to `done`.
#[allow(clippy::too_many_arguments)]
fn emit_decode_checked_escape(
    source: &GcLocal<CodeUnitArray>,
    bs: I32Local,
    end: I32Local,
    decoded: I32Local,
    after: I32Local,
    out: &ValueLocals,
    done: crate::LabelDepth,
    s: &RuntimeSchema,
    f: &mut Function,
) {
    bs.load(f);
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32Add);
    after.store(f);
    after.load(f);
    end.load(f);
    f.instruction(&Instruction::I32GeU);
    f.instruction(&Instruction::If(BlockType::Empty));
    emit_json_escaped_error(out, JSON_ESCAPED_ERROR_UNTERMINATED, done, f);
    f.instruction(&Instruction::End);

    let esc = s.reserve_i32_local(f);
    s.array_type::<CodeUnitArray>()
        .read(source, after, s, f)
        .store(esc, f);

    f.instruction(&Instruction::Block(BlockType::Empty));
    let escape_done = f.label_depth();

    // `\"`, `\\`, and `\/` decode to themselves.
    esc.load(f);
    f.instruction(&Instruction::I32Const(34));
    f.instruction(&Instruction::I32Eq);
    esc.load(f);
    f.instruction(&Instruction::I32Const(92));
    f.instruction(&Instruction::I32Eq);
    f.instruction(&Instruction::I32Or);
    esc.load(f);
    f.instruction(&Instruction::I32Const(47));
    f.instruction(&Instruction::I32Eq);
    f.instruction(&Instruction::I32Or);
    f.instruction(&Instruction::If(BlockType::Empty));
    esc.load(f);
    decoded.store(f);
    after.load(f);
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32Add);
    after.store(f);
    f.branch_to_label(escape_done);
    f.instruction(&Instruction::End);

    let index = s.reserve_i32_local(f);
    esc.load(f);
    f.instruction(&Instruction::I32Const(i32::from(b'b')));
    f.instruction(&Instruction::I32Sub);
    index.store(f);
    index.load(f);
    f.instruction(&Instruction::I32Const(i32::from(b't' - b'b')));
    f.instruction(&Instruction::I32LeU);
    f.instruction(&Instruction::If(BlockType::Empty));
    f.instruction(&Instruction::I64Const(JSON_CONTROL_ESCAPES));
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
    f.instruction(&Instruction::If(BlockType::Empty));
    decoded.load(f);
    f.instruction(&Instruction::I32Const(7));
    f.instruction(&Instruction::I32Add);
    decoded.store(f);
    after.load(f);
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32Add);
    after.store(f);
    f.branch_to_label(escape_done);
    f.instruction(&Instruction::End);
    f.instruction(&Instruction::End);
    s.release_i32_local(index, f);

    esc.load(f);
    f.instruction(&Instruction::I32Const(i32::from(b'u')));
    f.instruction(&Instruction::I32Ne);
    f.instruction(&Instruction::If(BlockType::Empty));
    emit_json_escaped_error(out, JSON_ESCAPED_ERROR_INVALID_ESCAPE, done, f);
    f.instruction(&Instruction::End);

    // Advance past `'u'` (`bs + 2 <= end`) and require four hex digits.
    after.load(f);
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32Add);
    after.store(f);
    end.load(f);
    after.load(f);
    f.instruction(&Instruction::I32Sub);
    f.instruction(&Instruction::I32Const(4));
    f.instruction(&Instruction::I32LtU);
    f.instruction(&Instruction::If(BlockType::Empty));
    emit_json_escaped_error(out, JSON_ESCAPED_ERROR_UNTERMINATED, done, f);
    f.instruction(&Instruction::End);

    let numeric = s.reserve_i32_local(f);
    let alpha = s.reserve_i32_local(f);
    let is_numeric = s.reserve_i32_local(f);
    let invalid = s.reserve_i32_local(f);
    invalid.set_constant(0, f);
    decoded.set_constant(0, f);
    for _ in 0..4 {
        s.array_type::<CodeUnitArray>()
            .read(source, after, s, f)
            .store(esc, f);
        after.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        after.store(f);
        esc.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b'0')));
        f.instruction(&Instruction::I32Sub);
        numeric.store(f);
        numeric.load(f);
        f.instruction(&Instruction::I32Const(9));
        f.instruction(&Instruction::I32LeU);
        is_numeric.store(f);
        esc.load(f);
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
    f.instruction(&Instruction::If(BlockType::Empty));
    emit_json_escaped_error(out, JSON_ESCAPED_ERROR_INVALID_UNICODE, done, f);
    f.instruction(&Instruction::End);
    for local in [invalid, is_numeric, alpha, numeric] {
        s.release_i32_local(local, f);
    }
    f.instruction(&Instruction::End);
    s.release_i32_local(esc, f);
}

/// Decodes a Pass-1-validated escape whose backslash was already consumed:
/// `pos` points at the escape character (`bs + 1`) and advances past the escape
/// (`bs + 2` or `bs + 6`). Writes the decoded UTF-16 code unit into `out_unit`.
fn emit_decode_valid_escape_after_backslash(
    source: &GcLocal<CodeUnitArray>,
    pos: I32Local,
    out_unit: I32Local,
    s: &RuntimeSchema,
    f: &mut Function,
) {
    s.array_type::<CodeUnitArray>()
        .read(source, pos, s, f)
        .store(out_unit, f);
    pos.load(f);
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32Add);
    pos.store(f);

    // Valid escapes below `'b'` (98) are `"` (34), `/` (47), and `\` (92),
    // which decode to themselves.
    out_unit.load(f);
    f.instruction(&Instruction::I32Const(i32::from(b'b')));
    f.instruction(&Instruction::I32GeU);
    f.instruction(&Instruction::If(BlockType::Empty));
    out_unit.load(f);
    f.instruction(&Instruction::I32Const(i32::from(b'u')));
    f.instruction(&Instruction::I32Ne);
    f.instruction(&Instruction::If(BlockType::Empty));
    // Valid escapes in `'b'..='t'` are `b`, `f`, `n`, `r`, `t`.
    f.instruction(&Instruction::I64Const(JSON_CONTROL_ESCAPES));
    out_unit.load(f);
    f.instruction(&Instruction::I32Const(i32::from(b'b')));
    f.instruction(&Instruction::I32Sub);
    f.instruction(&Instruction::I32Const(3));
    f.instruction(&Instruction::I32Mul);
    f.instruction(&Instruction::I64ExtendI32U);
    f.instruction(&Instruction::I64ShrU);
    f.instruction(&Instruction::I32WrapI64);
    f.instruction(&Instruction::I32Const(7));
    f.instruction(&Instruction::I32And);
    f.instruction(&Instruction::I32Const(7));
    f.instruction(&Instruction::I32Add);
    out_unit.store(f);
    f.instruction(&Instruction::Else);
    // Valid `\uXXXX`: four verified ASCII hex digits at `pos..pos + 4`.
    // For `[0-9A-Fa-f]`, `(d & 0xF) + ((d >> 6) * 9)` yields the exact nibble.
    let digit = s.reserve_i32_local(f);
    for first in [true, false, false, false] {
        s.array_type::<CodeUnitArray>()
            .read(source, pos, s, f)
            .store(digit, f);
        pos.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        pos.store(f);
        if !first {
            out_unit.load(f);
            f.instruction(&Instruction::I32Const(4));
            f.instruction(&Instruction::I32Shl);
        }
        digit.load(f);
        f.instruction(&Instruction::I32Const(0x0F));
        f.instruction(&Instruction::I32And);
        digit.load(f);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        f.instruction(&Instruction::I32Const(9));
        f.instruction(&Instruction::I32Mul);
        f.instruction(&Instruction::I32Add);
        if !first {
            f.instruction(&Instruction::I32Or);
        }
        out_unit.store(f);
    }
    s.release_i32_local(digit, f);
    f.instruction(&Instruction::End);
    f.instruction(&Instruction::End);
}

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
        let s = self.runtime_schema();
        if cursor.pruned_utf16_only {
            let units = s
                .reserve_gc_local(f)
                .initialize(cursor.units.load(s, f).require_non_null(f), f);
            self.emit_json_plain_run_from(&units, cursor.at, cursor.end, unit, f);
            units.clear(f);
            return;
        }
        cursor.bytes.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let units = s
            .reserve_gc_local(f)
            .initialize(cursor.units.load(s, f).require_non_null(f), f);
        self.emit_json_plain_run_from(&units, cursor.at, cursor.end, unit, f);
        units.clear(f);
        f.instruction(&Instruction::Else);
        let bytes = s
            .reserve_gc_local(f)
            .initialize(cursor.bytes.load(s, f).require_non_null(f), f);
        self.emit_json_plain_run_latin1_from(&bytes, cursor.at, cursor.end, unit, f);
        bytes.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    /// Latin-1 variant: advances `pos` (`pos <= end`) over plain JSON string
    /// bytes using an 8-byte inline prefix then 16B SIMD `JsonParsePlainRunLatin1`,
    /// leaving the first stopping byte (`"`, `\`, `< 0x20`, or -1 at `end`) in `unit`.
    fn emit_json_plain_run_latin1_from(
        &mut self,
        bytes: &GcLocal<ByteArray>,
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
        s.array_type::<ByteArray>()
            .read(bytes, pos, s, f)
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
                crate::runtime_helpers::JsonParsePlainRunLatin1Arguments::new(bytes, pos, end),
                base,
                f,
            )
            .store(pos, f);
            pos.load(f);
            end.load(f);
            f.instruction(&Instruction::I32LtU);
            self.open_frame(ControlFrameKind::If, f);
            s.array_type::<ByteArray>()
                .read(bytes, pos, s, f)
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
        let s = self.runtime_schema();
        if self.is_pruned_for_size() {
            if let Some(base) = self.runtime_helper_base {
                unit.set_constant(-1, f);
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
                return;
            }
        }
        const INLINE_PREFIX: i32 = 8;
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

    /// Shared runtime helper body for decoding an escaped JSON string whose
    /// leading plain span `start..first_backslash` is already validated and
    /// where `source[first_backslash] == '\\'`.
    ///
    /// Leaves a `Value` (`[tag: I32, scalar: I64, reference: EqRef]`) on the
    /// stack:
    /// - Success: `tag = WasmRuntimeValueTag::String.tag()`,
    ///   `scalar = i64.extend_i32_u(closing_quote + 1)`,
    ///   `reference = StringValue`.
    /// - Syntax error: `tag = WasmRuntimeValueTag::Undefined.tag()`,
    ///   `scalar = error_code` (1 = unterminated, 2 = unescaped control `< 0x20`,
    ///   3 = invalid escape character, 4 = invalid `\uXXXX` hex escape),
    ///   `reference = ref.null eq`.
    pub(crate) fn compile_json_parse_escaped_string_helper(
        &mut self,
        parameters: &crate::runtime_helpers::JsonParseEscapedStringParameters,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let base = self.runtime_helper_base.ok_or_else(|| {
            EmitError::unsupported("json_parse_escaped_string helper requires runtime helpers")
        })?;
        let s = self.runtime_schema();
        let source = &parameters.source;
        let start = parameters.start;
        let first_backslash = parameters.first_backslash;
        let end = parameters.end;

        let out = s.reserve_value_local(f);
        let decoded1 = s.reserve_i32_local(f);
        let after1 = s.reserve_i32_local(f);
        let p1 = s.reserve_i32_local(f);
        let stop_unit = s.reserve_i32_local(f);

        f.instruction(&Instruction::Block(BlockType::Empty));
        let done = f.label_depth();

        // Decode and validate escape #1 immediately at `first_backslash`.
        emit_decode_checked_escape(
            source,
            first_backslash,
            end,
            decoded1,
            after1,
            &out,
            done,
            s,
            f,
        );

        // Scan the plain span after escape #1 (`INLINE_PREFIX = 8` then at most
        // one call to `JsonParsePlainRun`).
        after1.load(f);
        p1.store(f);
        self.emit_json_plain_run_from(source, p1, end, stop_unit, f);

        // Single-escape exact-length fast path: `p1 < end && source[p1] == '"'`.
        // Allocates the exact final backing once and publishes directly.
        stop_unit.load(f);
        f.instruction(&Instruction::I32Const(34));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::If(BlockType::Empty));
        {
            let prefix_len = s.reserve_i32_local(f);
            let tail_len = s.reserve_i32_local(f);
            let exact_len = s.reserve_i32_local(f);
            first_backslash.load(f);
            start.load(f);
            f.instruction(&Instruction::I32Sub);
            prefix_len.store(f);
            p1.load(f);
            after1.load(f);
            f.instruction(&Instruction::I32Sub);
            tail_len.store(f);
            prefix_len.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            tail_len.load(f);
            f.instruction(&Instruction::I32Add);
            exact_len.store(f);

            let construction = StringConstruction::allocate(s, s.reserve_gc_local(f), exact_len, f);
            prefix_len.load(f);
            f.instruction(&Instruction::If(BlockType::Empty));
            let zero = s.reserve_i32_local(f);
            zero.set_constant(0, f);
            construction.copy_units_range_from(zero, source, start, prefix_len, s, f);
            s.release_i32_local(zero, f);
            f.instruction(&Instruction::End);
            construction.write(prefix_len, decoded1, s, f);
            tail_len.load(f);
            f.instruction(&Instruction::If(BlockType::Empty));
            let tail_dst = s.reserve_i32_local(f);
            prefix_len.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            tail_dst.store(f);
            construction.copy_units_range_from(tail_dst, source, after1, tail_len, s, f);
            s.release_i32_local(tail_dst, f);
            f.instruction(&Instruction::End);

            emit_json_escaped_success(&out, p1, construction, s, f);
            for local in [exact_len, tail_len, prefix_len] {
                s.release_i32_local(local, f);
            }
            f.branch_to_label(done);
        }
        f.instruction(&Instruction::End);

        // Anything other than `\\` here is EOF (-1) or an unescaped control unit (< 0x20).
        stop_unit.load(f);
        f.instruction(&Instruction::I32Const(92));
        f.instruction(&Instruction::I32Ne);
        f.instruction(&Instruction::If(BlockType::Empty));
        stop_unit.load(f);
        f.instruction(&Instruction::I32Const(-1));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::If(BlockType::Empty));
        emit_json_escaped_error(&out, JSON_ESCAPED_ERROR_UNTERMINATED, done, f);
        f.instruction(&Instruction::Else);
        emit_json_escaped_error(&out, JSON_ESCAPED_ERROR_CONTROL, done, f);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);

        // Multi-escape path (`p1 < end && source[p1] == '\\'`).
        // Pass 1 validates every remaining escape and plain span to obtain the
        // exact closing quote, decoded length (`raw_len - reduction`), and
        // escape count before allocating once.
        let reduction = s.reserve_i32_local(f);
        after1.load(f);
        first_backslash.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        reduction.store(f);

        let escape_count = s.reserve_i32_local(f);
        escape_count.set_constant(1, f);

        let scan = s.reserve_i32_local(f);
        p1.load(f);
        scan.store(f);

        let esc = s.reserve_i32_local(f);
        f.instruction(&Instruction::Block(BlockType::Empty));
        let pass1_done = f.label_depth();
        f.instruction(&Instruction::Loop(BlockType::Empty));
        let pass1_loop = f.label_depth();

        // Precondition: `scan < end && source[scan] == '\\'`.
        escape_count.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        escape_count.store(f);

        // Advance to `bs + 1` and validate the escape.
        scan.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        scan.store(f);
        scan.load(f);
        end.load(f);
        f.instruction(&Instruction::I32GeU);
        f.instruction(&Instruction::If(BlockType::Empty));
        emit_json_escaped_error(&out, JSON_ESCAPED_ERROR_UNTERMINATED, done, f);
        f.instruction(&Instruction::End);

        s.array_type::<CodeUnitArray>()
            .read(source, scan, s, f)
            .store(esc, f);

        esc.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b'u')));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::If(BlockType::Empty));
        // `\uXXXX`: advance past `'u'` (`bs + 2 <= end`), require 4 hex digits.
        scan.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        scan.store(f);
        end.load(f);
        scan.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(4));
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        emit_json_escaped_error(&out, JSON_ESCAPED_ERROR_UNTERMINATED, done, f);
        f.instruction(&Instruction::End);
        let invalid = s.reserve_i32_local(f);
        invalid.set_constant(0, f);
        for _ in 0..4 {
            s.array_type::<CodeUnitArray>()
                .read(source, scan, s, f)
                .store(esc, f);
            scan.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            scan.store(f);
            esc.load(f);
            f.instruction(&Instruction::I32Const(i32::from(b'0')));
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Const(9));
            f.instruction(&Instruction::I32LeU);
            esc.load(f);
            f.instruction(&Instruction::I32Const(0x20));
            f.instruction(&Instruction::I32Or);
            f.instruction(&Instruction::I32Const(i32::from(b'a')));
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Const(5));
            f.instruction(&Instruction::I32LeU);
            f.instruction(&Instruction::I32Or);
            f.instruction(&Instruction::I32Eqz);
            invalid.load(f);
            f.instruction(&Instruction::I32Or);
            invalid.store(f);
        }
        invalid.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        emit_json_escaped_error(&out, JSON_ESCAPED_ERROR_INVALID_UNICODE, done, f);
        f.instruction(&Instruction::End);
        s.release_i32_local(invalid, f);
        reduction.load(f);
        f.instruction(&Instruction::I32Const(5));
        f.instruction(&Instruction::I32Add);
        reduction.store(f);
        f.instruction(&Instruction::Else);
        // Simple escape: must be `"`, `\`, `/`, `b`, `f`, `n`, `r`, or `t`.
        let valid = s.reserve_i32_local(f);
        esc.load(f);
        f.instruction(&Instruction::I32Const(34));
        f.instruction(&Instruction::I32Eq);
        esc.load(f);
        f.instruction(&Instruction::I32Const(92));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32Or);
        esc.load(f);
        f.instruction(&Instruction::I32Const(47));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32Or);
        valid.store(f);
        valid.load(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::If(BlockType::Empty));
        let index = s.reserve_i32_local(f);
        esc.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b'b')));
        f.instruction(&Instruction::I32Sub);
        index.store(f);
        index.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b't' - b'b')));
        f.instruction(&Instruction::I32LeU);
        f.instruction(&Instruction::If(BlockType::Empty));
        f.instruction(&Instruction::I32Const(JSON_CONTROL_ESCAPE_MASK));
        index.load(f);
        f.instruction(&Instruction::I32ShrU);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32And);
        valid.store(f);
        f.instruction(&Instruction::End);
        s.release_i32_local(index, f);
        valid.load(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::If(BlockType::Empty));
        emit_json_escaped_error(&out, JSON_ESCAPED_ERROR_INVALID_ESCAPE, done, f);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        s.release_i32_local(valid, f);
        scan.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        scan.store(f);
        reduction.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        reduction.store(f);
        f.instruction(&Instruction::End);

        // Scan the plain span after this escape.
        self.emit_json_plain_run_from(source, scan, end, stop_unit, f);
        stop_unit.load(f);
        f.instruction(&Instruction::I32Const(92));
        f.instruction(&Instruction::I32Eq);
        f.branch_if_to_label(pass1_loop);
        stop_unit.load(f);
        f.instruction(&Instruction::I32Const(34));
        f.instruction(&Instruction::I32Eq);
        f.branch_if_to_label(pass1_done);
        stop_unit.load(f);
        f.instruction(&Instruction::I32Const(-1));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::If(BlockType::Empty));
        emit_json_escaped_error(&out, JSON_ESCAPED_ERROR_UNTERMINATED, done, f);
        f.instruction(&Instruction::Else);
        emit_json_escaped_error(&out, JSON_ESCAPED_ERROR_CONTROL, done, f);
        f.instruction(&Instruction::End);

        f.instruction(&Instruction::End); // end pass1_loop
        f.instruction(&Instruction::End); // end pass1_done
        s.release_i32_local(esc, f);

        // Pass 2: `start..closing_quote` (`scan == closing_quote`) is fully
        // validated. Allocate exact final length and fill with zero error, EOF,
        // control, or quote checks.
        let closing_quote = scan;
        let raw_len = s.reserve_i32_local(f);
        closing_quote.load(f);
        start.load(f);
        f.instruction(&Instruction::I32Sub);
        raw_len.store(f);

        let exact_len = s.reserve_i32_local(f);
        raw_len.load(f);
        reduction.load(f);
        f.instruction(&Instruction::I32Sub);
        exact_len.store(f);
        s.release_i32_local(reduction, f);

        let construction = StringConstruction::allocate(s, s.reserve_gc_local(f), exact_len, f);
        s.release_i32_local(exact_len, f);

        // Copy validated prefix `source[start..first_backslash]`, write
        // `decoded1`, and copy the already-scanned span `source[after1..p1]`.
        let out_pos = s.reserve_i32_local(f);
        first_backslash.load(f);
        start.load(f);
        f.instruction(&Instruction::I32Sub);
        out_pos.store(f);
        out_pos.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let zero = s.reserve_i32_local(f);
        zero.set_constant(0, f);
        construction.copy_units_range_from(zero, source, start, out_pos, s, f);
        s.release_i32_local(zero, f);
        f.instruction(&Instruction::End);
        construction.write(out_pos, decoded1, s, f);
        out_pos.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        out_pos.store(f);

        let mid_len = s.reserve_i32_local(f);
        p1.load(f);
        after1.load(f);
        f.instruction(&Instruction::I32Sub);
        mid_len.store(f);
        mid_len.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        construction.copy_units_range_from(out_pos, source, after1, mid_len, s, f);
        out_pos.load(f);
        mid_len.load(f);
        f.instruction(&Instruction::I32Add);
        out_pos.store(f);
        f.instruction(&Instruction::End);
        s.release_i32_local(mid_len, f);

        // Pass 2 starts at `pos = p1` (`pos < closing_quote && source[pos] == '\\'`).
        let pos = p1;
        let unit = stop_unit;

        // Sparse (`(raw_len >> 4) > escape_count`): locate each subsequent `\`
        // with `CodeUnitFind` and bulk-copy plain spans.
        // Dense: tight register-resident loop with one branch per plain unit.
        if !self.is_pruned_for_size() {
            raw_len.load(f);
            f.instruction(&Instruction::I32Const(4));
            f.instruction(&Instruction::I32ShrU);
            escape_count.load(f);
            f.instruction(&Instruction::I32GtU);
            f.instruction(&Instruction::If(BlockType::Empty));
            {
                let remaining_escapes = escape_count;
                remaining_escapes.load(f);
                f.instruction(&Instruction::I32Const(1));
                f.instruction(&Instruction::I32Sub);
                remaining_escapes.store(f);

                let next_bs = s.reserve_i32_local(f);
                let span = s.reserve_i32_local(f);
                f.instruction(&Instruction::Block(BlockType::Empty));
                let sparse_done = f.label_depth();
                f.instruction(&Instruction::Loop(BlockType::Empty));
                let sparse_loop = f.label_depth();

                // Precondition: `pos < closing_quote && source[pos] == '\\'` and
                // `remaining_escapes >= 1`.
                pos.load(f);
                f.instruction(&Instruction::I32Const(1));
                f.instruction(&Instruction::I32Add);
                pos.store(f);
                emit_decode_valid_escape_after_backslash(source, pos, unit, s, f);
                construction.write(out_pos, unit, s, f);
                out_pos.load(f);
                f.instruction(&Instruction::I32Const(1));
                f.instruction(&Instruction::I32Add);
                out_pos.store(f);

                remaining_escapes.load(f);
                f.instruction(&Instruction::I32Const(1));
                f.instruction(&Instruction::I32Sub);
                remaining_escapes.store(f);
                remaining_escapes.load(f);
                f.instruction(&Instruction::I32Eqz);
                f.instruction(&Instruction::If(BlockType::Empty));
                // Final escape decoded: remaining `pos..closing_quote` is plain.
                closing_quote.load(f);
                pos.load(f);
                f.instruction(&Instruction::I32Sub);
                span.store(f);
                span.load(f);
                f.instruction(&Instruction::If(BlockType::Empty));
                construction.copy_units_range_from(out_pos, source, pos, span, s, f);
                f.instruction(&Instruction::End);
                f.branch_to_label(sparse_done);
                f.instruction(&Instruction::End);

                // Another escape exists in `pos..closing_quote`. Skip `CodeUnitFind`
                // on adjacent escapes (e.g. `\r\n`, `\uD83D\uDCA7`).
                s.array_type::<CodeUnitArray>()
                    .read(source, pos, s, f)
                    .store(unit, f);
                unit.load(f);
                f.instruction(&Instruction::I32Const(0x5C));
                f.instruction(&Instruction::I32Ne);
                f.instruction(&Instruction::If(BlockType::Empty));
                s.call_helper(
                    crate::runtime_helpers::CodeUnitFindArguments::new(
                        source,
                        pos,
                        closing_quote,
                        GcIndex::Constant(0x5C),
                    ),
                    base,
                    f,
                )
                .store(next_bs, f);
                next_bs.load(f);
                pos.load(f);
                f.instruction(&Instruction::I32Sub);
                span.store(f);
                construction.copy_units_range_from(out_pos, source, pos, span, s, f);
                out_pos.load(f);
                span.load(f);
                f.instruction(&Instruction::I32Add);
                out_pos.store(f);
                next_bs.load(f);
                pos.store(f);
                f.instruction(&Instruction::End);
                f.branch_to_label(sparse_loop);

                f.instruction(&Instruction::End); // end sparse_loop
                f.instruction(&Instruction::End); // end sparse_done
                s.release_i32_local(span, f);
                s.release_i32_local(next_bs, f);
            }
            f.instruction(&Instruction::Else);
        }
        {
            // Dense Pass 2: tight register-resident loop with one branch per
            // plain unit (`pos < closing_quote` holds at entry).
            f.instruction(&Instruction::Loop(BlockType::Empty));
            let dense_loop = f.label_depth();
            s.array_type::<CodeUnitArray>()
                .read(source, pos, s, f)
                .store(unit, f);
            pos.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            pos.store(f);
            unit.load(f);
            f.instruction(&Instruction::I32Const(0x5C));
            f.instruction(&Instruction::I32Eq);
            f.instruction(&Instruction::If(BlockType::Empty));
            emit_decode_valid_escape_after_backslash(source, pos, unit, s, f);
            f.instruction(&Instruction::End);
            construction.write(out_pos, unit, s, f);
            out_pos.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            out_pos.store(f);
            pos.load(f);
            closing_quote.load(f);
            f.instruction(&Instruction::I32LtU);
            f.branch_if_to_label(dense_loop);
            f.instruction(&Instruction::End); // end dense_loop
        }
        if !self.is_pruned_for_size() {
            f.instruction(&Instruction::End);
        }

        emit_json_escaped_success(&out, closing_quote, construction, s, f);
        for local in [out_pos, raw_len, closing_quote, escape_count] {
            s.release_i32_local(local, f);
        }

        f.instruction(&Instruction::End); // end done
        out.emit(f);
        out.clear(f);
        for local in [stop_unit, p1, after1, decoded1] {
            s.release_i32_local(local, f);
        }
        Ok(())
    }

    /// Decodes a token whose first run, `start..at`, stopped at `unit`, which
    /// is not `"`. Latin-1 inputs decode directly into a `Latin1String` (lazily
    /// widening only the decoded output if a `\uXXXX > 0xFF` escape appears);
    /// UTF-16 inputs delegate to the exact-length escaped-string helper when
    /// runtime helpers are available.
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
        let result = s
            .reserve_gc_local::<StringValue, Nullable>(f)
            .initialize_null(s, f);

        if cursor.pruned_utf16_only {
            if let Some(base) = self.runtime_helper_base {
                let src_units = s
                    .reserve_gc_local(f)
                    .initialize(cursor.units.load(s, f).require_non_null(f), f);
                let parsed = s.reserve_value_local(f);
                s.call_helper(
                    crate::runtime_helpers::JsonParseEscapedStringArguments::new(
                        &src_units, start, cursor.at, cursor.end,
                    ),
                    base,
                    f,
                )
                .store(&parsed, f);
                parsed.tag().load(f);
                f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
                f.instruction(&Instruction::I32Ne);
                self.open_frame(ControlFrameKind::If, f);
                self.emit_json_bad_text(realm, message, f)?;
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                parsed.scalar().load(f);
                f.instruction(&Instruction::I32WrapI64);
                cursor.at.store(f);
                result.replace(parsed.cast_reference::<StringValue>(s, f).nullable(), f);
                parsed.clear(f);
                src_units.clear(f);
                let string = s
                    .reserve_gc_local(f)
                    .initialize(result.load(s, f).require_non_null(f), f);
                result.clear(f);
                return Ok(string);
            }
        }

        cursor.bytes.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        {
            // UTF-16 source input
            let src_units = s
                .reserve_gc_local(f)
                .initialize(cursor.units.load(s, f).require_non_null(f), f);
            if let Some(base) = self.runtime_helper_base {
                let parsed = s.reserve_value_local(f);
                s.call_helper(
                    crate::runtime_helpers::JsonParseEscapedStringArguments::new(
                        &src_units, start, cursor.at, cursor.end,
                    ),
                    base,
                    f,
                )
                .store(&parsed, f);
                parsed.tag().load(f);
                f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
                f.instruction(&Instruction::I32Ne);
                self.open_frame(ControlFrameKind::If, f);
                self.emit_json_bad_text(realm, message, f)?;
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                parsed.scalar().load(f);
                f.instruction(&Instruction::I32WrapI64);
                cursor.at.store(f);
                result.replace(parsed.cast_reference::<StringValue>(s, f).nullable(), f);
                parsed.clear(f);
            } else {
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
                self.emit_json_plain_run_from(&src_units, scan, cursor.end, probe, f);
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
                let construction =
                    StringConstruction::allocate(s, s.reserve_gc_local(f), capacity, f);
                let used = s.reserve_i32_local(f);
                let zero = s.reserve_i32_local(f);
                zero.set_constant(0, f);
                cursor.at.load(f);
                start.load(f);
                f.instruction(&Instruction::I32Sub);
                used.store(f);
                used.load(f);
                self.open_frame(ControlFrameKind::If, f);
                construction.copy_units_range_from(zero, &src_units, start, used, s, f);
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
                self.emit_json_plain_run_from(&src_units, cursor.at, cursor.end, unit, f);
                let count = s.reserve_i32_local(f);
                cursor.at.load(f);
                from.load(f);
                f.instruction(&Instruction::I32Sub);
                count.store(f);
                construction.copy_units_range_from(used, &src_units, from, count, s, f);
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
                result.replace(construction.publish_prefix(used, s, f).nullable(), f);
                s.release_i32_local(zero, f);
                s.release_i32_local(used, f);
                s.release_i32_local(copy_runs, f);
                s.release_i32_local(capacity, f);
            }
            src_units.clear(f);
        }
        f.instruction(&Instruction::Else);
        {
            // Latin-1 source input: decode directly into a Latin-1 byte buffer
            // and lazily widen only this output string if a `\uXXXX > 0xFF`
            // escape is encountered.
            let src_bytes = s
                .reserve_gc_local(f)
                .initialize(cursor.bytes.load(s, f).require_non_null(f), f);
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
            self.emit_json_plain_run_latin1_from(&src_bytes, scan, cursor.end, probe, f);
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

            let latin1_buf = s
                .reserve_gc_local::<ByteArray, NonNullable>(f)
                .initialize(emit_byte_array_new(capacity, s, f), f);
            let utf16_buf = s
                .reserve_gc_local::<CodeUnitArray, Nullable>(f)
                .initialize_null(s, f);
            let used = s.reserve_i32_local(f);
            let zero = s.reserve_i32_local(f);
            zero.set_constant(0, f);
            cursor.at.load(f);
            start.load(f);
            f.instruction(&Instruction::I32Sub);
            used.store(f);
            used.load(f);
            self.open_frame(ControlFrameKind::If, f);
            emit_byte_copy(
                &latin1_buf,
                Some(zero),
                &src_bytes,
                Some(start),
                used,
                8,
                s,
                f,
            );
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
            // Lazily widen output buffer on the first >0xFF escape.
            unit.load(f);
            f.instruction(&Instruction::I32Const(0xFF));
            f.instruction(&Instruction::I32GtU);
            utf16_buf.load(s, f).is_null(f);
            f.instruction(&Instruction::I32And);
            self.open_frame(ControlFrameKind::If, f);
            let widened = s.reserve_gc_local(f).initialize(
                s.array_type::<CodeUnitArray>()
                    .filled(GcOperand::i32(0), capacity, f),
                f,
            );
            emit_latin1_widen_range(
                &widened,
                zero,
                &latin1_buf,
                zero,
                used,
                self.runtime_helper_base,
                s,
                f,
            );
            utf16_buf.replace(widened.load(s, f).nullable(), f);
            widened.clear(f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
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
            self.emit_json_plain_run_latin1_from(&src_bytes, cursor.at, cursor.end, unit, f);
            let count = s.reserve_i32_local(f);
            cursor.at.load(f);
            from.load(f);
            f.instruction(&Instruction::I32Sub);
            count.store(f);
            utf16_buf.load(s, f).is_null(f);
            self.open_frame(ControlFrameKind::If, f);
            emit_byte_copy(
                &latin1_buf,
                Some(used),
                &src_bytes,
                Some(from),
                count,
                8,
                s,
                f,
            );
            f.instruction(&Instruction::Else);
            let dst_u = s
                .reserve_gc_local(f)
                .initialize(utf16_buf.load(s, f).require_non_null(f), f);
            emit_latin1_widen_range(
                &dst_u,
                used,
                &src_bytes,
                from,
                count,
                self.runtime_helper_base,
                s,
                f,
            );
            dst_u.clear(f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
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

            utf16_buf.load(s, f).is_null(f);
            self.open_frame(ControlFrameKind::If, f);
            s.array_type::<ByteArray>()
                .write(&latin1_buf, used, GcOperand::i32_local(unit), s, f);
            f.instruction(&Instruction::Else);
            let dst_u = s
                .reserve_gc_local(f)
                .initialize(utf16_buf.load(s, f).require_non_null(f), f);
            crate::gc_types::emit_code_unit_write_unpublished(&dst_u, used, unit, s, f);
            dst_u.clear(f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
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

            utf16_buf.load(s, f).is_null(f);
            self.open_frame(ControlFrameKind::If, f);
            // Publish directly when within the zero-copy retention bound
            // (`capacity <= 64 || (capacity >> 2) <= used`), avoiding a second
            // ByteArray allocation + copy on short escaped tokens like `Oat \"milk\"`.
            capacity.load(f);
            f.instruction(&Instruction::I32Const(64));
            f.instruction(&Instruction::I32LeU);
            capacity.load(f);
            f.instruction(&Instruction::I32Const(2));
            f.instruction(&Instruction::I32ShrU);
            used.load(f);
            f.instruction(&Instruction::I32LeU);
            f.instruction(&Instruction::I32Or);
            self.open_frame(ControlFrameKind::If, f);
            result.replace(
                s.struct_type::<Latin1String>()
                    .publish_bytes(
                        GcOperand::i64(0),
                        GcOperand::i32_local(used),
                        GcOperand::i32(-1),
                        GcOperand::reference(&latin1_buf, s),
                        GcOperand::i32(0),
                        f,
                    )
                    .nullable(),
                f,
            );
            f.instruction(&Instruction::Else);
            let exact = Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), used, f);
            exact.copy_bytes_from(zero, &latin1_buf, used, s, f);
            result.replace(exact.publish(s, f).nullable(), f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            f.instruction(&Instruction::Else);
            let u_buf = s
                .reserve_gc_local(f)
                .initialize(utf16_buf.load(s, f).require_non_null(f), f);
            capacity.load(f);
            f.instruction(&Instruction::I32Const(64));
            f.instruction(&Instruction::I32LeU);
            capacity.load(f);
            f.instruction(&Instruction::I32Const(2));
            f.instruction(&Instruction::I32ShrU);
            used.load(f);
            f.instruction(&Instruction::I32LeU);
            f.instruction(&Instruction::I32Or);
            self.open_frame(ControlFrameKind::If, f);
            result.replace(
                s.struct_type::<Utf16String>()
                    .publish_units(
                        GcOperand::i64(0),
                        GcOperand::i32_local(used),
                        GcOperand::i32(-1),
                        GcOperand::reference(&u_buf, s),
                        GcOperand::i32(0),
                        f,
                    )
                    .nullable(),
                f,
            );
            f.instruction(&Instruction::Else);
            let exact = StringConstruction::allocate(s, s.reserve_gc_local(f), used, f);
            exact.copy_units_from(zero, &u_buf, used, s, f);
            result.replace(exact.publish(s, f).nullable(), f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            u_buf.clear(f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);

            utf16_buf.clear(f);
            latin1_buf.clear(f);
            s.release_i32_local(zero, f);
            s.release_i32_local(used, f);
            s.release_i32_local(copy_runs, f);
            s.release_i32_local(capacity, f);
            src_bytes.clear(f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        let string = s
            .reserve_gc_local(f)
            .initialize(result.load(s, f).require_non_null(f), f);
        result.clear(f);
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

        let index = s.reserve_i32_local(f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b'b')));
        f.instruction(&Instruction::I32Sub);
        index.store(f);
        index.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b't' - b'b')));
        f.instruction(&Instruction::I32LeU);
        self.open_frame(ControlFrameKind::If, f);
        f.instruction(&Instruction::I64Const(JSON_CONTROL_ESCAPES));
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
            cursor.read_at(cursor.at, s, f);
            unit.store(f);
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
