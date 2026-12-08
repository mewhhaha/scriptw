//! Property and collection keys share content and identity hashing.
use super::*;
use crate::gc_types::{
    GcLocal, GcOperand, I64Local, StringValue, StringValueSchema, SymbolValue, SymbolValueSchema,
};

const FNV1A_OFFSET_BASIS: i64 = -3750763034362895579;
const FNV1A_PRIME: i64 = 1099511628211;
const MURMUR3_FINALIZER_STAGES: [(i64, i64); 2] =
    [(33, -49064778989728563i64), (33, -4265267296055464877i64)];

/// Compile-time equivalent of `emit_string_key_hash` followed by
/// `emit_key_hash_constant_tag_mix(WasmRuntimeValueTag::String)`.
pub(crate) fn string_property_key_hash(text: &str) -> i64 {
    let mut hash = FNV1A_OFFSET_BASIS as u64;
    for unit in scriptw_ir::decode_js_string_utf16(text) {
        hash ^= u64::from(unit);
        hash = hash.wrapping_mul(FNV1A_PRIME as u64);
    }
    hash ^= i64::from(WasmRuntimeValueTag::String.tag()) as u64;
    for (shift, multiplier) in MURMUR3_FINALIZER_STAGES {
        hash = (hash ^ (hash >> (shift as u32))).wrapping_mul(multiplier as u64);
    }
    hash ^= hash >> 33;
    hash as i64
}

impl FunctionBuilder<'_> {
    pub(crate) fn emit_property_key_hash(
        &mut self,
        key: &PropertyKeyLocals,
        hash: I64Local,
        f: &mut Function,
    ) {
        let schema = self.runtime_schema();
        key.value().tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        let text = schema
            .reserve_gc_local(f)
            .initialize(key.value().cast_reference::<StringValue>(schema, f), f);
        self.emit_string_key_hash(&text, hash, f);
        text.clear(f);
        f.instruction(&Instruction::Else);
        let symbol = schema
            .reserve_gc_local(f)
            .initialize(key.value().cast_reference::<SymbolValue>(schema, f), f);
        self.emit_symbol_key_hash(&symbol, hash, f);
        symbol.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_key_hash_tag_mix(key.value(), hash, f);
    }

    pub(crate) fn emit_string_key_hash(
        &mut self,
        text: &GcLocal<StringValue>,
        hash: I64Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        // Published strings have immutable contents. Cache the raw hash only:
        // property and collection callers still apply their own tag mixing.
        s.field(StringValueSchema::RAW_KEY_HASH)
            .read(text, s, f)
            .store_i64(hash, f);
        hash.load(f);
        f.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, f);
        if let Some(base) = self.runtime_helper_base {
            s.call_helper(
                crate::runtime_helpers::StringRawHashArguments::new(text),
                base,
                f,
            )
            .store(hash, f);
        } else {
            crate::gc_types::emit_string_raw_hash_body(text, s, f);
            hash.store(f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    pub(crate) fn emit_symbol_key_hash(
        &mut self,
        symbol: &GcLocal<SymbolValue>,
        hash: I64Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        s.field(SymbolValueSchema::KEY_HASH_ID)
            .read(symbol, s, f)
            .store_i64(hash, f);
        hash.load(f);
        f.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, f);
        s.emit_next_collection_key_hash_id(hash, f);
        s.field(SymbolValueSchema::KEY_HASH_ID)
            .write(symbol, GcOperand::i64_local(hash), s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    pub(crate) fn emit_key_hash_tag_mix(
        &self,
        key: &ValueLocals,
        hash: I64Local,
        f: &mut Function,
    ) {
        hash.load(f);
        key.tag().load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Xor);
        hash.store(f);
        Self::emit_key_hash_finish(hash, f);
    }

    /// The same mix for a key whose tag is known.
    pub(crate) fn emit_key_hash_constant_tag_mix(
        &self,
        tag: WasmRuntimeValueTag,
        hash: I64Local,
        f: &mut Function,
    ) {
        hash.load(f);
        f.instruction(&Instruction::I64Const(i64::from(tag.tag())));
        f.instruction(&Instruction::I64Xor);
        hash.store(f);
        Self::emit_key_hash_finish(hash, f);
    }

    fn emit_key_hash_finish(hash: I64Local, f: &mut Function) {
        for (shift, multiplier) in MURMUR3_FINALIZER_STAGES {
            hash.load(f);
            hash.load(f);
            f.instruction(&Instruction::I64Const(shift));
            f.instruction(&Instruction::I64ShrU);
            f.instruction(&Instruction::I64Xor);
            f.instruction(&Instruction::I64Const(multiplier));
            f.instruction(&Instruction::I64Mul);
            hash.store(f);
        }
        hash.load(f);
        hash.load(f);
        f.instruction(&Instruction::I64Const(33));
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I64Xor);
        hash.store(f);
    }
}
