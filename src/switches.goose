// A switch over texts looks its case up in a table.
//
// The table is part of the program's data: {bits to drop from the hash @0,
// number of slots - 1 @4, slots {text, case} @8}. An empty slot has no text.
import std;
import model;
import resolve;
import ir;
import wasm_enc;
import rt_layout;
import rt_core;

const TEXT_CASES_MIN: i64 = 6;
const NUMBER_CASES_MIN: i64 = 8;
const SWITCH_MIX: i64 = -7046029254386353131;

struct SwitchCase { atom: i64 = -1, number: i64 = 0, label: i64 = 0 }

// Cases that start at the operation at `at`, if enough of them compare one
// local with texts, or with whole numbers that lie close together.
// Returns where they end, or -1.
fn switch_cases(m: const Model&, ir: const IrModule&, f: IrFunc, at: i64, cases: SwitchCase[>..]&) -> i64 {
    cases.clear();
    let start = f.ops_start;
    let end = start + f.ops_len;
    let subject = ir.ops[start + at];
    let texts = at + 1 < f.ops_len && ir.ops[start + at + 1].code == IR_STR;
    let codes: i64[5] = [IR_LOCAL_GET, if texts { IR_STR } else { IR_NUM }, IR_SEQ, IR_TO_BOOL, IR_BR_IF];
    var next = at;
    while true {
        var p = start + next;
        var case = SwitchCase {};
        var fits = true;
        for k in codes.len {
            while p < end && ir.ops[p].code == IR_NOP { p += 1; }
            if p >= end || ir.ops[p].code != codes[k] { fits = false; break; }
            let op = ir.ops[p];
            if k == 0 && (op.a != subject.a || op.b != 0) { fits = false; break; }
            if k == 1 && texts { case.atom = op.a; }
            if k == 1 && !texts {
                if !(op.num >= -1000000000.0 && op.num <= 1000000000.0) { fits = false; break; }
                case.number = op.num as! i64;
                if case.number != op.num { fits = false; break; }
            }
            if k == 4 { case.label = op.a; }
            p += 1;
        }
        if !fits || texts && (case.atom < 0 || case.atom >= PRIVATE_KEY || model_atom_bytes(m, case.atom).len == 0) { break; }
        cases.push(case);
        next = p - start;
    }
    if cases.len < (if texts { TEXT_CASES_MIN } else { NUMBER_CASES_MIN }) { return -1; }
    if !texts {
        let low, high = case_range(cases[..]);
        if high - low > 4 * cases.len { return -1; }
    }
    return next;
}

fn case_range(cases: const SwitchCase[:]) -> i64, i64 {
    var low = cases[0].number;
    var high = low;
    for case in cases { low = min(low, case.number); high = max(high, case.number); }
    return low, high;
}

// The last eight bytes and the length. Short texts are shifted out of their header.
fn text_hash(s: const u8[:]) -> i64 {
    var word: i64 = 0;
    for i in 8 {
        let at = s.len - 8 + i;
        if at >= 0 { word |= (s[at] as i64) << (8 * (if s.len < 8 { at } else { i })); }
    }
    return (word ^ s.len) * SWITCH_MIX;
}

fn text_table(wm: WasmModule&, rt: RtPlan&, m: const Model&, cases: const SwitchCase[:]) -> i64 {
    var bits: i64 = 2;
    while (1 << bits) < 2 * cases.len { bits += 1; }
    var slots: i64[>..] = [];
    slots.resize(1 << bits, 0);
    for i in cases.len {
        let case = cases[i];
        let text = rt_static_str_atom(wm, rt, m, case.atom);
        var at = (text_hash(model_atom_bytes(m, case.atom)) >> (64 - bits)) & ((1 << bits) - 1);
        // The first of two equal cases wins.
        while slots[at] != 0 && (slots[at] & 4294967295) != text { at = (at + 1) & ((1 << bits) - 1); }
        if slots[at] == 0 { slots[at] = text | (i << 32); }
    }
    var bytes: u8[>..] = [];
    push_le(bytes, 64 - bits, 4); push_le(bytes, (1 << bits) - 1, 4);
    for slot in slots { push_le(bytes, slot, 8); }
    let table = rt_align8(rt.data_end);
    wm_add_data(wm, table, bytes[..]);
    rt.data_end = table + bytes.len;
    return table;
}

fn push_le(bytes: u8[>..]&, word: i64, count: i64) {
    for i in count { bytes.push((word >> (8 * i) & 255) as! u8); }
}

// (value, table) -> number of the case, or -1.
fn text_case(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_text_case >= 0 { return rt.fn_text_case; }
    let params: u8[2] = [WT_I64, WT_I32];
    let result: u8[1] = [WT_I32];
    rt.fn_text_case = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    var b: u8[>..] = [];
    // 2 text, 3 length, 4 slot index, 5 other text, 6 slot; 7 word
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_local_tee(b, 3); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i64_load(b, 0); w_local_set(b, 7);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_i32_const(b, 8); w_local_get(b, 3); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_i64_shr_u(b); w_local_set(b, 7);
        w_end(b);
        w_local_get(b, 7); w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_xor(b); w_i64_const(b, SWITCH_MIX); w_i64_mul(b);
        w_local_get(b, 1); w_i64_load32_u(b, 0); w_i64_shr_u(b); w_i32_wrap_i64(b); w_local_set(b, 4);
        w_loop(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_tee(b, 6); w_i32_load(b, 8); w_local_tee(b, 5);
            w_local_get(b, 2); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 6); w_i32_load(b, 12); w_return(b); w_end(b);
            w_local_get(b, 5); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 5); w_i32_load(b, 0); w_local_get(b, 3); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 2); w_call(b, rt.fn_str_eq);
                w_if(b, WT_VOID); w_local_get(b, 6); w_i32_load(b, 12); w_return(b); w_end(b);
            w_end(b);
            w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, 1); w_i32_load(b, 4); w_i32_and(b); w_local_set(b, 4); w_br(b, 0);
        w_end(b);
    w_end(b);
    w_i32_const(b, -1);
    wm_set_func_body(wm, rt.fn_text_case, 5, 1, 0, b[..]);
    return rt.fn_text_case;
}
