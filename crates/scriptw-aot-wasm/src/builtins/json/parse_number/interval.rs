//! A bounded decimal conversion using a normalized integer power table.
use super::*;

/// This exponent range and the parser's 18-digit significand bound keep the
/// result within the range of normal, finite binary64 values.
const POWER_LIMIT: i32 = 128;

impl FunctionBuilder<'_> {
    pub(super) fn emit_json_decimal_interval(
        &mut self,
        number: &JsonNumberLocals,
        exponent: I64Local,
        negative: I32Local,
        bits: I64Local,
        fallback: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        number.inexact.load(f);
        self.emit_branch_if_to_target(fallback, f);
        exponent.load(f);
        f.instruction(&Instruction::I64Const(i64::from(POWER_LIMIT)));
        f.instruction(&Instruction::I64Add);
        f.instruction(&Instruction::I64Const(i64::from(2 * POWER_LIMIT)));
        f.instruction(&Instruction::I64GtU);
        self.emit_branch_if_to_target(fallback, f);

        let coefficient = s.reserve_i64_local(f);
        self.emit_normalized_decimal_power64(exponent, POWER_LIMIT, f);
        coefficient.store(f);
        let low = s.reserve_i64_local(f);
        let high = s.reserve_i64_local(f);
        self.emit_unsigned_multiply_128(number.significand, coefficient, low, high, f);
        s.release_i64_local(coefficient, f);

        // A nonzero significand times a normalized coefficient has at least
        // 64 bits. If the high word is zero, clz returns 64 and the Wasm
        // shift by 64 leaves that zero unchanged.
        let leading = s.reserve_i64_local(f);
        high.load(f);
        f.instruction(&Instruction::I64Clz);
        leading.store(f);
        let normalized = s.reserve_i64_local(f);
        high.load(f);
        leading.load(f);
        f.instruction(&Instruction::I64Shl);
        low.load(f);
        f.instruction(&Instruction::I64Const(64));
        leading.load(f);
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I64Or);
        normalized.store(f);
        s.release_i64_local(high, f);
        s.release_i64_local(low, f);

        // The product of n and the floored coefficient underestimates the
        // scaled decimal by less than n. After normalization this contributes
        // less than three units to the leading word, and the discarded low
        // bits contribute less than one more. If that interval could reach a
        // rounding midpoint, the exact converter decides it.
        let remainder = s.reserve_i64_local(f);
        normalized.load(f);
        f.instruction(&Instruction::I64Const(2047));
        f.instruction(&Instruction::I64And);
        remainder.store(f);
        remainder.load(f);
        f.instruction(&Instruction::I64Const(1020));
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::I64Const(4));
        f.instruction(&Instruction::I64LeU);
        self.emit_branch_if_to_target(fallback, f);

        // Within POWER_LIMIT, (exponent * 217706) >> 16 is exactly
        // floor(log2(10^exponent)). Account for normalization, the binary64
        // exponent bias, and the implicit leading mantissa bit.
        exponent.load(f);
        f.instruction(&Instruction::I64Const(217_706));
        f.instruction(&Instruction::I64Mul);
        f.instruction(&Instruction::I64Const(16));
        f.instruction(&Instruction::I64ShrS);
        f.instruction(&Instruction::I64Const(1086));
        f.instruction(&Instruction::I64Add);
        leading.load(f);
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::I64Const(52));
        f.instruction(&Instruction::I64Shl);
        normalized.load(f);
        f.instruction(&Instruction::I64Const(11));
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I64Add);
        remainder.load(f);
        f.instruction(&Instruction::I64Const(1024));
        f.instruction(&Instruction::I64GtU);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Add);
        negative.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Const(63));
        f.instruction(&Instruction::I64Shl);
        f.instruction(&Instruction::I64Or);
        bits.store(f);
        for local in [remainder, normalized, leading] {
            s.release_i64_local(local, f);
        }
    }
}
