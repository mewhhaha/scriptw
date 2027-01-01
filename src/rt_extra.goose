// Compiled Wasm runtime helpers for JSON and Promise + microtask queue.
import std;
import model;
import ir;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_bigint;

// ---------------------------------------------------------------------------
// JSON.stringify & JSON.parse
// ---------------------------------------------------------------------------

// A child token lives only until the parent appends it. No user code
// runs between quoting the value, quoting its key and copying both.
// Keep separate slots for those two tokens. Roots always own their bytes.
const JSON_SHORT_BYTES: i64 = 80;
const JSON_TOKEN_CAP: i64 = 6 * JSON_SHORT_BYTES + 16;
const JSON_TOKEN_SIZE: i64 = (8 + JSON_TOKEN_CAP + 7) & (-8);

// Count ordinary JSON bytes in a little-endian word. The first
// control, quote or backslash ends the span. Stringify also checks
// for potential surrogate leads. A borrow can flag a later byte but
// cannot change the first match. A zero mask gives all eight bytes.
fn json_word_prefix(b: u8[>..]&, word: i64, tmp: i64, quote: bool) {
    let ones: i64 = 0x0101010101010101;
    for c in [0, 34, 92, 237] {
        if c == 237 && !quote { continue; }
        w_local_get(b, word);
        if c != 0 { w_i64_const(b, ones * c); w_i64_xor(b); }
        w_local_tee(b, tmp); w_i64_const(b, if c == 0 { ones * 32 } else { ones }); w_i64_sub(b);
        w_local_get(b, tmp); w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
        if c != 0 { w_i64_or(b); }
    }
    w_i64_const(b, -9187201950435737472); w_i64_and(b);
    w_i64_ctz(b); w_i32_wrap_i64(b); w_i32_const(b, 3); w_i32_shr_u(b);
}

// Spill a speculative Direct-TLAB JSON buffer (`g_run_ptr + 8`) into `json_scratch`
// before any heap allocation (such as `fn_num_format`) can advance `g_run_ptr`.
fn w_json_spill_tlab(b: u8[>..]&, rt: const RtPlan&, buf_loc: i64) {
    if rt.gc_idx > 0 && rt.json_scratch > 0 {
        w_local_get(b, buf_loc); w_global_get(b, rt.g_run_ptr); w_i32_const(b, 8); w_i32_add(b); w_i32_eq(b);
        w_if(b, WT_VOID);
            if rt.g_run_dirty >= 0 { w_i32_const(b, 1); w_global_set(b, rt.g_run_dirty); }
            w_i32_const(b, rt.json_scratch); w_local_get(b, buf_loc);
            w_local_get(b, buf_loc); w_i32_load(b, 0); w_i32_const(b, 8); w_i32_add(b); w_memory_copy(b);
            w_i32_const(b, rt.json_scratch); w_local_tee(b, buf_loc);
            w_i32_const(b, JSON_SCRATCH_BYTES - 8); w_i32_store(b, 4);
        w_end(b);
    }
}

// Grow a private JSON output buffer to hold at least needed bytes.
// Caller keeps current byte count in buf+0 and capacity in buf+4.
fn emit_json_grow(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 buf, 1 needed, 2 cap, 3 new_buf
    w_local_get(b, 1); w_i32_const(b, 2147483639); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid string length"); w_call(b, rt.fn_throw_err); w_end(b);
    // Spill speculative Direct-TLAB buffer (`g_run_ptr + 8`) into static `json_scratch` before any allocation/GC!
    if rt.gc_idx > 0 && rt.json_scratch > 0 {
        w_local_get(b, 0); w_global_get(b, rt.g_run_ptr); w_i32_const(b, 8); w_i32_add(b); w_i32_eq(b);
        w_if(b, WT_VOID);
            if rt.g_run_dirty >= 0 { w_i32_const(b, 1); w_global_set(b, rt.g_run_dirty); }
            w_i32_const(b, rt.json_scratch); w_local_get(b, 0);
            w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, 8); w_i32_add(b); w_memory_copy(b);
            w_i32_const(b, rt.json_scratch); w_local_tee(b, 0);
            w_i32_const(b, JSON_SCRATCH_BYTES - 8); w_i32_store(b, 4);
            w_local_get(b, 1); w_i32_const(b, JSON_SCRATCH_BYTES - 8); w_i32_le_u(b);
            w_if(b, WT_VOID); w_i32_const(b, rt.json_scratch); w_return(b); w_end(b);
        w_end(b);
    }
    w_local_get(b, 0); w_i32_load(b, 4); w_i32_const(b, 1); w_i32_shl(b); w_local_tee(b, 2);
    w_local_get(b, 1); w_i32_lt_u(b);
    w_local_get(b, 2); w_i32_const(b, 2147483639); w_i32_gt_u(b); w_i32_or(b);
    w_if(b, WT_VOID); w_local_get(b, 1); w_local_set(b, 2); w_end(b);
    w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 3);
    w_local_get(b, 0); w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, 8); w_i32_add(b); w_memory_copy(b);
    w_local_get(b, 3); w_local_get(b, 2); w_i32_store(b, 4);
    if rt.g_sb_busy >= 0 && rt.str_scratch > 0 {
        w_local_get(b, 0); w_i32_const(b, rt.str_scratch); w_i32_eq(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_sb_busy); w_end(b);
    }
    w_local_get(b, 3);
    wm_set_func_body(wm, rt.fn_json_grow, 2, 0, 0, b[..]);
}

// Quote a JS string directly into a private JSON output buffer and
// optionally append ':'. Reserve a full word and punctuation for short
// strings. Longer strings have room for the input and nine extra bytes
// after the opening quote. Each escape rechecks the remaining space.
fn emit_json_write_str(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let esc_table = rt.data_end;
    rt.data_end += 96;
    var et: u8[>..] = [];
    et.resize(92 - 8 + 1, 0);
    et[8 - 8] = 98; et[9 - 8] = 116; et[10 - 8] = 110; et[12 - 8] = 102;
    et[13 - 8] = 114; et[34 - 8] = 34; et[92 - 8] = 92;
    wm_add_data(wm, esc_table + 8, et[..]);

    var b: u8[>..] = [];
    // 0 buf, 1 str_ptr, 2 colon
    // i32: 3 slen, 4 i, 5 c, 6 out, 7 needed, 8 tmp, 9 clean. i64: 10 word, 11 test.
    w_local_get(b, 1); w_i32_load(b, 0); w_local_tee(b, 3);
    w_i32_const(b, 2147483600); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid string length"); w_call(b, rt.fn_throw_err); w_end(b);
    w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 8);
    w_i32_const(b, 11); w_local_get(b, 3); w_i32_const(b, 10); w_i32_add(b);
    w_local_get(b, 3); w_i32_const(b, 8); w_i32_le_u(b); w_select(b);
    w_i32_add(b); w_local_tee(b, 7); w_local_get(b, 0); w_i32_load(b, 4); w_i32_gt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 7); w_call(b, rt.fn_json_grow); w_local_set(b, 0);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 8); w_i32_add(b);
    w_local_tee(b, 6); w_i32_const(b, 34); w_i32_store8(b, 0);
    big_step(b, 6, 1);
    // Instant copy when string header certifies no JSON escaping is required.
    w_local_get(b, 1); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_JSON_CLEAN); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3);
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_local_get(b, 1); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 3); w_memory_copy(b);
            w_local_get(b, 6); w_local_get(b, 3); w_i32_add(b); w_local_set(b, 6);
        w_end(b);
        w_local_get(b, 6); w_i32_const(b, 34); w_i32_store8(b, 0);
        big_step(b, 6, 1);
        w_local_get(b, 2);
        w_if(b, WT_VOID); w_local_get(b, 6); w_i32_const(b, 58); w_i32_store8(b, 0); big_step(b, 6, 1); w_end(b);
        w_local_get(b, 0); w_local_get(b, 6); w_local_get(b, 0); w_i32_sub(b); w_i32_const(b, 8); w_i32_sub(b); w_i32_store(b, 0);
        w_local_get(b, 0); w_return(b);
    w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 4); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
        // A sequence of escapes needs the scalar path on each byte.
        // Resume word copying as soon as the first ordinary byte is written.
        w_local_get(b, 5); w_i32_eqz(b);
        w_if(b, WT_VOID);
            // A nonempty string has at least one aligned word of payload.
            // Subsequent reads may be unaligned, so handle a short tail bytewise.
            w_local_get(b, 4); w_i32_eqz(b);
            w_local_get(b, 3); w_local_get(b, 4); w_i32_sub(b); w_i32_const(b, 8); w_i32_ge_u(b); w_i32_or(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 4); w_i32_add(b); w_i64_load(b, 8); w_local_set(b, 10);
                w_local_get(b, 6); w_local_get(b, 10); w_i64_store(b, 0);
                json_word_prefix(b, 10, 11, true); w_local_set(b, 9);
                w_local_get(b, 4); w_local_get(b, 9); w_i32_add(b); w_local_tee(b, 4);
                w_local_get(b, 3); w_i32_ge_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 6); w_local_get(b, 9); w_i32_add(b);
                    w_local_get(b, 4); w_local_get(b, 3); w_i32_sub(b); w_i32_sub(b); w_local_set(b, 6);
                    w_br(b, 4);
                w_end(b);
                w_local_get(b, 6); w_local_get(b, 9); w_i32_add(b); w_local_set(b, 6);
                w_local_get(b, 9); w_i32_const(b, 8); w_i32_eq(b); w_br_if(b, 2);
            w_end(b);
        w_end(b);
        w_local_get(b, 1); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 5);
        big_step(b, 4, 1);
        w_local_get(b, 5); w_i32_const(b, 32); w_i32_ge_u(b);
        for c in [34, 92, 237] {
            w_local_get(b, 5); w_i32_const(b, c); w_i32_ne(b); w_i32_and(b);
        }
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_local_get(b, 5); w_i32_store8(b, 0);
            big_step(b, 6, 1); w_i32_const(b, 0); w_local_set(b, 5); w_br(b, 1);
        w_end(b);
        // Ensure six bytes for this escape plus nine bytes of trailing slack.
        w_local_get(b, 6); w_local_get(b, 0); w_i32_sub(b); w_i32_const(b, 8); w_i32_sub(b); w_local_tee(b, 8);
        w_local_get(b, 3); w_local_get(b, 4); w_i32_sub(b); w_i32_add(b); w_i32_const(b, 15); w_i32_add(b);
        w_local_tee(b, 7); w_local_get(b, 0); w_i32_load(b, 4); w_i32_gt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 8); w_i32_store(b, 0);
            w_local_get(b, 0); w_local_get(b, 7); w_call(b, rt.fn_json_grow); w_local_set(b, 0);
            w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 8); w_i32_add(b); w_local_set(b, 6);
        w_end(b);
        w_local_get(b, 5); w_i32_const(b, 237); w_i32_eq(b);
        w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, 3); w_i32_lt_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 8); w_i32_const(b, 160); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                big_step(b, 4, 1);
                w_local_get(b, 8); w_i32_const(b, 63); w_i32_and(b); w_i32_const(b, 6); w_i32_shl(b);
                w_local_get(b, 1); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 63); w_i32_and(b); w_i32_or(b);
                w_i32_const(b, 0xd000); w_i32_or(b); w_local_set(b, 5);
                big_step(b, 4, 1);
            w_end(b);
        w_end(b);
        w_local_get(b, 5); w_i32_const(b, 92); w_i32_le_u(b);
        w_if(b, WT_I32); w_local_get(b, 5); w_i32_load8_u(b, esc_table);
        w_else(b); w_i32_const(b, 0); w_end(b);
        w_local_tee(b, 8);
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_i32_const(b, 92); w_i32_store8(b, 0);
            w_local_get(b, 6); w_local_get(b, 8); w_i32_store8(b, 1);
            big_step(b, 6, 2);
        w_else(b);
            w_local_get(b, 5); w_i32_const(b, 32); w_i32_lt_u(b);
            w_local_get(b, 5); w_i32_const(b, 255); w_i32_gt_u(b); w_i32_or(b);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_i32_const(b, 92); w_i32_store8(b, 0);
                w_local_get(b, 6); w_i32_const(b, 117); w_i32_store8(b, 1);
                for k in 4 {
                    w_local_get(b, 6); w_i32_const(b, rt_static_str(wm, rt, m, "0123456789abcdef"));
                    w_local_get(b, 5); w_i32_const(b, (3 - k) * 4); w_i32_shr_u(b); w_i32_const(b, 15); w_i32_and(b);
                    w_i32_add(b); w_i32_load8_u(b, 8); w_i32_store8(b, k + 2);
                }
                big_step(b, 6, 6);
            w_else(b);
                w_local_get(b, 6); w_local_get(b, 5); w_i32_store8(b, 0);
                big_step(b, 6, 1);
            w_end(b);
        w_end(b);
        // Keep a nonzero marker even for a U+0000 escape.
        w_i32_const(b, 1); w_local_set(b, 5);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 6); w_i32_const(b, 34); w_i32_store8(b, 0);
    big_step(b, 6, 1);
    w_local_get(b, 2);
    w_if(b, WT_VOID); w_local_get(b, 6); w_i32_const(b, 58); w_i32_store8(b, 0); big_step(b, 6, 1); w_end(b);
    w_local_get(b, 0); w_local_get(b, 6); w_local_get(b, 0); w_i32_sub(b); w_i32_const(b, 8); w_i32_sub(b); w_i32_store(b, 0);
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_json_write_str, 7, 2, 0, b[..]);
}

// The shape's second word starts at zero or points at aligned static
// tokens. For immutable snapshots without tokens, cache only key facts.
// A key insertion installs a fresh snapshot. Never cache values or hooks.
const JSON_KEYS_CHECKED: i64 = 1;
const JSON_KEYS_CLEAN: i64 = 3;

// Certify all keys of an OF_RECORD snapshot before visiting any value.
// Return zero for non-strings, possible indices or an own "toJSON".
// A checked shape can keep its key order even when some keys need escaping.
fn emit_json_check_record(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 snapshot, 1 count, 2 result, 3 key, 4 remaining, 5 prefix, 6 value, 7 word
    w_i32_const(b, JSON_KEYS_CLEAN); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 1); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 0); w_i64_load(b, 8); w_local_set(b, 6);
        w_has_tag_local(b, 6, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
        w_local_get(b, 6); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_local_tee(b, 4);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_load8_u(b, 8); w_i32_const(b, '0'); w_i32_sub(b);
            w_i32_const(b, 9); w_i32_le_u(b);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
            w_local_get(b, 4); w_i32_const(b, 6); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_const(b, rt_static_str(wm, rt, m, "toJSON")); w_call(b, rt.fn_str_eq);
                w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
            w_end(b);
            // Visit each word once. Nonempty string payloads are padded
            // to eight bytes. Ignore matches past the logical end.
            w_local_get(b, 2); w_i32_const(b, JSON_KEYS_CLEAN); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_loop(b, WT_VOID);
                    w_local_get(b, 3); w_i64_load(b, 8); w_local_set(b, 7);
                    json_word_prefix(b, 7, 6, true); w_local_tee(b, 5);
                    w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 5); w_i32_const(b, 8); w_i32_lt_u(b);
                    w_if(b, WT_VOID); w_i32_const(b, JSON_KEYS_CHECKED); w_local_set(b, 2); w_br(b, 2); w_end(b);
                    big_step(b, 3, 8); big_step(b, 4, -8); w_br(b, 0);
                w_end(b);
            w_end(b);
        w_end(b);
        big_step(b, 0, 8); big_step(b, 1, -1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 2);
    wm_set_func_body(wm, rt.fn_json_check_record, 4, 2, 0, b[..]);
}

// Emit scalar serialization and the recursive JSON walks.
fn emit_rt_json_stringify(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_json_grow(wm, rt, m);
    emit_json_write_str(wm, rt, m);
    emit_json_check_record(wm, rt, m);
    var b: u8[>..] = [];
    // params 0: v, 1: private token slot or zero
    // locals i32: 2=ptr/len, 3=buf/cap. f64: 4=x
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_has_tag_local(b, 0, TAG_FN); w_i32_or(b);
    w_has_tag_local(b, 0, TAG_SYM); w_i32_or(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_NULL); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "null"); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_TRUE); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "true"); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_FALSE); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "false"); w_return(b); w_end(b);
    // Number: NaN and +/-Infinity become "null".
    w_is_num_local(b, 0);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_f64_reinterpret_i64(b); w_local_tee(b, 4);
        w_local_get(b, 4); w_f64_sub(b); w_f64_const(b, 0.0); w_f64_ne(b); // NaN or Inf!
        w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "null"); w_return(b); w_end(b);
        // A child is appended before its private token can be reused.
        // Allow eight header bytes and up to 25 fixed-point characters.
        w_local_get(b, 1);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 1); w_i32_const(b, 40); w_i32_add(b);
            w_call(b, rt.fn_short_decimal); w_local_tee(b, 2);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_const(b, 8); w_i32_sub(b); w_local_tee(b, 3);
                w_local_get(b, 1); w_i32_const(b, 40); w_i32_add(b); w_local_get(b, 2); w_i32_sub(b); w_i32_store(b, 0);
                w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
            w_end(b);
            w_local_get(b, 4); w_i32_const(b, 0); w_i32_const(b, 0); w_call(b, rt.fn_num_format); w_return(b);
        w_end(b);
        w_local_get(b, 4); w_call(b, rt.fn_num_to_str); w_return(b);
    w_end(b);
    // QuoteJSONString through the shared direct buffer writer.
    w_has_tag_local(b, 0, TAG_STR);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_local_tee(b, 3);
        w_i32_const(b, JSON_SHORT_BYTES); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 1); w_end(b);
        w_local_get(b, 1);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_const(b, 0); w_i32_store(b, 0);
            w_local_get(b, 1); w_i32_const(b, JSON_TOKEN_CAP); w_i32_store(b, 4);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 0); w_call(b, rt.fn_json_write_str);
            w_local_tee(b, 1); w_i32_const(b, 0); w_i32_store(b, 4);
            w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
        w_end(b);
        w_local_get(b, 3); w_i32_const(b, 2147483600); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid string length"); w_call(b, rt.fn_throw_err); w_end(b);
        w_local_get(b, 3); w_i32_const(b, 16); w_i32_add(b); w_local_tee(b, 3);
        w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc); w_local_tee(b, 1);
        w_local_get(b, 3); w_i32_store(b, 4);
        w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 0); w_call(b, rt.fn_json_write_str); w_local_tee(b, 1);
        w_i32_const(b, 0); w_i32_store(b, 4);
        w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
    w_end(b);
    w_i64_const(b, JS_UNDEF);
    wm_set_func_body(wm, rt.fn_json_scalar, 2, 0, 1, b[..]);
    emit_json_append(wm, rt, m);
    emit_json_options(wm, rt, m);
    emit_json_walk(wm, rt, m, false);
    emit_json_walk(wm, rt, m, true);
}

// Each walk carries its own state so callbacks can recursively call JSON APIs.
// Frame: parent +0, container +8, callback +16, optional key list +24,
// gap +32, indentation +40. Only ancestors participate in cycle detection.
fn json_unbox(b: u8[>..]&, rt: const RtPlan&, loc: i64, tmp: i64, key: bool) {
    w_has_tag_local(b, loc, TAG_OBJ);
    w_if(b, WT_VOID);
        w_local_get(b, loc); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PRIM_WRAP); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, loc); w_i32_wrap_i64(b); w_i64_load(b, 32); w_local_set(b, tmp);
            w_is_num_local(b, tmp);
            w_if(b, WT_VOID);
                w_local_get(b, loc);
                if key { w_call(b, rt.fn_to_str); }
                else { w_call(b, rt.fn_to_num); w_call(b, rt.fn_box_f64); }
                w_local_set(b, loc);
            w_else(b);
                w_has_tag_local(b, tmp, TAG_STR);
                w_if(b, WT_VOID); w_local_get(b, loc); w_call(b, rt.fn_to_str); w_local_set(b, loc);
                w_else(b);
                    // Symbol wrappers remain ordinary objects, including
                    // any enumerable properties added by the caller.
                    w_has_tag_local(b, tmp, TAG_SYM); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_local_get(b, tmp); w_local_set(b, loc); w_end(b);
                w_end(b);
            w_end(b);
        w_end(b);
    w_end(b);
}

// Initialize the root frame and snapshot a replacer list once, before
// converting space. Non-string and non-number entries are ignored.
fn emit_json_options(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 replacer, 1 space, 2 frame, 3 sp, 4 len, 5 i, 6 j, 7 list, 8 item, 9 tmp
    w_i32_const(b, 56); w_call(b, rt.fn_alloc); w_local_tee(b, 2);
    w_local_get(b, 0); w_i64_store(b, 16);
    w_i64_const(b, JS_UNDEF); w_local_set(b, 7);
    w_has_tag_local(b, 0, TAG_ARR); w_has_tag_local(b, 0, TAG_OBJ); w_i32_or(b);
    w_if(b, WT_VOID);
        w_builtin_one(b, rt, BI_ARR_IS_ARRAY, 0, 3); w_i64_const(b, JS_TRUE); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 7);
            w_arraylike_length(b, wm, rt, m, 0); w_local_set(b, 4);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str);
                w_call(b, rt.fn_prop_get); w_local_set(b, 8);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
                json_unbox(b, rt, 8, 9, true);
                w_is_num_local(b, 8); w_has_tag_local(b, 8, TAG_STR); w_i32_or(b); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 8); w_call(b, rt.fn_to_str); w_local_set(b, 8);
                w_i32_const(b, 0); w_local_set(b, 6);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 6); w_local_get(b, 7); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 1);
                    w_dense_item(b, 7, 6); w_local_get(b, 8); w_call(b, rt.fn_seq); w_br_if(b, 2);
                    w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 7); w_local_get(b, 8); w_call(b, rt.fn_arr_push); w_drop(b); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 2); w_local_get(b, 7); w_i64_store(b, 24);
    json_unbox(b, rt, 1, 9, false);
    w_local_get(b, 2); w_push_static_str(b, wm, rt, m, ""); w_i64_store(b, 40);
    w_local_get(b, 2);
    w_is_num_local(b, 1);
    w_if(b, WT_I64);
        w_push_static_str(b, wm, rt, m, "          "); w_i32_wrap_i64(b); w_i32_const(b, 0);
        w_local_get(b, 1); w_f64_reinterpret_i64(b); w_f64_const(b, 10.0); w_f64_min(b);
        w_i32_trunc_sat_f64_u(b); w_call(b, rt.fn_str_slice);
    w_else(b);
        w_has_tag_local(b, 1, TAG_STR);
        w_if(b, WT_I64);
            // JSON indentation is at most ten UTF-16 code units.
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 3); w_call(b, rt.fn_ascii);
            w_if(b, WT_I64);
                w_local_get(b, 3); w_i32_const(b, 0); w_i32_const(b, 10); w_call(b, rt.fn_str_slice);
            w_else(b);
                // Decode only the prefix, even for a very long space string.
                w_i32_const(b, 44); w_call(b, rt.fn_alloc); w_local_set(b, 4);
                w_i32_const(b, 0); w_local_set(b, 5);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 3); w_local_get(b, 5); w_call(b, rt.fn_utf16_at);
                    w_local_tee(b, 6); w_i32_const(b, -1); w_i32_eq(b); w_br_if(b, 1);
                    w_local_get(b, 4); w_local_get(b, 5); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b);
                    w_local_get(b, 6); w_i32_store(b, 4);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 5);
                    w_i32_const(b, 10); w_i32_lt_u(b); w_br_if(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 4); w_local_get(b, 5); w_i32_store(b, 0);
                w_local_get(b, 4); w_i32_const(b, 0); w_local_get(b, 5); w_call(b, rt.fn_rx_slice);
            w_end(b);
        w_else(b); w_push_static_str(b, wm, rt, m, ""); w_end(b);
    w_end(b);
    w_i64_store(b, 32);
    w_local_get(b, 2);
    wm_set_func_body(wm, rt.fn_json_options, 5, 3, 0, b[..]);
}

// Walk locals: callback 12, receiver supplied by caller, key 1, value 10.
// toJSON takes the key alone. The reviver also gets a fresh context object.
fn json_callback(b: u8[>..]&, rt: const RtPlan&, receiver: i64, argc: i64) {
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 3); w_local_get(b, 1); w_i64_store(b, 0);
    if argc >= 2 { w_local_get(b, 3); w_local_get(b, 10); w_i64_store(b, 8); }
    if argc == 3 { w_local_get(b, 3); w_local_get(b, 16); w_i64_store(b, 16); }
    w_local_get(b, 3); w_i32_const(b, argc * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 12); w_local_get(b, receiver); w_local_get(b, 3); w_i32_const(b, argc); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call); w_local_get(b, 3); w_global_set(b, rt.g_arg_sp);
}

// Append one serialized fragment to the private buffer of a JSON frame.
// +0 is the byte count, +4 the capacity until publication. JSON punctuation
// separates tokens, so no append can combine a split surrogate pair.
fn emit_json_append(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 buffer address, 1 fragment, 2 dst, 3 used, 4 fragment length, 5 new length.
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_local_set(b, 3);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_tee(b, 4);
    w_local_get(b, 3); w_i32_add(b); w_local_tee(b, 5); w_local_get(b, 2); w_i32_load(b, 4); w_i32_gt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 5); w_call(b, rt.fn_json_grow); w_local_set(b, 2);
    w_end(b);
    w_local_get(b, 2); w_local_get(b, 5); w_i32_store(b, 0);
    w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 3); w_i32_add(b);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 4); w_memory_copy(b);
    w_local_get(b, 2); w_i64_extend_i32_u(b);
    wm_set_func_body(wm, rt.fn_json_append, 4, 0, 0, b[..]);
}

fn json_indent(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, frame: i64) {
    w_local_get(b, 9);
    w_if(b, WT_VOID);
        w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "\n"); w_call(b, rt.fn_json_append);
        w_local_get(b, frame); w_i64_load(b, 40); w_call(b, rt.fn_json_append); w_local_set(b, 15);
    w_end(b);
}

// A JSON key list never escapes to user code. For ordinary records with
// non-index string keys, snapshot only the keys, in insertion order. Values
// must still be read from the holder after each potentially mutating hook.
// Return zero for objects that need the full EnumerableOwnProperties path.
fn emit_json_keys(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 holder, 1 object, 2 cursor, 3 remaining, 4 snapshot, 5 output, 6 key
    w_block(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_load(b, 0); w_br_if(b, 0);
        // Both compiler tokens and checked keys certify enumeration order.
        // The snapshot is immutable even if a callback later changes the object.
        w_local_get(b, 1); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_load(b, 24); w_local_tee(b, 4); w_i32_load(b, 4);
            w_if(b, WT_VOID); w_local_get(b, 4); w_return(b); w_end(b);
            w_i32_const(b, 0); w_return(b);
        w_end(b);
        w_local_get(b, 1); w_i32_load(b, 8); w_local_set(b, 2);
        w_local_get(b, 1); w_i32_load(b, 12); w_local_tee(b, 3);
        w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc); w_local_tee(b, 4);
        w_local_get(b, 3); w_i32_store(b, 0);
        w_local_get(b, 4); w_i32_const(b, 0); w_i32_store(b, 4);
        w_local_get(b, 4); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 2); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_DEFAULT); w_i32_ne(b); w_br_if(b, 2);
            w_local_get(b, 2); w_i64_load(b, 0); w_local_set(b, 6);
            w_has_tag_local(b, 6, TAG_STR); w_i32_eqz(b); w_br_if(b, 2);
            w_local_get(b, 6); w_i32_wrap_i64(b); w_i32_load(b, 0);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_i32_wrap_i64(b); w_i32_load8_u(b, 8); w_i32_const(b, '0'); w_i32_sub(b);
                w_i32_const(b, 9); w_i32_le_u(b); w_br_if(b, 3);
            w_end(b);
            w_local_get(b, 5); w_local_get(b, 6); w_i64_store(b, 8);
            w_local_get(b, 5); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 5);
            w_local_get(b, 2); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_add(b); w_local_set(b, 2);
            w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 3); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 4); w_return(b);
    w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_json_keys, 5, 1, 0, b[..]);
}

// Ensure local buf (9) has room for extra more bytes beyond used (10).
fn json_plain_ensure_const(b: u8[>..]&, rt: const RtPlan&, extra: i64) {
    w_local_get(b, 10); w_i32_const(b, extra); w_i32_add(b); w_local_get(b, 11); w_i32_gt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_const(b, extra); w_i32_add(b);
        w_call(b, rt.fn_json_grow); w_local_tee(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
    w_end(b);
}

// Use the plain walker's buffer locals and i32 value in local 12.
fn json_plain_integer(b: u8[>..]&, rt: const RtPlan&, digits2: i64) {
    json_plain_ensure_const(b, rt, 5);
    w_local_get(b, 12); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, '-'); w_i32_store8(b, 8);
        big_step(b, 10, 1);
        w_i32_const(b, 0); w_local_get(b, 12); w_i32_sub(b); w_local_set(b, 12);
    w_end(b);
    w_local_get(b, 12); w_i32_const(b, 10000); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        // Write larger magnitudes backwards by pairs, including abs(INT32_MIN).
        // Reserve ten digits for the two stores, then advance by the actual count.
        json_plain_ensure_const(b, rt, 10);
        w_i32_const(b, MEM_NUM_BUF + 64); w_local_set(b, 13);
        w_loop(b, WT_VOID);
            w_local_get(b, 13); w_i32_const(b, 2); w_i32_sub(b); w_local_tee(b, 13);
            w_local_get(b, 12); w_local_get(b, 12); w_i32_const(b, 100); w_i32_div_u(b); w_local_tee(b, 12);
            w_i32_const(b, 100); w_i32_mul(b); w_i32_sub(b);
            w_i32_const(b, 1); w_i32_shl(b); w_i32_load16_u(b, digits2); w_i32_store16(b, 0);
            w_local_get(b, 12); w_i32_const(b, 100); w_i32_ge_u(b); w_br_if(b, 0);
        w_end(b);
        w_local_get(b, 12); w_i32_const(b, 10); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 13); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 13);
            w_local_get(b, 12); w_i32_const(b, '0'); w_i32_add(b); w_i32_store8(b, 0);
        w_else(b);
            w_local_get(b, 13); w_i32_const(b, 2); w_i32_sub(b); w_local_tee(b, 13);
            w_local_get(b, 12); w_i32_const(b, 1); w_i32_shl(b); w_i32_load16_u(b, digits2); w_i32_store16(b, 0);
        w_end(b);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
        w_local_get(b, 13); w_i64_load(b, 0); w_i64_store(b, 8);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
        w_local_get(b, 13); w_i32_load16_u(b, 8); w_i32_store16(b, 16);
        w_local_get(b, 10); w_i32_const(b, MEM_NUM_BUF + 64); w_local_get(b, 13); w_i32_sub(b);
        w_i32_add(b); w_local_set(b, 10);
    w_else(b);
        w_local_get(b, 12); w_i32_const(b, 100); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            // Exact division by 100 for 0..9999 without hardware division.
            w_local_get(b, 12); w_i32_const(b, 5243); w_i32_mul(b); w_i32_const(b, 19); w_i32_shr_u(b); w_local_tee(b, 13);
            w_i32_const(b, 10); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
                w_local_get(b, 13); w_i32_const(b, '0'); w_i32_add(b); w_i32_store8(b, 8);
                big_step(b, 10, 1);
            w_else(b);
                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
                w_local_get(b, 13); w_i32_const(b, 1); w_i32_shl(b); w_i32_load16_u(b, digits2); w_i32_store16(b, 8);
                big_step(b, 10, 2);
            w_end(b);
            w_local_get(b, 12); w_local_get(b, 13); w_i32_const(b, 100); w_i32_mul(b); w_i32_sub(b); w_local_set(b, 12);
            w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
            w_local_get(b, 12); w_i32_const(b, 1); w_i32_shl(b); w_i32_load16_u(b, digits2); w_i32_store16(b, 8);
            big_step(b, 10, 2);
        w_else(b);
            w_local_get(b, 12); w_i32_const(b, 10); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
                w_local_get(b, 12); w_i32_const(b, '0'); w_i32_add(b); w_i32_store8(b, 8);
                big_step(b, 10, 1);
            w_else(b);
                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
                w_local_get(b, 12); w_i32_const(b, 1); w_i32_shl(b); w_i32_load16_u(b, digits2); w_i32_store16(b, 8);
                big_step(b, 10, 2);
            w_end(b);
        w_end(b);
    w_end(b);
}

// A plain tree can be serialized directly in table order without a key
// snapshot or index strings. Never run JS while attempting this walk.
// A zero result discards the private prefix and restarts the observable
// algorithm once, including all getters, hooks, proxy traps and errors.
fn emit_json_plain(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let digits2 = rt_align8(rt.data_end);
    var dtab: u8[>..] = [];
    for n in 100 {
        dtab.push(('0' + (n / 10)) as! u8);
        dtab.push(('0' + (n % 10)) as! u8);
    }
    wm_add_data(wm, digits2, dtab[..]);
    rt.data_end = digits2 + dtab.len;

    var b: u8[>..] = [];
    // 0 container, 1 private buffer, 2 depth budget
    // i32: 3 object then key cursor, 4 array, 5 count, 6 cursor, 7 index,
    // 8 key mode or static token cursor,
    // 9 buf, 10 used, 11 cap, 12 tmp, 13 tmp2. i64: 14 value, 15 key/word, 16 scratch. f64: 17 num.
    w_block(b, WT_VOID);
        w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 3);
        w_has_tag_local(b, 0, TAG_ARR); w_local_tee(b, 4);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 1);
            w_local_get(b, 3); w_i32_load(b, 4); w_global_get(b, rt.g_arr_proto); w_i32_ne(b); w_br_if(b, 1);
            w_local_get(b, 3); w_i32_load(b, 12); w_br_if(b, 1);
            w_local_get(b, 3); w_i32_load(b, 24); w_local_tee(b, 5);
            w_local_get(b, 3); w_i32_load(b, 36); w_i32_lt_u(b); w_br_if(b, 1);
            w_local_get(b, 3); w_i32_load(b, 32); w_local_set(b, 6);
        w_else(b);
            w_local_get(b, 3); w_i32_load(b, 0); w_br_if(b, 1);
            w_local_get(b, 3); w_i32_load(b, 4); w_global_get(b, rt.g_obj_proto); w_i32_ne(b); w_br_if(b, 1);
            w_local_get(b, 3); w_i32_load(b, 12); w_local_set(b, 5);
            w_local_get(b, 3); w_i32_load(b, 8); w_local_set(b, 6);
            w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_load(b, 24); w_local_tee(b, 12); w_i32_load(b, 4); w_local_tee(b, 8); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 12); w_local_get(b, 5); w_call(b, rt.fn_json_check_record);
                    w_local_tee(b, 8); w_i32_eqz(b); w_br_if(b, 3);
                    w_local_get(b, 5); w_local_get(b, 12); w_i32_load(b, 0); w_i32_eq(b);
                    w_if(b, WT_VOID); w_local_get(b, 12); w_local_get(b, 8); w_i32_store(b, 4); w_end(b);
                w_end(b);
                w_local_get(b, 3); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b); w_local_set(b, 6);
                w_local_get(b, 12); w_local_set(b, 3);
            w_else(b);
                w_local_get(b, 3); w_push_static_str(b, wm, rt, m, "toJSON"); w_call(b, rt.fn_prop_find_own); w_br_if(b, 2);
                w_i32_const(b, 0); w_local_set(b, 3);
            w_end(b);
        w_end(b);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 10);
        w_local_get(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
        json_plain_ensure_const(b, rt, 1);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
        w_i32_const(b, '['); w_i32_const(b, '{'); w_local_get(b, 4); w_select(b); w_i32_store8(b, 8);
        big_step(b, 10, 1);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 7); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 7);
            w_if(b, WT_VOID);
                json_plain_ensure_const(b, rt, 1);
                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, ','); w_i32_store8(b, 8);
                big_step(b, 10, 1);
            w_end(b);
            w_local_get(b, 4);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_i64_load(b, 0); w_local_tee(b, 14); w_i64_const(b, JS_HOLE); w_i64_eq(b);
                w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
                big_step(b, 6, 8);
            w_else(b);
                w_local_get(b, 8); w_i32_const(b, JSON_KEYS_CLEAN); w_i32_gt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 8); w_i32_load(b, 0); w_local_tee(b, 12); w_i32_load(b, 0); w_local_set(b, 13);
                    big_step(b, 8, 8);
                    w_local_get(b, 6); w_i64_load(b, 0); w_local_set(b, 14); big_step(b, 6, 8);
                    w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_local_get(b, 11); w_i32_gt_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
                        w_local_get(b, 9); w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b);
                        w_call(b, rt.fn_json_grow); w_local_tee(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
                    w_end(b);
                    w_local_get(b, 13); w_i32_const(b, 8); w_i32_le_u(b);
                    w_local_get(b, 10); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 11); w_i32_le_u(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
                        w_local_get(b, 12); w_i64_load(b, 8); w_i64_store(b, 8);
                    w_else(b);
                        w_local_get(b, 9); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 10); w_i32_add(b);
                        w_local_get(b, 12); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 13); w_memory_copy(b);
                    w_end(b);
                    w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_local_set(b, 10);
                w_else(b);
                    w_local_get(b, 8); w_i32_const(b, JSON_KEYS_CLEAN); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 3); w_i32_load(b, 8); w_local_tee(b, 12); w_i32_load(b, 0); w_local_set(b, 13);
                        big_step(b, 3, 8);
                        w_local_get(b, 6); w_i64_load(b, 0); w_local_set(b, 14); big_step(b, 6, 8);
                        w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 3); w_i32_add(b);
                        w_local_get(b, 11); w_i32_gt_u(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
                            w_local_get(b, 9); w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 3); w_i32_add(b);
                            w_call(b, rt.fn_json_grow); w_local_tee(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
                        w_end(b);
                        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 8);
                        w_local_get(b, 13);
                        w_if(b, WT_VOID);
                            w_local_get(b, 13); w_i32_const(b, 8); w_i32_le_u(b);
                            w_local_get(b, 10); w_i32_const(b, 9); w_i32_add(b); w_local_get(b, 11); w_i32_le_u(b); w_i32_and(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
                                w_local_get(b, 12); w_i64_load(b, 8); w_i64_store(b, 9);
                            w_else(b);
                                w_local_get(b, 9); w_i32_const(b, 9); w_i32_add(b); w_local_get(b, 10); w_i32_add(b);
                                w_local_get(b, 12); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 13); w_memory_copy(b);
                            w_end(b);
                        w_end(b);
                        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_local_get(b, 13); w_i32_add(b);
                        w_i32_const(b, 0x3a22); w_i32_store16(b, 9);
                        w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 3); w_i32_add(b); w_local_set(b, 10);
                    w_else(b);
                        w_local_get(b, 3);
                        w_if(b, WT_VOID);
                            w_local_get(b, 3); w_i32_load(b, 8); w_local_set(b, 12); big_step(b, 3, 8);
                            w_local_get(b, 6); w_i64_load(b, 0); w_local_set(b, 14); big_step(b, 6, 8);
                        w_else(b);
                            w_local_get(b, 6); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_DEFAULT); w_i32_ne(b);
                            w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
                            w_local_get(b, 6); w_i64_load(b, 0); w_local_set(b, 15);
                            w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b);
                            w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
                            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 12); w_i32_load(b, 0);
                            w_if(b, WT_VOID);
                                w_local_get(b, 12); w_i32_load8_u(b, 8); w_i32_const(b, '0'); w_i32_sub(b);
                                w_i32_const(b, 9); w_i32_le_u(b);
                                w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
                            w_end(b);
                            w_local_get(b, 6); w_i64_load(b, 8); w_local_set(b, 14); big_step(b, 6, PROP_ENTRY_SIZE);
                        w_end(b);
                        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
                        w_local_get(b, 9); w_local_get(b, 12); w_i32_const(b, 1); w_call(b, rt.fn_json_write_str);
                        w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 10);
                        w_local_get(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
                    w_end(b);
                w_end(b);
            w_end(b);
            // Serialize the child value directly into the private buffer.
            w_is_num_local(b, 14);
            w_if(b, WT_VOID);
                w_local_get(b, 14); w_f64_reinterpret_i64(b); w_local_tee(b, 17);
                w_i32_trunc_sat_f64_s(b); w_local_tee(b, 12); w_f64_convert_i32_s(b); w_local_get(b, 17); w_f64_eq(b);
                w_if(b, WT_VOID);
                    json_plain_integer(b, rt, digits2);
                w_else(b);
                    w_local_get(b, 17); w_local_get(b, 17); w_f64_sub(b); w_f64_const(b, 0.0); w_f64_ne(b);
                    w_if(b, WT_VOID);
                        json_plain_ensure_const(b, rt, 4);
                        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x6c6c756e); w_i32_store(b, 8);
                        big_step(b, 10, 4);
                    w_else(b);
                        w_local_get(b, 17); w_i32_const(b, MEM_NUM_BUF + 64); w_call(b, rt.fn_short_decimal); w_local_tee(b, 12);
                        w_if(b, WT_VOID);
                            w_i32_const(b, MEM_NUM_BUF + 64); w_local_get(b, 12); w_i32_sub(b); w_local_set(b, 13);
                            w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_local_get(b, 11); w_i32_gt_u(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
                                w_local_get(b, 9); w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b);
                                w_call(b, rt.fn_json_grow); w_local_tee(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
                            w_end(b);
                            w_local_get(b, 13); w_i32_const(b, 8); w_i32_le_u(b);
                            w_local_get(b, 10); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 11); w_i32_le_u(b); w_i32_and(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
                                w_local_get(b, 12); w_i64_load(b, 0); w_i64_store(b, 8);
                            w_else(b);
                                w_local_get(b, 9); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 10); w_i32_add(b);
                                w_local_get(b, 12); w_local_get(b, 13); w_memory_copy(b);
                            w_end(b);
                            w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_local_set(b, 10);
                        w_else(b);
                            w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
                            w_json_spill_tlab(b, rt, 9);
                            w_local_get(b, 9); w_i64_extend_i32_u(b);
                            w_local_get(b, 17); w_i32_const(b, 0); w_i32_const(b, 0); w_call(b, rt.fn_num_format);
                            w_call(b, rt.fn_json_append); w_i32_wrap_i64(b); w_local_tee(b, 9);
                            w_i32_load(b, 0); w_local_set(b, 10);
                            w_local_get(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
                        w_end(b);
                    w_end(b);
                w_end(b);
            w_else(b);
                w_has_tag_local(b, 14, TAG_STR);
                w_if(b, WT_VOID);
                    // Inline short clean string fast path (0..8 bytes) to avoid
                    // fn_json_write_str calls and buf header spills on common values.
                    w_block(b, WT_VOID);
                        w_local_get(b, 14); w_i32_wrap_i64(b); w_local_tee(b, 12);
                        w_i32_load(b, 0); w_local_tee(b, 13); w_i32_eqz(b);
                        w_if(b, WT_VOID);
                            json_plain_ensure_const(b, rt, 2);
                            w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x2222); w_i32_store16(b, 8);
                            big_step(b, 10, 2); w_br(b, 1);
                        w_end(b);
                        w_local_get(b, 13); w_i32_const(b, 8); w_i32_le_u(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 12); w_i64_load(b, 8); w_local_set(b, 15);
                            json_word_prefix(b, 15, 16, true); w_local_get(b, 13); w_i32_ge_u(b);
                            w_if(b, WT_VOID);
                                json_plain_ensure_const(b, rt, 10);
                                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_local_tee(b, 12);
                                w_i32_const(b, 34); w_i32_store8(b, 8);
                                w_local_get(b, 12); w_local_get(b, 15); w_i64_store(b, 9);
                                w_local_get(b, 12); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 9);
                                w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 10);
                                w_br(b, 2);
                            w_end(b);
                        w_end(b);
                        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
                        w_local_get(b, 9); w_local_get(b, 12); w_i32_const(b, 0);
                        w_call(b, rt.fn_json_write_str); w_local_tee(b, 9);
                        w_i32_load(b, 0); w_local_set(b, 10);
                        w_local_get(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
                    w_end(b);
                w_else(b);
                    w_is_objlike_local(b, 14);
                    w_if(b, WT_VOID);
                        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
                        w_local_get(b, 14); w_local_get(b, 9); w_i64_extend_i32_u(b);
                        w_local_get(b, 2); w_i32_const(b, 1); w_i32_sub(b);
                        w_call(b, rt.fn_json_plain); w_local_tee(b, 14); w_i64_eqz(b);
                        w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
                        w_local_get(b, 14); w_i32_wrap_i64(b); w_local_tee(b, 9);
                        w_i32_load(b, 0); w_local_set(b, 10);
                        w_local_get(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
                    w_else(b);
                        json_plain_ensure_const(b, rt, 5);
                        w_local_get(b, 14); w_i64_const(b, JS_TRUE); w_i64_eq(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x65757274); w_i32_store(b, 8);
                            big_step(b, 10, 4);
                        w_else(b);
                            w_local_get(b, 14); w_i64_const(b, JS_FALSE); w_i64_eq(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x736c6166); w_i32_store(b, 8);
                                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 'e'); w_i32_store8(b, 12);
                                big_step(b, 10, 5);
                            w_else(b);
                                w_local_get(b, 14); w_i64_const(b, JS_NULL); w_i64_eq(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x6c6c756e); w_i32_store(b, 8);
                                    big_step(b, 10, 4);
                                w_else(b);
                                    w_i64_const(b, 0); w_return(b);
                                w_end(b);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_end(b);
            w_end(b);
            big_step(b, 7, 1); w_br(b, 0);
        w_end(b); w_end(b);
        json_plain_ensure_const(b, rt, 1);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
        w_i32_const(b, ']'); w_i32_const(b, '}'); w_local_get(b, 4); w_select(b); w_i32_store8(b, 8);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
        w_local_get(b, 9); w_i64_extend_i32_u(b); w_return(b);
    w_end(b);
    w_i64_const(b, 0);
    wm_set_func_body(wm, rt.fn_json_plain, 11, 3, 1, b[..]);

    if rt.fn_json_stream_val >= 0 {
        emit_json_stream_val(wm, rt, digits2);
    }
    if rt.fn_sb_write_u32 >= 0 {
        emit_sb_write_u32(wm, rt, digits2);
    }
    if rt.fn_json_str_utf16_len >= 0 {
        emit_json_str_utf16_len(wm, rt);
    }
}

// Compute exact UTF-16 code-unit length of JSON.stringify(str_ptr) with zero heap allocation.
// param: 0=str_ptr(i32) -> i32 (quoted UTF-16 length including surrounding quotes).
fn emit_json_str_utf16_len(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // i32 locals: 1=slen, 2=i, 3=out, 4=ch
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 1);
    w_local_get(b, 0); w_i32_load(b, 4); w_local_tee(b, 4);
    w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_and(b);
    w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_const(b, 2); w_i32_add(b); w_return(b);
    w_end(b);
    w_local_get(b, 4); w_i32_const(b, STR_FLAG_UTF16_LEN | STR_FLAG_JSON_CLEAN); w_i32_and(b);
    w_i32_const(b, STR_FLAG_UTF16_LEN | STR_FLAG_JSON_CLEAN); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_i32_const(b, 3); w_i32_shr_u(b); w_i32_const(b, 2); w_i32_add(b); w_return(b);
    w_end(b);
    w_i32_const(b, 2); w_local_set(b, 3);
    w_i32_const(b, 0); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
        w_i32_const(b, 128); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i32_const(b, 32); w_i32_ge_u(b);
            w_local_get(b, 4); w_i32_const(b, 34); w_i32_ne(b); w_i32_and(b);
            w_local_get(b, 4); w_i32_const(b, 92); w_i32_ne(b); w_i32_and(b);
            w_if(b, WT_VOID);
                big_step(b, 3, 1);
            w_else(b);
                w_local_get(b, 4); w_i32_const(b, 34); w_i32_eq(b);
                w_local_get(b, 4); w_i32_const(b, 92); w_i32_eq(b); w_i32_or(b);
                w_local_get(b, 4); w_i32_const(b, 8); w_i32_eq(b); w_i32_or(b);
                w_local_get(b, 4); w_i32_const(b, 9); w_i32_eq(b); w_i32_or(b);
                w_local_get(b, 4); w_i32_const(b, 10); w_i32_eq(b); w_i32_or(b);
                w_local_get(b, 4); w_i32_const(b, 12); w_i32_eq(b); w_i32_or(b);
                w_local_get(b, 4); w_i32_const(b, 13); w_i32_eq(b); w_i32_or(b);
                w_if(b, WT_VOID);
                    big_step(b, 3, 2);
                w_else(b);
                    big_step(b, 3, 6);
                w_end(b);
            w_end(b);
            big_step(b, 2, 1);
        w_else(b);
            w_local_get(b, 4); w_i32_const(b, 224); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                big_step(b, 3, 1); big_step(b, 2, 2);
            w_else(b);
                w_local_get(b, 4); w_i32_const(b, 240); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    // Lone WTF-8 surrogate (0xED 0xA0..0xBF 0x80..0xBF) escapes as `\udXXX` (6 UTF-16 units).
                    w_local_get(b, 4); w_i32_const(b, 237); w_i32_eq(b);
                    w_local_get(b, 2); w_i32_const(b, 2); w_i32_add(b); w_local_get(b, 1); w_i32_lt_u(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 9);
                        w_i32_const(b, 160); w_i32_ge_u(b);
                        w_if(b, WT_VOID);
                            big_step(b, 3, 6);
                        w_else(b);
                            big_step(b, 3, 1);
                        w_end(b);
                    w_else(b);
                        big_step(b, 3, 1);
                    w_end(b);
                    big_step(b, 2, 3);
                w_else(b);
                    big_step(b, 3, 2); big_step(b, 2, 4);
                w_end(b);
            w_end(b);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 3);
    wm_set_func_body(wm, rt.fn_json_str_utf16_len, 4, 0, 0, b[..]);
}

// Compact leaf helper: append any signed i32 (used for unsigned >= 100 or general i32) into a JSON/SB buffer.
// params: 0=buf(i32), 1=val(i32) -> new_buf(i32)
fn emit_sb_write_u32(wm: WasmModule&, rt: const RtPlan&, digits2: i64) {
    var b: u8[>..] = [];
    // i32 locals: 2..13 (12 i32) so 9=buf, 10=used, 11=cap, 12=val, 13=tmp match json_plain_integer!
    w_local_get(b, 0); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 10);
    w_local_get(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
    w_local_get(b, 1); w_local_set(b, 12);
    json_plain_integer(b, rt, digits2);
    w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
    w_local_get(b, 9);
    wm_set_func_body(wm, rt.fn_sb_write_u32, 12, 0, 0, b[..]);
}

// Stream a single dynamic JS value into a JSON output buffer (buf: i32, val: i64) -> new_buf: i32 (0 = bailout).
// Uses the same local indices (9..17) as emit_json_plain so json_plain_ensure_const & json_plain_integer apply directly.
fn emit_json_stream_val(wm: WasmModule&, rt: const RtPlan&, digits2: i64) {
    var b: u8[>..] = [];
    // params: 0=buf(i32), 1=val(i64)
    // i32 locals 2..13 (12 i32): 9=buf, 10=used, 11=cap, 12=tmp, 13=tmp2
    // i64 locals 14..16 (3 i64): 14=val, 15=word, 16=scratch
    // f64 local 17 (1 f64): 17=num
    w_local_get(b, 0); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 10);
    w_local_get(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
    w_local_get(b, 1); w_local_set(b, 14);
    w_is_num_local(b, 14);
    w_if(b, WT_VOID);
        w_local_get(b, 14); w_f64_reinterpret_i64(b); w_local_tee(b, 17);
        w_i32_trunc_sat_f64_s(b); w_local_tee(b, 12); w_f64_convert_i32_s(b); w_local_get(b, 17); w_f64_eq(b);
        w_if(b, WT_VOID);
            json_plain_integer(b, rt, digits2);
        w_else(b);
            w_local_get(b, 17); w_local_get(b, 17); w_f64_sub(b); w_f64_const(b, 0.0); w_f64_ne(b);
            w_if(b, WT_VOID);
                json_plain_ensure_const(b, rt, 4);
                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x6c6c756e); w_i32_store(b, 8);
                big_step(b, 10, 4);
            w_else(b);
                w_local_get(b, 17); w_i32_const(b, MEM_NUM_BUF + 64); w_call(b, rt.fn_short_decimal); w_local_tee(b, 12);
                w_if(b, WT_VOID);
                    w_i32_const(b, MEM_NUM_BUF + 64); w_local_get(b, 12); w_i32_sub(b); w_local_set(b, 13);
                    w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_local_get(b, 11); w_i32_gt_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
                        w_local_get(b, 9); w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b);
                        w_call(b, rt.fn_json_grow); w_local_tee(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
                    w_end(b);
                    w_local_get(b, 13); w_i32_const(b, 8); w_i32_le_u(b);
                    w_local_get(b, 10); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 11); w_i32_le_u(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b);
                        w_local_get(b, 12); w_i64_load(b, 0); w_i64_store(b, 8);
                    w_else(b);
                        w_local_get(b, 9); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 10); w_i32_add(b);
                        w_local_get(b, 12); w_local_get(b, 13); w_memory_copy(b);
                    w_end(b);
                    w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_local_set(b, 10);
                w_else(b);
                    w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
                    w_json_spill_tlab(b, rt, 9);
                    w_local_get(b, 9); w_i64_extend_i32_u(b);
                    w_local_get(b, 17); w_i32_const(b, 0); w_i32_const(b, 0); w_call(b, rt.fn_num_format);
                    w_call(b, rt.fn_json_append); w_i32_wrap_i64(b); w_return(b);
                w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
        w_local_get(b, 9); w_return(b);
    w_end(b);
    w_has_tag_local(b, 14, TAG_STR);
    w_if(b, WT_VOID);
        w_block(b, WT_VOID);
            w_local_get(b, 14); w_i32_wrap_i64(b); w_local_tee(b, 12);
            w_i32_load(b, 0); w_local_tee(b, 13); w_i32_eqz(b);
            w_if(b, WT_VOID);
                json_plain_ensure_const(b, rt, 2);
                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x2222); w_i32_store16(b, 8);
                big_step(b, 10, 2); w_br(b, 1);
            w_end(b);
            w_local_get(b, 13); w_i32_const(b, 16); w_i32_le_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 13); w_i32_const(b, 8); w_i32_le_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 12); w_i64_load(b, 8); w_local_set(b, 15);
                    json_word_prefix(b, 15, 16, true); w_local_get(b, 13); w_i32_ge_u(b);
                    w_if(b, WT_VOID);
                        json_plain_ensure_const(b, rt, 10);
                        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_local_tee(b, 12);
                        w_i32_const(b, 34); w_i32_store8(b, 8);
                        w_local_get(b, 12); w_local_get(b, 15); w_i64_store(b, 9);
                        w_local_get(b, 12); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 9);
                        w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 10);
                        w_br(b, 3);
                    w_end(b);
                w_else(b);
                    // 9..16-byte clean string fast path using two overlapping 8-byte words.
                    w_local_get(b, 12); w_i64_load(b, 8); w_local_set(b, 15);
                    json_word_prefix(b, 15, 16, true); w_i32_const(b, 8); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 12); w_local_get(b, 13); w_i32_add(b); w_i64_load(b, 0); w_local_set(b, 14);
                        json_word_prefix(b, 14, 16, true); w_i32_const(b, 8); w_i32_eq(b);
                        w_if(b, WT_VOID);
                            json_plain_ensure_const(b, rt, 18);
                            w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_local_tee(b, 12);
                            w_i32_const(b, 34); w_i32_store8(b, 8);
                            w_local_get(b, 12); w_local_get(b, 15); w_i64_store(b, 9);
                            w_local_get(b, 12); w_local_get(b, 13); w_i32_add(b); w_local_get(b, 14); w_i64_store(b, 1);
                            w_local_get(b, 12); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 9);
                            w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 10);
                            w_br(b, 4);
                        w_end(b);
                    w_end(b);
                w_end(b);
            w_end(b);
            w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
            w_local_get(b, 9); w_local_get(b, 12); w_i32_const(b, 0);
            w_call(b, rt.fn_json_write_str); w_return(b);
        w_end(b);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
        w_local_get(b, 9); w_return(b);
    w_end(b);
    w_is_objlike_local(b, 14);
    w_if(b, WT_VOID);
        // Fast path A: dense string array (len 0..8, e.g. tags) without calling fn_json_plain!
        if rt.g_intrinsic_dirty >= 0 {
            w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_has_tag_local(b, 14, TAG_ARR);
                w_if(b, WT_VOID);
                    w_local_get(b, 14); w_i32_wrap_i64(b); w_local_tee(b, 2);
                    w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_eq(b);
                    w_local_get(b, 2); w_i32_load(b, 4); w_global_get(b, rt.g_arr_proto); w_i32_eq(b); w_i32_and(b);
                    w_local_get(b, 2); w_i32_load(b, 12); w_i32_eqz(b); w_i32_and(b);
                    w_local_get(b, 2); w_i32_load(b, 20); w_i32_eqz(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 2); w_i32_load(b, 24); w_local_tee(b, 3); // len
                        w_i32_eqz(b);
                        w_if(b, WT_VOID);
                            json_plain_ensure_const(b, rt, 2);
                            w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x5d5b); w_i32_store16(b, 8);
                            w_local_get(b, 9); w_local_get(b, 10); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                            w_local_get(b, 9); w_return(b);
                        w_end(b);
                        w_local_get(b, 3); w_i32_const(b, 8); w_i32_le_u(b);
                        w_local_get(b, 3); w_local_get(b, 2); w_i32_load(b, 28); w_i32_le_u(b); w_i32_and(b);
                        w_if(b, WT_VOID);
                            // Check all elements are TAG_STR before emitting!
                            w_local_get(b, 2); w_i32_load(b, 32); w_local_set(b, 4); // buf
                            w_i32_const(b, 0); w_local_set(b, 5);
                            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                                w_local_get(b, 4); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                                w_i64_load(b, 0); w_local_set(b, 15);
                                w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                                big_step(b, 5, 1); w_br(b, 0);
                            w_end(b); w_end(b);
                            w_local_get(b, 5); w_local_get(b, 3); w_i32_eq(b);
                            w_if(b, WT_VOID);
                                json_plain_ensure_const(b, rt, 1);
                                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, '['); w_i32_store8(b, 8);
                                big_step(b, 10, 1);
                                w_i32_const(b, 0); w_local_set(b, 5);
                                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                    w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                                    w_local_get(b, 5);
                                    w_if(b, WT_VOID);
                                        json_plain_ensure_const(b, rt, 1);
                                        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, ','); w_i32_store8(b, 8);
                                        big_step(b, 10, 1);
                                    w_end(b);
                                    w_block(b, WT_VOID);
                                        w_local_get(b, 4); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                                        w_i64_load(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 12);
                                        w_i32_load(b, 0); w_local_tee(b, 13); w_i32_eqz(b);
                                        w_if(b, WT_VOID);
                                            json_plain_ensure_const(b, rt, 2);
                                            w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x2222); w_i32_store16(b, 8);
                                            big_step(b, 10, 2); w_br(b, 1);
                                        w_end(b);
                                        w_local_get(b, 13); w_i32_const(b, 8); w_i32_le_u(b);
                                        w_if(b, WT_VOID);
                                            w_local_get(b, 12); w_i64_load(b, 8); w_local_set(b, 15);
                                            json_word_prefix(b, 15, 16, true); w_local_get(b, 13); w_i32_ge_u(b);
                                            w_if(b, WT_VOID);
                                                json_plain_ensure_const(b, rt, 10);
                                                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_local_tee(b, 12);
                                                w_i32_const(b, 34); w_i32_store8(b, 8);
                                                w_local_get(b, 12); w_local_get(b, 15); w_i64_store(b, 9);
                                                w_local_get(b, 12); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 9);
                                                w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 10);
                                                w_br(b, 2);
                                            w_end(b);
                                        w_end(b);
                                        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
                                        w_local_get(b, 9); w_local_get(b, 12); w_i32_const(b, 0);
                                        w_call(b, rt.fn_json_write_str); w_local_tee(b, 9);
                                        w_i32_load(b, 0); w_local_set(b, 10);
                                        w_local_get(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
                                    w_end(b);
                                    big_step(b, 5, 1); w_br(b, 0);
                                w_end(b); w_end(b);
                                json_plain_ensure_const(b, rt, 1);
                                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, ']'); w_i32_store8(b, 8);
                                w_local_get(b, 9); w_local_get(b, 10); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
                                w_local_get(b, 9); w_return(b);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_else(b);
                    // Fast path B: flat OF_RECORD with 1..4 TAG_STR values (e.g. member `{id, name}` in nested-result)!
                    w_has_tag_local(b, 14, TAG_OBJ);
                    w_if(b, WT_VOID);
                        w_local_get(b, 14); w_i32_wrap_i64(b); w_local_tee(b, 2);
                        w_i32_load(b, 0); w_i32_eqz(b); // OK_ORD
                        w_local_get(b, 2); w_i32_load(b, 4); w_global_get(b, rt.g_obj_proto); w_i32_eq(b); w_i32_and(b);
                        w_local_get(b, 2); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_eq(b); w_i32_and(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 2); w_i32_load(b, 12); w_local_tee(b, 3); // cnt
                            w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 4); w_i32_lt_u(b);
                            w_local_get(b, 2); w_i32_load(b, 24); w_local_tee(b, 4); // shape
                            w_i32_load(b, 0); w_local_get(b, 3); w_i32_eq(b); w_i32_and(b);
                            w_local_get(b, 4); w_i32_load(b, 4); w_local_tee(b, 6); // pre-quoted token table (> JSON_KEYS_CLEAN)
                            w_i32_const(b, JSON_KEYS_CLEAN); w_i32_gt_u(b); w_i32_and(b);
                            w_if(b, WT_VOID);
                                w_i32_const(b, 0); w_local_set(b, 5);
                                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                    w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                                    w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                                    w_i64_load(b, RECORD_VALUE_OFFSET); w_local_set(b, 15);
                                    w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                                    big_step(b, 5, 1); w_br(b, 0);
                                w_end(b); w_end(b);
                                w_local_get(b, 5); w_local_get(b, 3); w_i32_eq(b);
                                w_if(b, WT_VOID);
                                    json_plain_ensure_const(b, rt, 1);
                                    w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, '{'); w_i32_store8(b, 8);
                                    big_step(b, 10, 1);
                                    w_i32_const(b, 0); w_local_set(b, 5);
                                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                        w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                                        // Copy pre-quoted `"key":` token directly (plus leading ',' for idx > 0).
                                        w_local_get(b, 6); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                                        w_i32_load(b, 0); w_local_tee(b, 7); w_i32_load(b, 0); w_local_set(b, 8);
                                        w_local_get(b, 10); w_local_get(b, 8); w_i32_add(b); w_i32_const(b, 1); w_i32_add(b);
                                        w_local_get(b, 11); w_i32_gt_u(b);
                                        w_if(b, WT_VOID);
                                            w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
                                            w_local_get(b, 9); w_local_get(b, 10); w_local_get(b, 8); w_i32_add(b); w_i32_const(b, 1); w_i32_add(b);
                                            w_call(b, rt.fn_json_grow); w_local_tee(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
                                        w_end(b);
                                        w_local_get(b, 5);
                                        w_if(b, WT_VOID);
                                            w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, ','); w_i32_store8(b, 8);
                                            big_step(b, 10, 1);
                                        w_end(b);
                                        w_local_get(b, 9); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 10); w_i32_add(b); w_local_set(b, 12);
                                        w_local_get(b, 7); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 13);
                                        w_copy_bytes(b, 12, 13, 8);
                                        w_local_get(b, 10); w_local_get(b, 8); w_i32_add(b); w_local_set(b, 10);
                                        w_block(b, WT_VOID);
                                            w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                                            w_i64_load(b, RECORD_VALUE_OFFSET); w_i32_wrap_i64(b); w_local_tee(b, 12);
                                            w_i32_load(b, 0); w_local_tee(b, 13); w_i32_eqz(b);
                                            w_if(b, WT_VOID);
                                                json_plain_ensure_const(b, rt, 2);
                                                w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x2222); w_i32_store16(b, 8);
                                                big_step(b, 10, 2); w_br(b, 1);
                                            w_end(b);
                                            w_local_get(b, 13); w_i32_const(b, 8); w_i32_le_u(b);
                                            w_if(b, WT_VOID);
                                                w_local_get(b, 12); w_i64_load(b, 8); w_local_set(b, 15);
                                                json_word_prefix(b, 15, 16, true); w_local_get(b, 13); w_i32_ge_u(b);
                                                w_if(b, WT_VOID);
                                                    json_plain_ensure_const(b, rt, 10);
                                                    w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_local_tee(b, 12);
                                                    w_i32_const(b, 34); w_i32_store8(b, 8);
                                                    w_local_get(b, 12); w_local_get(b, 15); w_i64_store(b, 9);
                                                    w_local_get(b, 12); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 9);
                                                    w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 10);
                                                    w_br(b, 2);
                                                w_end(b);
                                            w_end(b);
                                            w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
                                            w_local_get(b, 9); w_local_get(b, 12); w_i32_const(b, 0);
                                            w_call(b, rt.fn_json_write_str); w_local_tee(b, 9);
                                            w_i32_load(b, 0); w_local_set(b, 10);
                                            w_local_get(b, 9); w_i32_load(b, 4); w_local_set(b, 11);
                                        w_end(b);
                                        big_step(b, 5, 1); w_br(b, 0);
                                    w_end(b); w_end(b);
                                    json_plain_ensure_const(b, rt, 1);
                                    w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, '}'); w_i32_store8(b, 8);
                                    w_local_get(b, 9); w_local_get(b, 10); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
                                    w_local_get(b, 9); w_return(b);
                                w_end(b);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_end(b);
            w_end(b);
        }
        w_local_get(b, 14); w_local_get(b, 9); w_i64_extend_i32_u(b); w_i32_const(b, 32);
        w_call(b, rt.fn_json_plain); w_i32_wrap_i64(b); w_local_tee(b, 12);
        if rt.g_sb_busy >= 0 && rt.str_scratch > 0 {
            w_i32_eqz(b); w_local_get(b, 9); w_i32_const(b, rt.str_scratch); w_i32_eq(b); w_i32_and(b);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_sb_busy); w_end(b);
            w_local_get(b, 12);
        }
        w_return(b);
    w_end(b);
    json_plain_ensure_const(b, rt, 5);
    w_local_get(b, 14); w_i64_const(b, JS_TRUE); w_i64_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x65757274); w_i32_store(b, 8);
        big_step(b, 10, 4);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
        w_local_get(b, 9); w_return(b);
    w_end(b);
    w_local_get(b, 14); w_i64_const(b, JS_FALSE); w_i64_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x736c6166); w_i32_store(b, 8);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 'e'); w_i32_store8(b, 12);
        big_step(b, 10, 5);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
        w_local_get(b, 9); w_return(b);
    w_end(b);
    w_local_get(b, 14); w_i64_const(b, JS_NULL); w_i64_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 0x6c6c756e); w_i32_store(b, 8);
        big_step(b, 10, 4);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
        w_local_get(b, 9); w_return(b);
    w_end(b);
    if rt.g_sb_busy >= 0 && rt.str_scratch > 0 {
        w_local_get(b, 9); w_i32_const(b, rt.str_scratch); w_i32_eq(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_sb_busy); w_end(b);
    }
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_json_stream_val, 12, 3, 1, b[..]);
}

// The address of the size hint (13) identifies a static shape, including
// field order and arity. Compare only numbers, immediate values and strings
// by bits. On a miss, leave the slot (5) and values (16, 18) for the plain
// serializer. Branch to the end of the hint block on any failed guard.
fn json_match_result(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 6);
    w_i32_load(b, 0); w_br_if(b, 0);
    w_local_get(b, 6); w_i32_load(b, 4); w_global_get(b, rt.g_obj_proto); w_i32_ne(b); w_br_if(b, 0);
    w_local_get(b, 6); w_i32_load(b, 12); w_local_tee(b, 7);
    w_local_get(b, 13); w_i32_load(b, 4); w_i32_ne(b); w_br_if(b, 0);
    w_local_get(b, 7); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 1); w_i32_gt_u(b); w_br_if(b, 0);
    w_local_get(b, 6); w_i64_load(b, RECORD_VALUE_OFFSET); w_local_tee(b, 16);
    w_i64_const(b, TAG_OBJ); w_i64_ge_u(b); w_br_if(b, 0);
    // The bits of a growing text say nothing about its content.
    if rt.fn_text_slot >= 0 { w_local_get(b, 16); w_marked_text(b); w_br_if(b, 0); }
    w_local_get(b, 7); w_i32_const(b, 2); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 6); w_i64_load(b, RECORD_VALUE_OFFSET + 8); w_local_tee(b, 18);
        w_i64_const(b, TAG_OBJ); w_i64_ge_u(b); w_br_if(b, 1);
        if rt.fn_text_slot >= 0 { w_local_get(b, 18); w_marked_text(b); w_br_if(b, 1); }
    w_end(b);
    // Mix in the first field so alternating values with the same keys
    // can coexist. Collisions still compare the complete record.
    w_local_get(b, 13); w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_xor(b);
    w_i32_const(b, -1640531535); w_i32_mul(b); w_i32_const(b, 32 - JSON_RESULT_BITS); w_i32_shr_u(b);
    w_i32_const(b, JSON_RESULT_SIZE); w_i32_mul(b); w_i32_const(b, rt.json_results); w_i32_add(b);
    w_local_tee(b, 5); w_i32_load(b, 0); w_local_get(b, 13); w_i32_ne(b); w_br_if(b, 0);
    w_local_get(b, 5); w_i64_load(b, 8); w_local_get(b, 16); w_i64_ne(b); w_br_if(b, 0);
    w_local_get(b, 5); w_i64_load(b, 16); w_local_get(b, 18); w_i64_ne(b); w_br_if(b, 0);
    w_local_get(b, 5); w_i32_load(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
}

fn json_try_plain(b: u8[>..]&, rt: const RtPlan&) {
    w_block(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_ne(b); w_br_if(b, 0);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b); w_br_if(b, 0);
        // No inherited hooks on either original prototype chain.
        w_global_get(b, rt.g_obj_proto); w_i32_load(b, 4); w_br_if(b, 0);
        w_global_get(b, rt.g_obj_proto); w_i32_load(b, 12); w_global_get(b, rt.g_object_keys); w_i32_ne(b); w_br_if(b, 0);
        w_global_get(b, rt.g_arr_proto); w_i32_load(b, 4); w_global_get(b, rt.g_obj_proto); w_i32_ne(b); w_br_if(b, 0);
        w_global_get(b, rt.g_arr_proto); w_i32_load(b, 12); w_global_get(b, rt.g_array_keys); w_i32_ne(b); w_br_if(b, 0);
        w_i32_const(b, 0); w_local_set(b, 13);
        if rt.fn_checked_stringify >= 0 {
            w_i32_const(b, 0); w_local_set(b, 5);
            w_i64_const(b, 0); w_local_set(b, 18);
            w_block(b, WT_VOID);
                w_has_tag_local(b, 15, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 14);
                w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_br_if(b, 0);
                w_local_get(b, 14); w_i32_load(b, 24); w_local_tee(b, 14);
                w_i32_load(b, 4); w_i32_const(b, JSON_KEYS_CLEAN); w_i32_le_u(b); w_br_if(b, 0);
                w_local_get(b, 14); w_i32_const(b, 4); w_i32_sub(b); w_local_set(b, 13);
                json_match_result(b, rt);
            w_end(b);
        }
        // Write into the static L1-hot JSON scratch buffer first (zero json_grow for <=16 KiB)
        // and allocate an exact-size final string once the walk completes.
        w_i32_const(b, rt.json_scratch); w_local_tee(b, 9); w_i32_const(b, 0); w_i32_store(b, 0);
        w_local_get(b, 9); w_i32_const(b, JSON_SCRATCH_BYTES - 8); w_i32_store(b, 4);
        w_local_get(b, 15); w_local_get(b, 9); w_i64_extend_i32_u(b); w_i32_const(b, 32);
        w_call(b, rt.fn_json_plain); w_local_tee(b, 17); w_i64_eqz(b); w_br_if(b, 0);
        w_local_get(b, 17); w_i32_wrap_i64(b); w_local_tee(b, 9);
        w_i32_const(b, rt.json_scratch); w_i32_eq(b);
        w_if(b, WT_I64);
            w_i32_const(b, rt.json_scratch + 8);
            w_i32_const(b, rt.json_scratch); w_i32_load(b, 0);
            w_call(b, rt.fn_str_alloc);
        w_else(b);
            w_local_get(b, 9); w_i32_const(b, 0); w_i32_store(b, 4);
            w_local_get(b, 17); w_i64_const(b, TAG_STR); w_i64_or(b);
        w_end(b);
        w_local_set(b, 17);
        if rt.fn_checked_stringify >= 0 {
            w_local_get(b, 13); w_if(b, WT_VOID);
                w_local_get(b, 5); w_if(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 13); w_i32_store(b, 0);
                    w_local_get(b, 5); w_local_get(b, 17); w_i32_wrap_i64(b); w_i32_store(b, 4);
                    w_local_get(b, 5); w_local_get(b, 16); w_i64_store(b, 8);
                    w_local_get(b, 5); w_local_get(b, 18); w_i64_store(b, 16);
                w_end(b);
            w_end(b);
        }
        w_local_get(b, 17); w_return(b);
    w_end(b);
}


// Resolve a property before emitting its comma or key. The result is
// undefined for an omitted property, a complete token for a scalar or
// raw JSON, or a container to visit using the same output buffer.
fn emit_json_prepare(wm: WasmModule&, rt: RtPlan&, m: Model&, tokens: i64) {
    var b: u8[>..] = [];
    // 0 holder (original value at the root), 1 key, 2 frame.
    // Only a callable replacer can observe the synthetic root holder.
    w_local_get(b, 2); w_i32_load(b, 0); w_i32_eqz(b);
    w_if(b, WT_I64);
        w_local_get(b, 0);
        w_local_get(b, 2); w_i64_load(b, 16); w_local_set(b, 12);
        w_has_tag_local(b, 12, TAG_FN);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_call(b, rt.fn_new_record); w_local_get(b, 0);
            w_local_get(b, 1); w_call(b, rt.fn_record_field); w_local_set(b, 0);
        w_end(b);
    w_else(b);
        // Frame +4 is a hint. Recheck the live descriptor after each callback.
        w_local_get(b, 2); w_i32_load(b, 4); w_i32_const(b, -1); w_i32_ne(b);
        w_if(b, WT_I64);
            // The slot belongs to the original snapshot. A descriptor
            // change, growth or deletion clears OF_RECORD before reentry.
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 20);
            w_i32_const(b, OF_RECORD); w_i32_and(b);
            w_if(b, WT_I64);
                w_local_get(b, 3); w_local_get(b, 2); w_i32_load(b, 4); w_i32_const(b, 3);
                w_i32_shl(b); w_i32_add(b); w_i64_load(b, RECORD_VALUE_OFFSET);
                if rt.fn_text_slot >= 0 {
                    w_marked_text(b);
                    w_if(b, WT_I64); w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_prop_get);
                    w_else(b);
                        w_local_get(b, 3); w_local_get(b, 2); w_i32_load(b, 4); w_i32_const(b, 3);
                        w_i32_shl(b); w_i32_add(b); w_i64_load(b, RECORD_VALUE_OFFSET);
                    w_end(b);
                }
            w_else(b);
                // Only a static name of a plain object may enter the caches.
                w_local_get(b, 3); w_i32_load(b, 0); w_i32_eqz(b);
                w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_const(b, rt.data_end); w_i32_lt_u(b); w_i32_and(b);
                w_if(b, WT_I64);
                    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 4); w_i32_add(b);
                    w_call(b, rt.fn_cached_get);
                w_else(b); w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_prop_get); w_end(b);
            w_end(b);
        w_else(b);
            w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_prop_get);
        w_end(b);
    w_end(b);
    w_local_set(b, 10);
    w_is_objlike_local(b, 10); w_has_tag_local(b, 10, TAG_BIG); w_i32_or(b);
    w_if(b, WT_VOID);
        // A new toJSON key must extend the prototype table, even after
        // deletion. Check the original chain and counts on every visit.
        w_block(b, WT_VOID); w_block(b, WT_VOID);
            w_global_get(b, rt.g_obj_proto); w_i32_load(b, 4); w_br_if(b, 0);
            w_global_get(b, rt.g_obj_proto); w_i32_load(b, 12); w_global_get(b, rt.g_object_keys); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 10); w_i32_wrap_i64(b); w_local_set(b, 3);
            w_has_tag_local(b, 10, TAG_ARR);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 1);
                w_local_get(b, 3); w_i32_load(b, 12); w_br_if(b, 1);
                w_local_get(b, 3); w_i32_load(b, 4); w_global_get(b, rt.g_arr_proto); w_i32_ne(b); w_br_if(b, 1);
                w_global_get(b, rt.g_arr_proto); w_i32_load(b, 12); w_global_get(b, rt.g_array_keys); w_i32_ne(b); w_br_if(b, 1);
                w_global_get(b, rt.g_arr_proto); w_local_set(b, 3);
            w_else(b);
                // A checked key list excludes an own toJSON, even after value writes.
                w_has_tag_local(b, 10, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 3); w_i32_load(b, 24); w_i32_load(b, 4); w_i32_eqz(b); w_br_if(b, 1);
            w_end(b);
            w_local_get(b, 3); w_i32_load(b, 4); w_global_get(b, rt.g_obj_proto); w_i32_eq(b); w_br_if(b, 1);
        w_end(b);
            w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "toJSON"); w_call(b, rt.fn_prop_get); w_local_set(b, 12);
            w_has_tag_local(b, 12, TAG_FN);
            w_if(b, WT_VOID); json_callback(b, rt, 10, 1); w_local_set(b, 10); w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 2); w_i64_load(b, 16); w_local_set(b, 12);
    w_has_tag_local(b, 12, TAG_FN);
    w_if(b, WT_VOID); json_callback(b, rt, 0, 2); w_local_set(b, 10); w_end(b);
    json_unbox(b, rt, 10, 12, false);
    w_has_tag_local(b, 10, TAG_OBJ);
    w_if(b, WT_VOID);
        w_local_get(b, 10); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_RAW_JSON); w_i32_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 10); w_i32_wrap_i64(b); w_i64_load(b, 32); w_return(b); w_end(b);
    w_end(b);
    w_has_tag_local(b, 10, TAG_BIG);
    w_if(b, WT_VOID);
        w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot serialize BigInt"); w_call(b, rt.fn_throw_err);
    w_end(b);
    w_has_tag_local(b, 10, TAG_FN);
    w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    w_is_objlike_local(b, 10);
    w_if(b, WT_VOID); w_local_get(b, 10); w_return(b); w_end(b);
    w_local_get(b, 10);
    w_i32_const(b, tokens + JSON_TOKEN_SIZE); w_i32_const(b, 0); w_local_get(b, 2); w_i32_load(b, 0); w_select(b);
    w_call(b, rt.fn_json_scalar);
    wm_set_func_body(wm, rt.fn_json_prepare, 7, 3, 0, b[..]);
}

// Local 12 holds a directly loaded property. Return a token to the
// outer result block, or fall through to ordinary property preparation.
fn json_try_scalar(b: u8[>..]&, rt: const RtPlan&, tokens: i64) {
    w_is_objlike_local(b, 12); w_has_tag_local(b, 12, TAG_BIG); w_i32_or(b); w_br_if(b, 0);
    w_local_get(b, 2); w_i64_load(b, 16); w_local_set(b, 14);
    w_has_tag_local(b, 14, TAG_FN); w_br_if(b, 0);
    w_local_get(b, 12); w_i32_const(b, tokens + JSON_TOKEN_SIZE);
    w_call(b, rt.fn_json_scalar); w_br(b, 1);
}

// InternalizeJSONProperty uses CreateDataProperty even when the reviver
// changed the holder. Only an existing default data slot can be overwritten
// in place. Local 7 is the current array index, 9 the live slot address.
fn json_create_data(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_block(b, WT_VOID);
        w_block(b, WT_VOID);
            w_local_get(b, 10); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 13); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 9);
                w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 9); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_DEFAULT); w_i32_ne(b); w_br_if(b, 1);
                big_step(b, 9, 8);
            w_else(b);
                w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 1);
                // A sealed array rejects a configurable definition even for a writable index.
                w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, OF_SEALED); w_i32_and(b); w_br_if(b, 2);
                w_local_get(b, 7); w_local_get(b, 3); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 3); w_i32_load(b, 32); w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                w_local_tee(b, 9); w_i64_load(b, 0); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 1);
            w_end(b);
            w_touch_intrinsic(b, rt, 3);
            w_local_get(b, 9); w_local_get(b, 14); w_i64_store(b, 0);
            w_br(b, 1);
        w_end(b);
        // Ignore a rejected definition, but propagate exceptions from traps.
        w_define_own_data(b, wm, rt, m, BI_REFLECT_DEF_PROP, 10, 13, 14, 16, 3); w_drop(b);
    w_end(b);
}

// Emit separate pre-order serialization and post-order internalization walks.
// Snapshot keys (or array length) before visiting children. Read each value
// when reached so an earlier callback can modify later siblings.
fn emit_json_walk(wm: WasmModule&, rt: RtPlan&, m: Model&, revive: bool) {
    var b: u8[>..] = [];
    let tokens = rt_align8(rt.data_end);
    if !revive {
        rt.data_end = tokens + 2 * JSON_TOKEN_SIZE;
        emit_json_keys(wm, rt);
        emit_json_plain(wm, rt, m);
        emit_json_prepare(wm, rt, m, tokens);
    }
    let fid = if revive { rt.fn_json_revive } else { rt.fn_json_stringify };
    // Revive takes a holder and key. Stringify takes a prepared value
    // and a private buffer address (zero at the root). Both take frame 2.
    // i32: 3 scratch, 4 child frame, 5 array,
    // 6 len, 7 index, 8 emitted count or parse record, 9 pretty. i64: 10 value, 11 keys,
    // 12 hook, 13 child key, 14 result, 15 text, 16 context.
    if revive {
        w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_prop_get); w_local_set(b, 10);
        // The root frame points directly to its record. Child frames point
        // to the parent's record, which may be absent after a replacement.
        w_local_get(b, 2); w_i32_load(b, 4); w_local_set(b, 8);
        w_local_get(b, 2); w_i32_load(b, 0);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 8);
            w_if(b, WT_VOID); w_local_get(b, 8); w_i32_load(b, 8); w_local_set(b, 8); w_end(b);
        w_end(b);
        w_local_get(b, 8);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_i64_load(b, 32); w_local_get(b, 10); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_has_tag_local(b, 10, TAG_STR); w_local_get(b, 8); w_i64_load(b, 32);
                w_local_get(b, 10); w_call(b, rt.fn_seq); w_i32_and(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 8); w_end(b);
            w_end(b);
        w_end(b);
    } else { w_local_get(b, 0); w_local_set(b, 10); }
    w_is_objlike_local(b, 10);
    w_if(b, WT_VOID);
        if !revive {
            w_local_get(b, 2); w_local_set(b, 3);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 3); w_i32_load(b, 0); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 3); w_i64_load(b, 8); w_local_get(b, 10); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Circular JSON structure"); w_call(b, rt.fn_throw_err);
                w_end(b);
                w_local_get(b, 3); w_i32_load(b, 0); w_local_set(b, 3); w_br(b, 0);
            w_end(b); w_end(b);
        }
        if revive {
            w_i32_const(b, 48); w_call(b, rt.fn_alloc); w_local_set(b, 4);
        } else {
            // Each depth has at most one active child. Reuse its frame
            // across siblings. Reentrant stringify has a separate root.
            w_local_get(b, 2); w_i32_load(b, 48); w_local_tee(b, 4); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_const(b, 56); w_call(b, rt.fn_alloc);
                w_local_tee(b, 4); w_i32_store(b, 48);
            w_end(b);
        }
        w_local_get(b, 4);
        w_local_get(b, 2); w_i32_const(b, 48); w_memory_copy(b);
        w_local_get(b, 4); w_local_get(b, 2); w_i32_store(b, 0);
        w_local_get(b, 4); w_local_get(b, 10); w_i64_store(b, 8);
        if revive { w_local_get(b, 4); w_local_get(b, 8); w_i32_store(b, 4); }
        else { w_local_get(b, 4); w_i32_const(b, -1); w_i32_store(b, 4); }
        // Only proxies need the recursive IsArray check.
        w_local_get(b, 10); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
        w_if(b, WT_I32);
            w_builtin_one(b, rt, BI_ARR_IS_ARRAY, 10, 3); w_i64_const(b, JS_TRUE); w_i64_eq(b);
        w_else(b); w_has_tag_local(b, 10, TAG_ARR); w_end(b);
        w_local_tee(b, 5);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0);
            w_i32_const(b, OK_ARR); w_i32_eq(b);
            w_if(b, WT_I32); w_array_length(b, 3);
            w_else(b); w_arraylike_length(b, wm, rt, m, 10); w_end(b);
            w_local_set(b, 6);
        w_else(b);
            w_local_get(b, 2); w_i64_load(b, 24); w_local_set(b, 11);
            w_has_tag_local(b, 11, TAG_ARR); w_i32_eqz(b);
            w_if(b, WT_VOID);
                if !revive {
                    // Local 8 counts emitted children. Local 16 is unused
                    // by stringify and holds the private key snapshot.
                    w_local_get(b, 10); w_call(b, rt.fn_json_keys); w_i64_extend_i32_u(b); w_local_tee(b, 16);
                    w_i64_eqz(b); w_if(b, WT_VOID);
                }
                w_builtin_one(b, rt, BI_OBJ_KEYS, 10, 3); w_local_set(b, 11);
                if !revive { w_end(b); }
            w_end(b);
            if !revive {
                w_local_get(b, 16); w_i32_wrap_i64(b);
                w_if(b, WT_I32); w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 0);
                w_else(b);
            }
            w_local_get(b, 11); w_i32_wrap_i64(b); w_i32_load(b, 24);
            if !revive { w_end(b); }
            w_local_set(b, 6);
        w_end(b);
        if !revive {
            w_local_get(b, 2); w_i64_load(b, 32); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_tee(b, 9);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_local_get(b, 2); w_i64_load(b, 40); w_local_get(b, 2); w_i64_load(b, 32);
                w_call(b, rt.fn_str_concat); w_i64_store(b, 40);
            w_end(b);
            // A nested container appends to its parent, returning the
            // updated address if a growth operation moved the buffer.
            w_local_get(b, 1); w_i64_eqz(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 72); w_call(b, rt.fn_alloc); w_local_tee(b, 3); w_i32_const(b, 1); w_i32_store(b, 0);
                w_local_get(b, 3); w_i32_const(b, 64); w_i32_store(b, 4);
                w_local_get(b, 3); w_i32_const(b, '['); w_i32_const(b, '{'); w_local_get(b, 5); w_select(b); w_i32_store8(b, 8);
                w_local_get(b, 3); w_i64_extend_i32_u(b); w_local_set(b, 15);
            w_else(b);
                w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "["); w_push_static_str(b, wm, rt, m, "{");
                w_local_get(b, 5); w_select(b); w_call(b, rt.fn_json_append); w_local_set(b, 15);
            w_end(b);
        }
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 7); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 1);
            if !revive {
                w_block(b, WT_I64); w_block(b, WT_VOID);
                    // A dense primitive element cannot invoke toJSON. Unless
                    // a replacer observes the index, omit its string key.
                    w_local_get(b, 5); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, 10); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0);
                    w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
                    w_local_get(b, 7); w_local_get(b, 3); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 0);
                    w_dense_item(b, 10, 7); w_local_tee(b, 12); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
                    json_try_scalar(b, rt, tokens);
                w_end(b);
            }
            w_local_get(b, 5);
            w_if(b, WT_I64); w_local_get(b, 7); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str);
            w_else(b);
                if !revive {
                    w_local_get(b, 16); w_i32_wrap_i64(b);
                    w_if(b, WT_I64);
                        // Only the ordinary record snapshot has one key
                        // per original table slot, in the same order.
                        w_local_get(b, 4); w_local_get(b, 7); w_i32_store(b, 4);
                        w_local_get(b, 16); w_i32_wrap_i64(b); w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b);
                        w_i32_add(b); w_i64_load(b, 8);
                    w_else(b);
                }
                w_dense_item(b, 11, 7);
                if !revive { w_end(b); }
            w_end(b); w_local_set(b, 13);
            if !revive {
                w_block(b, WT_VOID);
                    w_local_get(b, 16); w_i64_eqz(b); w_br_if(b, 0);
                    w_local_get(b, 10); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 20);
                    w_i32_const(b, OF_RECORD); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, 3); w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b);
                    w_i32_add(b); w_i64_load(b, RECORD_VALUE_OFFSET); w_local_set(b, 12);
                    json_try_scalar(b, rt, tokens);
                w_end(b);
            }
            w_local_get(b, 10); w_local_get(b, 13); w_local_get(b, 4);
            w_call(b, if revive { fid } else { rt.fn_json_prepare });
            if !revive { w_end(b); }
            w_local_set(b, 14);
            if revive {
                w_local_get(b, 14); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_local_get(b, 13); w_call(b, rt.fn_prop_del); w_drop(b);
                w_else(b);
                    json_create_data(b, wm, rt, m);
                w_end(b);
            }
            big_step(b, 7, 1);
            if !revive {
                w_local_get(b, 14); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 5); w_i32_eqz(b); w_br_if(b, 1);
                    w_push_static_str(b, wm, rt, m, "null"); w_local_set(b, 14);
                w_end(b);
                w_local_get(b, 8);
                w_if(b, WT_VOID);
                    w_local_get(b, 15); w_push_static_str(b, wm, rt, m, ","); w_call(b, rt.fn_json_append); w_local_set(b, 15);
                w_end(b);
                w_i32_const(b, 1); w_local_set(b, 8);
                json_indent(b, wm, rt, m, 4);
                w_local_get(b, 5); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    // Index the snapshot by the visited key, including
                    // siblings omitted by a replacer or undefined value.
                    w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 3);
                    w_if(b, WT_I32); w_local_get(b, 3); w_i32_load(b, 4); w_else(b); w_i32_const(b, 0); w_end(b);
                    w_local_tee(b, 3); w_i32_const(b, 3); w_i32_le_u(b); w_local_get(b, 9); w_i32_or(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 15); w_local_get(b, 13); w_i32_const(b, tokens); w_call(b, rt.fn_json_scalar); w_call(b, rt.fn_json_append);
                        w_push_static_str(b, wm, rt, m, ": "); w_push_static_str(b, wm, rt, m, ":"); w_local_get(b, 9); w_select(b);
                        w_call(b, rt.fn_json_append); w_local_set(b, 15);
                    w_else(b);
                        w_local_get(b, 15); w_local_get(b, 3); w_local_get(b, 7); w_i32_const(b, 1); w_i32_sub(b);
                        w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
                        w_call(b, rt.fn_json_append); w_local_set(b, 15);
                    w_end(b);
                w_end(b);
                w_has_tag_local(b, 14, TAG_STR);
                w_if(b, WT_I64);
                    w_local_get(b, 15); w_local_get(b, 14); w_call(b, rt.fn_json_append);
                w_else(b);
                    w_local_get(b, 14); w_local_get(b, 15); w_local_get(b, 4); w_call(b, fid);
                w_end(b); w_local_set(b, 15);
            }
            w_br(b, 0);
        w_end(b); w_end(b);
        if !revive {
            w_local_get(b, 8); w_if(b, WT_VOID); json_indent(b, wm, rt, m, 2); w_end(b);
            w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "]"); w_push_static_str(b, wm, rt, m, "}");
            w_local_get(b, 5); w_select(b); w_call(b, rt.fn_json_append); w_local_set(b, 15);
            w_local_get(b, 1); w_i64_eqz(b);
            w_if(b, WT_VOID);
                // Only the root publishes the buffer as a JS string.
                w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_const(b, 0); w_i32_store(b, 4);
                w_local_get(b, 15); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
            w_end(b);
            w_local_get(b, 15); w_return(b);
        }
    w_end(b);
    if revive {
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 16);
        w_local_get(b, 2); w_i64_load(b, 16); w_local_set(b, 12);
        w_local_get(b, 8);
        w_if(b, WT_VOID);
            w_is_objlike_local(b, 10); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 16); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "source");
                w_local_get(b, 8); w_i64_load(b, 40); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_end(b);
        w_end(b);
        json_callback(b, rt, 0, 3);
    } else { w_local_get(b, 10); }
    wm_set_func_body(wm, fid, 7, 7, 0, b[..]);
}

// The cursor holds the input offset (+0), latest source record (+8),
// token start (+16) and previous object (+20). Only revivers use this
// wrapper. Each record keeps the value (+32), primitive source (+40) and
// child records by property name. Duplicate names replace earlier records.
fn emit_json_parse_record(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 input, 1 cursor, 2 record ptr, 3 result
    w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 2);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_call(b, rt.fn_json_parse_inner); w_local_set(b, 3);
    w_local_get(b, 2); w_local_get(b, 3); w_i64_store(b, 32);
    w_is_objlike_local(b, 3); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 0); w_local_get(b, 1); w_i32_load(b, 16);
        w_local_get(b, 1); w_i32_load(b, 0); w_call(b, rt.fn_str_slice); w_i64_store(b, 40);
    w_end(b);
    w_local_get(b, 1); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_i64_store(b, 8);
    w_local_get(b, 3);
    wm_set_func_body(wm, rt.fn_json_parse, 1, 1, 0, b[..]);
}

fn json_save_child(b: u8[>..]&, rt: const RtPlan&, array: bool) {
    w_local_get(b, 7);
    w_if(b, WT_VOID);
        w_local_get(b, 7);
        if array {
            w_local_get(b, 8); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i32_const(b, 1);
            w_i32_sub(b); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str);
        } else { w_local_get(b, 9); }
        w_local_get(b, 1); w_i64_load(b, 8); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
    w_end(b);
}

// Both JSON.parse dispatch paths have already built the root value.
// Reject extra tokens here without re-entering the parser.
fn json_check_end(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, input: i64, len: i64, pos: i64, ch: i64) {
    w_i32_const(b, MEM_JSON_CURSOR); w_i32_load(b, 0); w_local_set(b, pos);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, pos); w_local_get(b, len); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, input); w_local_get(b, pos); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, ch);
        w_i32_const(b, 32); w_i32_eq(b);
        w_local_get(b, ch); w_i32_const(b, 9); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b); w_i32_or(b);
        w_local_get(b, ch); w_i32_const(b, 13); w_i32_eq(b); w_i32_or(b);
        w_i32_eqz(b); w_if(b, WT_VOID);
            w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Unexpected non-whitespace character after JSON data");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        big_step(b, pos, 1); w_br(b, 0);
    w_end(b); w_end(b);
}

fn json_syntax_error(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Invalid JSON token"); w_call(b, rt.fn_throw_err);
}

// JSON number grammar. Peek returns -1 at end of input.
fn json_peek(b: u8[>..]&) {
    w_local_get(b, 3); w_local_get(b, 2); w_i32_lt_u(b);
    w_if(b, WT_I32); w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8);
    w_else(b); w_i32_const(b, -1); w_end(b);
}
fn json_advance(b: u8[>..]&) {
    w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
}
fn json_digits(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, collect: bool) {
    w_local_get(b, 3); w_local_set(b, 6);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8);
        w_i32_const(b, '0'); w_i32_sub(b); w_local_tee(b, 4); w_i32_const(b, 9); w_i32_gt_u(b); w_br_if(b, 1);
        if collect {
            // Long tokens use the original bytes, so their accumulator
            // may wrap without affecting the conversion.
            w_local_get(b, 8); w_i64_const(b, 10); w_i64_mul(b);
            w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, 8);
        }
        json_advance(b); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 3); w_local_get(b, 6); w_i32_eq(b);
    w_if(b, WT_VOID); json_syntax_error(b, wm, rt, m); w_end(b);
    if collect {
        // Undo the digit normalization once, even on a non-digit.
        w_local_get(b, 4); w_i32_const(b, '0'); w_i32_add(b); w_local_set(b, 4);
    }
}

// Short numeric tokens were validated while collecting their digits in 8.
// Longer significands and exponent notation use the full decimal converter.
fn json_short_number(b: u8[>..]&) {
    w_block(b, WT_VOID);
        // All 19-digit magnitudes fit in u64. Counting the dot and
        // leading integer digit bounds the decimal divisor by 10^17.
        w_local_get(b, 3); w_local_get(b, 5); w_i32_sub(b); w_i32_const(b, 19); w_i32_gt_u(b); w_br_if(b, 0);
        w_local_get(b, 8); w_f64_convert_i64_u(b); w_local_set(b, 11);
        w_local_get(b, 7);
        w_if(b, WT_VOID);
            w_i64_const(b, 1); w_local_set(b, 9);
            w_loop(b, WT_VOID);
                w_local_get(b, 9); w_i64_const(b, 10); w_i64_mul(b); w_local_set(b, 9);
                w_local_get(b, 7); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 7); w_br_if(b, 0);
            w_end(b);
            // Powers of ten through 10^22 are exact in binary64.
            w_local_get(b, 11); w_local_get(b, 9); w_f64_convert_i64_u(b); w_f64_div(b); w_local_set(b, 11);
            w_local_get(b, 8); w_i64_const(b, 9007199254740992); w_i64_gt_u(b);
            w_if(b, WT_VOID);
                // The numerator conversion may have rounded. For a quotient
                // m/2^e with equal neighbor spacing its error is below 1.5
                // ulps (one from conversion plus half from division). Thus
                // n*2^e - m*d fits comfortably in a signed word even when
                // the two terms wrap. Leave powers of two to the full path.
                w_local_get(b, 11); w_i64_reinterpret_f64(b); w_local_tee(b, 10);
                w_i64_const(b, 4503599627370495); w_i64_and(b); w_i64_eqz(b); w_br_if(b, 2);
                w_i32_const(b, 1075); w_local_get(b, 10); w_i64_const(b, 52); w_i64_shr_u(b);
                w_i32_wrap_i64(b); w_i32_sub(b); w_local_tee(b, 4); w_i32_const(b, 63); w_i32_gt_u(b); w_br_if(b, 2);
                w_local_get(b, 8); w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_shl(b);
                w_local_get(b, 10); w_i64_const(b, 4503599627370495); w_i64_and(b);
                w_i64_const(b, 4503599627370496); w_i64_or(b); w_local_get(b, 9); w_i64_mul(b);
                w_i64_sub(b); w_local_set(b, 8);
                // Even candidates keep exact halfway cases.
                w_local_get(b, 9); w_i64_const(b, 1); w_i64_shr_u(b);
                w_local_get(b, 10); w_i64_const(b, 1); w_i64_and(b); w_i64_sub(b); w_local_set(b, 9);
                w_local_get(b, 10);
                w_local_get(b, 8); w_local_get(b, 9); w_i64_gt_s(b); w_i64_extend_i32_u(b); w_i64_add(b);
                w_i64_const(b, 0); w_local_get(b, 8); w_i64_sub(b); w_local_get(b, 9); w_i64_gt_s(b);
                w_i64_extend_i32_u(b); w_i64_sub(b); w_f64_reinterpret_i64(b); w_local_set(b, 11);
            w_end(b);
        w_end(b);
        w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
        w_local_get(b, 0); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, '-'); w_i32_eq(b);
        w_if(b, WT_F64); w_local_get(b, 11); w_f64_neg(b); w_else(b); w_local_get(b, 11); w_end(b);
        w_i64_reinterpret_f64(b); w_return(b);
    w_end(b);
}

fn json_keyword(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, word: const u8[:], value: i64) {
    w_local_get(b, 4); w_i32_const(b, word[0]); w_i32_eq(b);
    w_if(b, WT_VOID);
        // true, null and false have a four-byte prefix and at most one suffix byte.
        var prefix: i64 = 0;
        for i in 4 { prefix |= (word[i] as! i64) << (8 * i); }
        w_local_get(b, 2); w_local_get(b, 3); w_i32_sub(b); w_i32_const(b, word.len); w_i32_lt_u(b);
        w_if(b, WT_VOID); json_syntax_error(b, wm, rt, m); w_end(b);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load(b, 8);
        w_i32_const(b, prefix); w_i32_ne(b);
        if word.len == 5 {
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 12);
            w_i32_const(b, word[4]); w_i32_ne(b); w_i32_or(b);
        }
        w_if(b, WT_VOID); json_syntax_error(b, wm, rt, m); w_end(b);
        big_step(b, 3, word.len);
        w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
        w_i64_const(b, value); w_return(b);
    w_end(b);
}

// Keep the first non-space byte in local 4, or -1 at the end of input.
// JSON whitespace is exactly space, tab, LF or CR.
fn json_skip_space(b: u8[>..]&) {
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_i32_const(b, -1); w_local_set(b, 4);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
        w_i32_const(b, 32); w_i32_gt_u(b); w_br_if(b, 1);
        w_local_get(b, 4); w_i32_const(b, 32); w_i32_eq(b);
        w_local_get(b, 4); w_i32_const(b, 9); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b); w_i32_or(b);
        w_local_get(b, 4); w_i32_const(b, 13); w_i32_eq(b); w_i32_or(b);
        w_i32_eqz(b); w_br_if(b, 1);
        json_advance(b); w_br(b, 0);
    w_end(b); w_end(b);
}

// Resume the enclosing element loop on a comma, or leave it at the
// closing delimiter. A trailing comma still requires another element.
fn json_separator(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, close: i64) {
    w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 3);
    json_skip_space(b);
    json_advance(b);
    w_local_get(b, 4); w_i32_const(b, ','); w_i32_eq(b); w_br_if(b, 0);
    w_local_get(b, 4); w_i32_const(b, close); w_i32_eq(b); w_br_if(b, 1);
    w_i32_const(b, 4);
    if close == ']' { w_push_static_str(b, wm, rt, m, "Expected ',' or ']' in JSON array"); }
    else { w_push_static_str(b, wm, rt, m, "Expected ',' or '}' in JSON object"); }
    w_call(b, rt.fn_throw_err);
}

// Scan for the closing quote once. Most keys need only one copy. When
// there are escapes, the encoded token bounds the decoded payload, even
// when a raw surrogate and an escaped one form a pair at a boundary.
// The largest table made in advance for a parsed object.
const JSON_TABLE_MAX: i64 = 256;

fn emit_json_string(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 input, 1 parser state, 2 opening quote (then end), 3 candidate key (then cursor),
    // 4-7 decoder registers, 8 cache slot or decode buffer, 9 first escape or zero,
    // 10 key candidate (0 for unknown, -1 for a value), 11 start.
    w_local_get(b, 3); w_local_set(b, 10);
    w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 11); w_local_set(b, 3);
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b);
        w_if(b, WT_VOID); json_syntax_error(b, wm, rt, m); w_end(b);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 5);
        w_i32_const(b, 34); w_i32_eq(b); w_br_if(b, 1);
        w_local_get(b, 5); w_i32_const(b, 32); w_i32_lt_u(b);
        w_if(b, WT_VOID); json_syntax_error(b, wm, rt, m); w_end(b);
        w_local_get(b, 5); w_i32_const(b, 92); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 3); w_local_set(b, 9); w_end(b);
            big_step(b, 3, 2); w_br(b, 1);
        w_end(b);
        big_step(b, 3, 1);
        // Only scan words inside a plain run. The opening quote and
        // escape paths can never skip a delimiter or a raw control.
        w_local_get(b, 2); w_local_get(b, 3); w_i32_sub(b); w_i32_const(b, 8); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i64_load(b, 8); w_local_set(b, 12);
            w_local_get(b, 3); json_word_prefix(b, 12, 13, false); w_i32_add(b); w_local_set(b, 3);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 1); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
    // Pre-seed a 64-slot immutable table of static strings (> 8 bytes) keyed
    // by their final 8 bytes so parsed long keys match compile-time static
    // pointers even across GC cycles that clear the key cache.
    let static_long_keys = rt_align8(rt.data_end);
    rt.data_end = static_long_keys + 64 * 4;
    var long_used: bool[>..] = [];
    long_used.resize(64, false);
    var lbuf: u8[>..] = [];
    for atom in rt.atom_ptr.len {
        let ptr = rt.atom_ptr[atom];
        if ptr == 0 { continue; }
        let s = model_atom_bytes(m, atom);
        if s.len <= 8 || s.len > 64 { continue; }
        var tail: u64 = 0;
        let off = s.len - 8;
        for k in 8 { tail |= (s[off + k] as u64) << ((8 * k) as u64); }
        let slot = ((tail * 0x9e3779b97f4a7c15) >> 58) as! i64;
        if long_used[slot] { continue; }
        long_used[slot] = true;
        lbuf.clear();
        for k in 4 { lbuf.push(((ptr >> (8 * k)) & 255) as! u8); }
        wm_add_data(wm, static_long_keys + slot * 4, lbuf[..]);
    }

    w_local_get(b, 9); w_i32_eqz(b);
    w_if(b, WT_VOID);
        // For unpredicted object keys longer than the short string pool,
        // check compile-time static keys and a weak pointer table selected
        // by the final word. Always verify the entire key before reusing it.
        w_local_get(b, 10); w_i32_const(b, -1); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_i32_eqz(b);
            w_local_get(b, 3); w_local_get(b, 11); w_i32_sub(b); w_i32_const(b, 8); w_i32_gt_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i64_load(b, 0);
                w_i64_const(b, -7046029254386353131); w_i64_mul(b); w_local_tee(b, 12);
                w_i64_const(b, 64 - JSON_KEY_CACHE_BITS - 2); w_i64_shr_u(b); w_i32_wrap_i64(b);
                w_i32_const(b, JSON_KEY_CACHE_BYTES - 4); w_i32_and(b); w_i32_const(b, rt.json_keys); w_i32_add(b);
                w_local_tee(b, 8); w_i32_load(b, 0); w_local_tee(b, 10); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 12); w_i64_const(b, 56); w_i64_shr_u(b); w_i32_wrap_i64(b);
                    w_i32_const(b, 252); w_i32_and(b); w_i32_const(b, static_long_keys); w_i32_add(b);
                    w_i32_load(b, 0); w_local_set(b, 10);
                w_end(b);
            w_end(b);
            // A match is safe only after validating the entire unescaped key.
            // Compare from the end. On a partial word the eight-byte string
            // headers keep both loads in bounds. Ignore bytes before the key.
            w_block(b, WT_VOID);
                w_local_get(b, 10); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 3); w_local_get(b, 11); w_i32_sub(b); w_local_tee(b, 6);
                w_local_get(b, 10); w_i32_load(b, 0); w_i32_ne(b); w_br_if(b, 0);
                w_local_get(b, 6); w_i32_const(b, 8); w_i32_gt_u(b);
                w_if(b, WT_VOID);
                    w_loop(b, WT_VOID);
                        w_local_get(b, 0); w_local_get(b, 11); w_i32_add(b); w_local_get(b, 6); w_i32_add(b); w_i64_load(b, 0);
                        w_local_get(b, 10); w_local_get(b, 6); w_i32_add(b); w_i64_load(b, 0); w_i64_ne(b); w_br_if(b, 2);
                        big_step(b, 6, -8);
                        w_local_get(b, 6); w_i32_const(b, 8); w_i32_gt_u(b); w_br_if(b, 0);
                    w_end(b);
                w_end(b);
                w_local_get(b, 0); w_local_get(b, 11); w_i32_add(b); w_local_get(b, 6); w_i32_add(b); w_i64_load(b, 0);
                w_local_get(b, 10); w_local_get(b, 6); w_i32_add(b); w_i64_load(b, 0); w_i64_xor(b);
                w_i32_const(b, 8); w_local_get(b, 6); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
                w_i64_extend_i32_u(b); w_i64_shr_u(b); w_i64_eqz(b);
                w_local_get(b, 6); w_i32_eqz(b); w_i32_or(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
                w_end(b);
            w_end(b);
        w_end(b);
        if rt.tmp_arena > 0 {
            w_global_get(b, rt.g_tmp_arena_on);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 11); w_i32_sub(b); w_local_tee(b, 6);
                w_i32_const(b, 1024); w_i32_le_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 6); w_i32_const(b, 15); w_i32_add(b); w_i32_const(b, -8); w_i32_and(b); w_local_set(b, 5);
                    w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, 4);
                    w_local_get(b, 5); w_i32_add(b); w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 4); w_local_get(b, 5); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                        w_local_get(b, 4); w_local_get(b, 6); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                        w_local_get(b, 6);
                        w_if(b, WT_VOID);
                            w_local_get(b, 4); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 5);
                            w_local_get(b, 0); w_local_get(b, 11); w_i32_add(b); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 9);
                            w_copy_bytes(b, 5, 9, 6);
                        w_end(b);
                        w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
                    w_end(b);
                w_end(b);
            w_end(b);
        }
        w_local_get(b, 0); w_local_get(b, 11); w_i32_add(b); w_i32_const(b, 8); w_i32_add(b);
        w_local_get(b, 3); w_local_get(b, 11); w_i32_sub(b); w_call(b, rt.fn_str_alloc); w_local_set(b, 12);
        w_local_get(b, 8);
        w_if(b, WT_VOID); w_local_get(b, 8); w_local_get(b, 12); w_i32_wrap_i64(b); w_i32_store(b, 0); w_end(b);
        w_local_get(b, 12); w_return(b);
    w_end(b);
    w_local_get(b, 3); w_local_tee(b, 2); w_local_get(b, 11); w_i32_sub(b);
    w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 8);
    w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 4);
    w_local_get(b, 0); w_local_get(b, 11); w_i32_add(b); w_i32_const(b, 8); w_i32_add(b);
    w_local_get(b, 9); w_local_tee(b, 3); w_local_get(b, 11); w_i32_sub(b); w_local_tee(b, 6); w_memory_copy(b);
    w_local_get(b, 4); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 4);

    // A nonzero entry decodes one of the eight simple escapes.
    let escapes = rt.data_end;
    rt.data_end += 256;
    var table: u8[>..] = [];
    table.resize(116 - 34 + 1, 0);
    table[34 - 34] = 34; table[47 - 34] = 47; table[92 - 34] = 92;
    table[98 - 34] = 8; table[102 - 34] = 12; table[110 - 34] = 10;
    table[114 - 34] = 13; table[116 - 34] = 9;
    wm_add_data(wm, escapes + 34, table[..]);

    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 5);
        w_i32_const(b, 92); w_i32_eq(b);
        w_if(b, WT_VOID);
            // The scan always skips one byte after a backslash.
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 9); w_local_tee(b, 5);
            w_i32_const(b, 117); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_block(b, WT_VOID); w_block(b, WT_VOID);
                    w_decode_hex(b, wm, rt, 4); w_br(b, 1);
                w_end(b);
                    json_syntax_error(b, wm, rt, m);
                w_end(b);
            w_else(b);
                w_local_get(b, 5); w_i32_load8_u(b, escapes); w_local_tee(b, 5); w_i32_eqz(b);
                w_if(b, WT_VOID); json_syntax_error(b, wm, rt, m); w_end(b);
                big_step(b, 3, 2);
            w_end(b);
        w_else(b);
            // Copy raw WTF-8 bytes intact. Only an ED lead can start a
            // low surrogate that joins a preceding escaped high surrogate.
            w_local_get(b, 5); w_i32_const(b, 237); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_local_get(b, 5); w_i32_store8(b, 0);
                big_step(b, 3, 1); big_step(b, 4, 1);
                w_local_get(b, 3); w_local_get(b, 2); w_i32_lt_u(b); w_br_if(b, 2);
                w_br(b, 3);
            w_end(b);
            w_read_wtf8(b);
        w_end(b);
        w_decode_emit(b, rt);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_lt_u(b); w_br_if(b, 0);
    w_end(b); w_end(b);
    w_decode_finish(b);
    wm_set_func_body(wm, rt.fn_json_string, 8, 2, 0, b[..]);
}

// At the root, capture is the reviver flag. During recursion it is the
// parent record pointer, which is nonzero only when capturing sources.
fn json_parse_value(b: u8[>..]&, rt: const RtPlan&, input: i64, cursor: i64, capture: i64) {
    w_local_get(b, capture);
    w_if(b, WT_I64);
        w_local_get(b, input); w_local_get(b, cursor); w_call(b, rt.fn_json_parse);
    w_else(b);
        w_local_get(b, input); w_local_get(b, cursor); w_i32_const(b, 0); w_call(b, rt.fn_json_parse_inner);
    w_end(b);
}

fn emit_json_save_shape(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // param 0: obj(i32); locals i32: 1=count, 2=old_snap, 3=new_snap, 4=key, 5=klen, 6=idx, 7=i, 8=ch
    w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b);
    w_if(b, WT_VOID); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_load(b, 12); w_local_tee(b, 1); w_i32_const(b, 1); w_i32_lt_u(b);
    w_local_get(b, 1); w_i32_const(b, 8); w_i32_gt_u(b); w_i32_or(b);
    w_if(b, WT_VOID); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_load(b, 24); w_local_tee(b, 2); w_i32_eqz(b);
    w_if(b, WT_VOID); w_return(b); w_end(b);
    // Validate that every key is a short, unescaped JSON key (1..32 bytes, >= 32, not '"' or '\\').
    w_i32_const(b, 0); w_local_set(b, 6);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 6); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 2); w_local_get(b, 6); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
        w_i32_load(b, 8); w_local_tee(b, 4); w_i32_load(b, 0); w_local_tee(b, 5);
        w_i32_const(b, 1); w_i32_lt_u(b); w_local_get(b, 5); w_i32_const(b, 32); w_i32_gt_u(b); w_i32_or(b);
        w_if(b, WT_VOID); w_return(b); w_end(b);
        w_i32_const(b, 0); w_local_set(b, 7);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 7); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 4); w_local_get(b, 7); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 8);
            w_i32_const(b, 32); w_i32_lt_u(b);
            w_local_get(b, 8); w_i32_const(b, 34); w_i32_eq(b); w_i32_or(b);
            w_local_get(b, 8); w_i32_const(b, 92); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_return(b); w_end(b);
            big_step(b, 7, 1); w_br(b, 0);
        w_end(b); w_end(b);
        big_step(b, 6, 1); w_br(b, 0);
    w_end(b); w_end(b);
    // Compute 4-way bucket from key0's first two raw JSON bytes (k0, k1 or '"').
    w_local_get(b, 2); w_i32_load(b, 8); w_local_tee(b, 4); w_i32_load8_u(b, 8);
    w_i32_const(b, 31); w_i32_mul(b);
    w_local_get(b, 4); w_i32_load(b, 0); w_i32_const(b, 2); w_i32_ge_u(b);
    w_if(b, WT_I32); w_local_get(b, 4); w_i32_load8_u(b, 9);
    w_else(b); w_i32_const(b, 34); w_end(b);
    w_i32_add(b); w_i32_const(b, JSON_SHAPE_BUCKETS - 1); w_i32_and(b);
    w_i32_const(b, 4); w_i32_shl(b); w_i32_const(b, rt.json_shapes); w_i32_add(b); w_local_set(b, 7);
    // Allocate a standalone immutable key snapshot so sharing never retains obj's values.
    w_local_get(b, 1); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 5);
    w_call(b, rt.fn_alloc); w_local_set(b, 3);
    w_local_get(b, 3); w_local_get(b, 2); w_local_get(b, 5); w_memory_copy(b);
    w_local_get(b, 3); w_i32_const(b, 0); w_i32_store(b, 4);
    w_local_get(b, 0); w_local_get(b, 3); w_i32_store(b, 24);
    w_local_get(b, 7); w_local_get(b, 7); w_i32_load(b, 8); w_i32_store(b, 12);
    w_local_get(b, 7); w_local_get(b, 7); w_i32_load(b, 4); w_i32_store(b, 8);
    w_local_get(b, 7); w_local_get(b, 7); w_i32_load(b, 0); w_i32_store(b, 4);
    w_local_get(b, 7); w_local_get(b, 3); w_i32_store(b, 0);
    wm_set_func_body(wm, rt.fn_json_save_shape, 8, 0, 0, b[..]);
}

fn json_shape_bail(b: u8[>..]&, rt: const RtPlan&) {
    if rt.tmp_arena > 0 {
        w_local_get(b, 12);
        w_if(b, WT_VOID); w_local_get(b, 12); w_global_set(b, rt.g_tmp_ptr); w_end(b);
    }
    w_i64_const(b, 0); w_return(b);
}

// Fast shape-predicted object parser: matches compact `"key":` tokens directly
// against a validated canonical shape and allocates a tight OF_RECORD without a
// duplicate key table. Returns 0 on any mismatch so the ordinary parser runs.
fn emit_json_parse_shape(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // params: 0=input, 1=cursor, 2=pos, 3=shape
    // locals i32: 4=len, 5=count, 6=idx, 7=obj, 8=kptr, 9=klen, 10=i, 11=ch, 12=tmp_mark
    // locals i64: 13=val, 14=acc/word, 15=wtmp
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 4);
    w_local_get(b, 3); w_i32_load(b, 0); w_local_set(b, 5);
    // Reject immediately if input is too short to hold `count` fields (each >= 6 bytes: `"k":v}`).
    w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 6); w_i32_mul(b); w_i32_add(b);
    w_local_get(b, 4); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
    // Verify key 0 before allocating to avoid work on hash collisions.
    w_local_get(b, 3); w_i32_load(b, 8); w_local_tee(b, 8); w_i32_load(b, 0); w_local_set(b, 9);
    w_local_get(b, 2); w_local_get(b, 9); w_i32_add(b); w_i32_const(b, 3); w_i32_add(b);
    w_local_get(b, 4); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 9); w_i32_add(b);
    w_i32_load16_u(b, 9); w_i32_const(b, 0x3a22); w_i32_ne(b);
    w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 9); w_i32_const(b, 8); w_i32_le_u(b);
    w_local_get(b, 2); w_i32_const(b, 9); w_i32_add(b); w_local_get(b, 4); w_i32_le_u(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 9);
        w_local_get(b, 8); w_i64_load(b, 8); w_i64_xor(b);
        w_i32_const(b, 8); w_local_get(b, 9); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
        w_i64_extend_i32_u(b); w_i64_shl(b); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
    w_else(b);
        w_local_get(b, 9); w_i32_const(b, 9); w_i32_ge_u(b);
        w_local_get(b, 9); w_i32_const(b, 16); w_i32_le_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 9);
            w_local_get(b, 8); w_i64_load(b, 8); w_i64_ne(b);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 9); w_i32_add(b); w_i64_load(b, 1);
            w_local_get(b, 8); w_local_get(b, 9); w_i32_add(b); w_i64_load(b, 0); w_i64_ne(b); w_i32_or(b);
            w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        w_else(b);
            w_i32_const(b, 0); w_local_set(b, 10);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 10); w_local_get(b, 9); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 10); w_i32_add(b); w_i32_load8_u(b, 9);
                w_local_get(b, 8); w_local_get(b, 10); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_ne(b);
                w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
                big_step(b, 10, 1); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
    w_end(b);

    // Allocate tight OF_RECORD sharing immutable `shape` at +24 (cap == count).
    // When non-escaping `g_tmp_arena_on` is active, bump directly in `rt.tmp_arena`!
    w_i32_const(b, 0); w_local_set(b, 7);
    if rt.tmp_arena > 0 {
        w_global_get(b, rt.g_tmp_arena_on);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, 12);
            w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b);
            w_local_tee(b, 10); w_i32_add(b); w_local_tee(b, 11);
            w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 11); w_global_set(b, rt.g_tmp_ptr);
                w_local_get(b, 12); w_local_tee(b, 7);
                w_global_get(b, rt.g_obj_proto); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_store(b, 0);
                w_local_get(b, 7); w_i64_const(b, 0); w_i64_store(b, 8);
                w_local_get(b, 7); w_i64_const(b, OF_RECORD << 32); w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_or(b); w_i64_store(b, 16);
                w_local_get(b, 7); w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_store(b, 24);
                w_local_get(b, 7); w_i64_const(b, 0); w_i64_store(b, 32);
                w_local_get(b, 7); w_i64_const(b, 0); w_i64_store(b, 40);
                // Fast tmp_arena records overwrite all value slots 0..count-1 before any GC can observe them;
                // only clear remaining slots on fallback before calling fn_json_parse_inner!
            w_end(b);
        w_end(b);
    }
    w_local_get(b, 7); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b);
        w_call(b, rt.fn_alloc); w_local_tee(b, 7); w_global_get(b, rt.g_obj_proto); w_i32_store(b, 4);
        w_local_get(b, 7); w_local_get(b, 5); w_i32_store(b, 16);
        w_local_get(b, 7); w_i32_const(b, OF_RECORD); w_i32_store(b, 20);
        w_local_get(b, 7); w_local_get(b, 3); w_i32_store(b, 24);
    w_end(b);

    w_i32_const(b, 0); w_local_set(b, 6);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 6);
        w_if(b, WT_VOID);
            // Match `"key":` for fields 1..count-1.
            w_local_get(b, 3); w_local_get(b, 6); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
            w_i32_load(b, 8); w_local_tee(b, 8); w_i32_load(b, 0); w_local_set(b, 9);
            w_local_get(b, 2); w_local_get(b, 9); w_i32_add(b); w_i32_const(b, 3); w_i32_add(b);
            w_local_get(b, 4); w_i32_ge_u(b);
            w_if(b, WT_VOID); json_shape_bail(b, rt); w_end(b);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 34); w_i32_ne(b);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 9); w_i32_add(b);
            w_i32_load16_u(b, 9); w_i32_const(b, 0x3a22); w_i32_ne(b); w_i32_or(b);
            w_if(b, WT_VOID); json_shape_bail(b, rt); w_end(b);
            // Fast 8-byte / 16-byte word compare for short keys.
            w_local_get(b, 9); w_i32_const(b, 8); w_i32_le_u(b);
            w_local_get(b, 2); w_i32_const(b, 9); w_i32_add(b); w_local_get(b, 4); w_i32_le_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 9);
                w_local_get(b, 8); w_i64_load(b, 8); w_i64_xor(b);
                w_i32_const(b, 8); w_local_get(b, 9); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
                w_i64_extend_i32_u(b); w_i64_shl(b); w_i64_eqz(b); w_i32_eqz(b);
                w_if(b, WT_VOID); json_shape_bail(b, rt); w_end(b);
            w_else(b);
                w_local_get(b, 9); w_i32_const(b, 9); w_i32_ge_u(b);
                w_local_get(b, 9); w_i32_const(b, 16); w_i32_le_u(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 9);
                    w_local_get(b, 8); w_i64_load(b, 8); w_i64_ne(b);
                    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 9); w_i32_add(b); w_i64_load(b, 1);
                    w_local_get(b, 8); w_local_get(b, 9); w_i32_add(b); w_i64_load(b, 0); w_i64_ne(b); w_i32_or(b);
                    w_if(b, WT_VOID); json_shape_bail(b, rt); w_end(b);
                w_else(b);
                    w_i32_const(b, 0); w_local_set(b, 10);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, 10); w_local_get(b, 9); w_i32_ge_u(b); w_br_if(b, 1);
                        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 10); w_i32_add(b); w_i32_load8_u(b, 9);
                        w_local_get(b, 8); w_local_get(b, 10); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_ne(b);
                        w_if(b, WT_VOID); json_shape_bail(b, rt); w_end(b);
                        big_step(b, 10, 1); w_br(b, 0);
                    w_end(b); w_end(b);
                w_end(b);
            w_end(b);
        w_end(b);
        // Advance past `"key":`.
        w_local_get(b, 2); w_local_get(b, 9); w_i32_add(b); w_i32_const(b, 3); w_i32_add(b); w_local_set(b, 2);
        // Parse value with inline fast paths for string, non-negative integer, true/false/null.
        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 11);
        w_block(b, WT_VOID);
            // 1. String literal `"..."` (inline 0..8-byte clean fast path bypasses fn_json_string!)
            w_local_get(b, 11); w_i32_const(b, 34); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_const(b, 9); w_i32_add(b); w_local_get(b, 4); w_i32_le_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 9); w_local_set(b, 14);
                    json_word_prefix(b, 14, 15, true); w_local_tee(b, 10);
                    w_i32_const(b, 8); w_i32_lt_u(b);
                    w_if(b, WT_I32);
                        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 10); w_i32_add(b);
                        w_i32_load8_u(b, 9); w_i32_const(b, 34); w_i32_eq(b);
                    w_else(b);
                        w_local_get(b, 2); w_i32_const(b, 10); w_i32_add(b); w_local_get(b, 4); w_i32_le_u(b);
                        w_if(b, WT_I32);
                            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b);
                            w_i32_load8_u(b, 17); w_i32_const(b, 34); w_i32_eq(b);
                        w_else(b); w_i32_const(b, 0); w_end(b);
                    w_end(b);
                    w_if(b, WT_VOID);
                        if rt.tmp_arena > 0 {
                            w_global_get(b, rt.g_tmp_arena_on);
                            w_global_get(b, rt.g_tmp_ptr); w_i32_const(b, 16); w_i32_add(b);
                            w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b); w_i32_and(b);
                            w_if(b, WT_I64);
                                w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, 8);
                                w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                                w_local_get(b, 8); w_local_get(b, 10); w_i64_extend_i32_u(b);
                                w_i64_const(b, STR_FLAG_JSON_CLEAN << 32); w_i64_or(b); w_i64_store(b, 0);
                                w_local_get(b, 8); w_local_get(b, 14); w_i64_store(b, 8);
                                w_local_get(b, 8); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
                            w_else(b);
                                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_const(b, 9); w_i32_add(b);
                                w_local_get(b, 10); w_call(b, rt.fn_str_alloc);
                            w_end(b);
                            w_local_set(b, 13);
                        } else {
                            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_const(b, 9); w_i32_add(b);
                            w_local_get(b, 10); w_call(b, rt.fn_str_alloc); w_local_set(b, 13);
                        }
                        w_local_get(b, 2); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 2);
                        w_br(b, 3);
                    w_else(b);
                        // Inline 9..16-byte clean string fast path (avoids fn_json_string on medium strings!).
                        w_local_get(b, 10); w_i32_const(b, 8); w_i32_eq(b);
                        w_local_get(b, 2); w_i32_const(b, 17); w_i32_add(b); w_local_get(b, 4); w_i32_le_u(b); w_i32_and(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 17); w_local_set(b, 15);
                            // Reuse local 13 temporarily as scratch for json_word_prefix.
                            json_word_prefix(b, 15, 13, true); w_local_tee(b, 10);
                            w_i32_const(b, 8); w_i32_lt_u(b);
                            w_if(b, WT_I32);
                                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 10); w_i32_add(b);
                                w_i32_load8_u(b, 17); w_i32_const(b, 34); w_i32_eq(b);
                            w_else(b);
                                w_local_get(b, 2); w_i32_const(b, 18); w_i32_add(b); w_local_get(b, 4); w_i32_le_u(b);
                                w_if(b, WT_I32);
                                    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b);
                                    w_i32_load8_u(b, 25); w_i32_const(b, 34); w_i32_eq(b);
                                w_else(b); w_i32_const(b, 0); w_end(b);
                            w_end(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, 10); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 10);
                                if rt.tmp_arena > 0 {
                                    w_global_get(b, rt.g_tmp_arena_on);
                                    w_global_get(b, rt.g_tmp_ptr); w_i32_const(b, 24); w_i32_add(b);
                                    w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b); w_i32_and(b);
                                    w_if(b, WT_I64);
                                        w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, 8);
                                        w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                                        w_local_get(b, 8); w_local_get(b, 10); w_i64_extend_i32_u(b);
                                        w_i64_const(b, STR_FLAG_JSON_CLEAN << 32); w_i64_or(b); w_i64_store(b, 0);
                                        w_local_get(b, 8); w_local_get(b, 14); w_i64_store(b, 8);
                                        w_local_get(b, 8); w_local_get(b, 15); w_i64_store(b, 16);
                                        w_local_get(b, 8); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
                                    w_else(b);
                                        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_const(b, 9); w_i32_add(b);
                                        w_local_get(b, 10); w_call(b, rt.fn_str_alloc);
                                    w_end(b);
                                    w_local_set(b, 13);
                                } else {
                                    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_const(b, 9); w_i32_add(b);
                                    w_local_get(b, 10); w_call(b, rt.fn_str_alloc); w_local_set(b, 13);
                                }
                                w_local_get(b, 2); w_local_get(b, 10); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 2);
                                w_br(b, 5);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_end(b);
                w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, -1);
                w_call(b, rt.fn_json_string); w_local_set(b, 13);
                w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 2);
                w_br(b, 1);
            w_end(b);
            // 2. Non-negative integer terminated immediately by ',' or '}'.
            w_local_get(b, 11); w_i32_const(b, 48); w_i32_sub(b); w_local_tee(b, 8); w_i32_const(b, 9); w_i32_le_u(b);
            w_if(b, WT_VOID);
                // 1-digit fast path (`0..9` immediately followed by `,` or `}`) — zero loop!
                w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, 4); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 9); w_local_tee(b, 10);
                    w_i32_const(b, ','); w_i32_eq(b); w_local_get(b, 10); w_i32_const(b, '}'); w_i32_eq(b); w_i32_or(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 8); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, 13);
                        big_step(b, 2, 1); w_br(b, 3);
                    w_end(b);
                w_end(b);
                w_local_get(b, 8);
                w_if(b, WT_VOID);
                    w_local_get(b, 8); w_i64_extend_i32_u(b); w_local_set(b, 14);
                    w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 10);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, 10); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
                        w_local_get(b, 10); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 15); w_i32_ge_u(b); w_br_if(b, 1);
                        w_local_get(b, 0); w_local_get(b, 10); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 11);
                        w_i32_const(b, 48); w_i32_sub(b); w_local_tee(b, 8); w_i32_const(b, 9); w_i32_gt_u(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 11); w_i32_const(b, ','); w_i32_eq(b);
                            w_local_get(b, 11); w_i32_const(b, '}'); w_i32_eq(b); w_i32_or(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, 14); w_f64_convert_i64_u(b); w_i64_reinterpret_f64(b); w_local_set(b, 13);
                                w_local_get(b, 10); w_local_set(b, 2);
                                w_br(b, 6);
                            w_end(b);
                            w_br(b, 2);
                        w_end(b);
                        w_local_get(b, 14); w_i64_const(b, 10); w_i64_mul(b);
                        w_local_get(b, 8); w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, 14);
                        big_step(b, 10, 1); w_br(b, 0);
                    w_end(b); w_end(b);
                w_end(b);
            w_end(b);
            // 3. true / false / null
            w_local_get(b, 11); w_i32_const(b, 't'); w_i32_eq(b);
            w_local_get(b, 2); w_i32_const(b, 4); w_i32_add(b); w_local_get(b, 4); w_i32_le_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load(b, 8); w_i32_const(b, 0x65757274); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_i64_const(b, JS_TRUE); w_local_set(b, 13); big_step(b, 2, 4); w_br(b, 2);
                w_end(b);
            w_end(b);
            w_local_get(b, 11); w_i32_const(b, 'f'); w_i32_eq(b);
            w_local_get(b, 2); w_i32_const(b, 5); w_i32_add(b); w_local_get(b, 4); w_i32_le_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load(b, 8); w_i32_const(b, 0x736c6166); w_i32_eq(b);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 12); w_i32_const(b, 'e'); w_i32_eq(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_i64_const(b, JS_FALSE); w_local_set(b, 13); big_step(b, 2, 5); w_br(b, 2);
                w_end(b);
            w_end(b);
            w_local_get(b, 11); w_i32_const(b, 'n'); w_i32_eq(b);
            w_local_get(b, 2); w_i32_const(b, 4); w_i32_add(b); w_local_get(b, 4); w_i32_le_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load(b, 8); w_i32_const(b, 0x6c6c756e); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_i64_const(b, JS_NULL); w_local_set(b, 13); big_step(b, 2, 4); w_br(b, 2);
                w_end(b);
            w_end(b);
            // 4. Compact array of shaped objects `[{"...},...]` or `[]` in tmp_arena via shared helper.
            if rt.fn_json_parse_arr_fast >= 0 {
                w_local_get(b, 11); w_i32_const(b, 91); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2);
                    w_call(b, rt.fn_json_parse_arr_fast); w_local_tee(b, 13);
                    w_i64_const(b, JS_HOLE); w_i64_ne(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 2);
                        w_br(b, 3);
                    w_end(b);
                w_end(b);
            }
            // Generic fallback value parse: clear remaining uninitialized slots before GC-capable parse.
            if rt.tmp_arena > 0 {
                w_local_get(b, 6); w_local_set(b, 10);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 10); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 7); w_local_get(b, 10); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                    w_i64_const(b, 0); w_i64_store(b, RECORD_VALUE_OFFSET);
                    big_step(b, 10, 1); w_br(b, 0);
                w_end(b); w_end(b);
            }
            w_local_get(b, 1); w_local_get(b, 2); w_i32_store(b, 0);
            w_local_get(b, 0); w_local_get(b, 1); w_i32_const(b, 0); w_call(b, rt.fn_json_parse_inner); w_local_set(b, 13);
            w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 2);
        w_end(b);

        w_local_get(b, 7); w_local_get(b, 6); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
        w_local_get(b, 13); w_i64_store(b, RECORD_VALUE_OFFSET);
        big_step(b, 6, 1);
        w_local_get(b, 2); w_local_get(b, 4); w_i32_ge_u(b);
        w_if(b, WT_VOID); json_shape_bail(b, rt); w_end(b);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 11);
        w_local_get(b, 6); w_local_get(b, 5); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 11); w_i32_const(b, ','); w_i32_ne(b);
            w_if(b, WT_VOID); json_shape_bail(b, rt); w_end(b);
            big_step(b, 2, 1); w_br(b, 1);
        w_else(b);
            w_local_get(b, 11); w_i32_const(b, '}'); w_i32_ne(b);
            w_if(b, WT_VOID); json_shape_bail(b, rt); w_end(b);
            big_step(b, 2, 1); w_br(b, 2);
        w_end(b);
    w_end(b); w_end(b);
    w_local_get(b, 7); w_local_get(b, 5); w_i32_store(b, 12);
    w_local_get(b, 1); w_local_get(b, 2); w_i32_store(b, 0);
    w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 12);
    w_local_get(b, 1); w_local_get(b, 7); w_i32_store(b, 20);
    w_local_get(b, 7); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_json_parse_shape, 9, 3, 0, b[..]);
}

// Split out-of-line compact JSON array parser (`[]` or `[{"...},...]`) in tmp_arena so the
// hot scalar `fn_json_parse_val_fast` stays lean with minimal callee-saved register spills!
fn emit_json_parse_arr_fast(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // params: 0=input(i32), 1=cursor(i32), 2=pos(i32)
    // i32 locals: 3=len, 4=tmp, 5=arr_ptr, 6=arr_cnt, 7=shape
    // i64 local: 8=val
    if rt.tmp_arena > 0 && rt.json_shapes != 0 {
        w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 3);
        w_global_get(b, rt.g_tmp_arena_on);
        w_local_get(b, 2); w_i32_const(b, 2); w_i32_add(b); w_local_get(b, 3); w_i32_le_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 9); w_i32_const(b, 93); w_i32_eq(b);
            w_global_get(b, rt.g_tmp_ptr); w_i32_const(b, 48); w_i32_add(b);
            w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, 5);
                w_i32_const(b, 48); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                w_local_get(b, 5); w_global_get(b, rt.g_arr_proto); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b);
                w_i64_const(b, OK_ARR); w_i64_or(b); w_i64_store(b, 0);
                for off in [8, 16, 24, 32, 40] {
                    w_local_get(b, 5); w_i64_const(b, 0); w_i64_store(b, off);
                }
                w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b); w_return(b);
            w_end(b);
            w_local_get(b, 2); w_i32_const(b, 5); w_i32_add(b); w_local_get(b, 3); w_i32_le_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load16_u(b, 9); w_i32_const(b, 0x227b); w_i32_eq(b);
                w_global_get(b, rt.g_tmp_ptr); w_i32_const(b, 368); w_i32_add(b);
                w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, 5);
                    w_i32_const(b, 112); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                    w_local_get(b, 5); w_global_get(b, rt.g_arr_proto); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b);
                    w_i64_const(b, OK_ARR); w_i64_or(b); w_i64_store(b, 0);
                    w_local_get(b, 5); w_i64_const(b, 0); w_i64_store(b, 8);
                    w_local_get(b, 5); w_i64_const(b, 0); w_i64_store(b, 16);
                    w_local_get(b, 5); w_i64_const(b, 8 << 32); w_i64_store(b, 24);
                    w_local_get(b, 5); w_local_get(b, 5); w_i32_const(b, 48); w_i32_add(b); w_i64_extend_i32_u(b); w_i64_store(b, 32);
                    w_local_get(b, 5); w_i64_const(b, 0); w_i64_store(b, 40);
                    for si in 8 { w_local_get(b, 5); w_i64_const(b, 0); w_i64_store(b, 48 + si * 8); }
                    w_i32_const(b, 0); w_local_set(b, 6);
                    w_i32_const(b, rt.json_shapes + JSON_SHAPE_MRU_ELEM); w_i32_load(b, 0); w_local_set(b, 7);
                    big_step(b, 2, 1);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, 7);
                        w_if(b, WT_I64);
                            w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b);
                            w_local_get(b, 7); w_call(b, rt.fn_json_parse_shape);
                        w_else(b); w_i64_const(b, 0); w_end(b);
                        w_local_tee(b, 8); w_i64_eqz(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 6); w_br_if(b, 2);
                            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 10);
                            w_i32_const(b, 31); w_i32_mul(b);
                            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 11); w_i32_add(b);
                            w_i32_const(b, JSON_SHAPE_BUCKETS - 1); w_i32_and(b);
                            w_i32_const(b, 4); w_i32_shl(b); w_i32_const(b, rt.json_shapes); w_i32_add(b);
                            w_i32_load(b, 0); w_local_tee(b, 7); w_i32_eqz(b); w_br_if(b, 2);
                            w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b);
                            w_local_get(b, 7); w_call(b, rt.fn_json_parse_shape); w_local_tee(b, 8);
                            w_i64_eqz(b); w_br_if(b, 2);
                            w_i32_const(b, rt.json_shapes + JSON_SHAPE_MRU_ELEM); w_local_get(b, 7); w_i32_store(b, 0);
                        w_end(b);
                        w_local_get(b, 5); w_local_get(b, 6); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                        w_local_get(b, 8); w_i64_store(b, 48);
                        big_step(b, 6, 1);
                        w_local_get(b, 5); w_local_get(b, 6); w_i32_store(b, 24);
                        w_local_get(b, 1); w_i32_load(b, 0); w_local_tee(b, 2);
                        w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
                        w_i32_const(b, 93); w_i32_eq(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
                            w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b); w_return(b);
                        w_end(b);
                        w_local_get(b, 4); w_i32_const(b, 44); w_i32_eq(b);
                        w_local_get(b, 6); w_i32_const(b, 8); w_i32_lt_u(b); w_i32_and(b);
                        w_local_get(b, 2); w_i32_const(b, 4); w_i32_add(b); w_local_get(b, 3); w_i32_le_u(b); w_i32_and(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load16_u(b, 9); w_i32_const(b, 0x227b); w_i32_eq(b);
                            w_if(b, WT_VOID); big_step(b, 2, 1); w_br(b, 2); w_end(b);
                        w_end(b);
                        w_br(b, 1);
                    w_end(b); w_end(b);
                    w_local_get(b, 5); w_global_set(b, rt.g_tmp_ptr);
                w_end(b);
            w_end(b);
        w_end(b);
    }
    w_i64_const(b, JS_HOLE);
    wm_set_func_body(wm, rt.fn_json_parse_arr_fast, 5, 1, 0, b[..]);
}

// Fast non-throwing compact JSON scalar value parser for scalarized `IR_JSON_FLAT_PARSE`.
// Lean 4-i32 + 3-i64 locals so x64 AOT minimizes callee-saved register spills; tail-calls
// `fn_json_parse_arr_fast` for compact arrays. Returns `JS_HOLE` on bailout.
fn emit_json_parse_val_fast(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // params: 0=input(i32), 1=cursor(i32), 2=pos(i32)
    // i32 locals: 3=len, 4=ch, 5=tmp, 6=i
    // i64 locals: 7=w0, 8=w1, 9=tmp64
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 3);
    w_local_get(b, 2); w_local_get(b, 3); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_HOLE); w_return(b); w_end(b);
    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 4);

    // 1. Clean 0..16-byte string `"..."`
    w_local_get(b, 4); w_i32_const(b, 34); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, 9); w_i32_add(b); w_local_get(b, 3); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 9); w_local_set(b, 7);
            json_word_prefix(b, 7, 8, true); w_local_tee(b, 6);
            w_i32_const(b, 8); w_i32_lt_u(b);
            w_if(b, WT_I32);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 6); w_i32_add(b);
                w_i32_load8_u(b, 9); w_i32_const(b, 34); w_i32_eq(b);
            w_else(b);
                w_local_get(b, 2); w_i32_const(b, 10); w_i32_add(b); w_local_get(b, 3); w_i32_le_u(b);
                w_if(b, WT_I32);
                    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b);
                    w_i32_load8_u(b, 17); w_i32_const(b, 34); w_i32_eq(b);
                w_else(b); w_i32_const(b, 0); w_end(b);
            w_end(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 6); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                if rt.tmp_arena > 0 {
                    w_global_get(b, rt.g_tmp_arena_on);
                    w_global_get(b, rt.g_tmp_ptr); w_i32_const(b, 16); w_i32_add(b);
                    w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, 5);
                        w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                        w_local_get(b, 5); w_local_get(b, 6); w_i64_extend_i32_u(b);
                        w_i64_const(b, STR_FLAG_JSON_CLEAN << 32); w_i64_or(b); w_i64_store(b, 0);
                        w_local_get(b, 5); w_local_get(b, 7); w_i64_store(b, 8);
                        w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
                    w_end(b);
                }
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_const(b, 9); w_i32_add(b);
                w_local_get(b, 6); w_return_call(b, rt.fn_str_alloc);
            w_else(b);
                // 9..16-byte clean string
                w_local_get(b, 6); w_i32_const(b, 8); w_i32_eq(b);
                w_local_get(b, 2); w_i32_const(b, 17); w_i32_add(b); w_local_get(b, 3); w_i32_le_u(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 17); w_local_set(b, 8);
                    json_word_prefix(b, 8, 9, true); w_local_tee(b, 6);
                    w_i32_const(b, 8); w_i32_lt_u(b);
                    w_if(b, WT_I32);
                        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 6); w_i32_add(b);
                        w_i32_load8_u(b, 17); w_i32_const(b, 34); w_i32_eq(b);
                    w_else(b);
                        w_local_get(b, 2); w_i32_const(b, 18); w_i32_add(b); w_local_get(b, 3); w_i32_le_u(b);
                        w_if(b, WT_I32);
                            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b);
                            w_i32_load8_u(b, 25); w_i32_const(b, 34); w_i32_eq(b);
                        w_else(b); w_i32_const(b, 0); w_end(b);
                    w_end(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 6);
                        w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 6); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                        if rt.tmp_arena > 0 {
                            w_global_get(b, rt.g_tmp_arena_on);
                            w_global_get(b, rt.g_tmp_ptr); w_i32_const(b, 24); w_i32_add(b);
                            w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b); w_i32_and(b);
                            w_if(b, WT_VOID);
                                w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, 5);
                                w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                                w_local_get(b, 5); w_local_get(b, 6); w_i64_extend_i32_u(b);
                                w_i64_const(b, STR_FLAG_JSON_CLEAN << 32); w_i64_or(b); w_i64_store(b, 0);
                                w_local_get(b, 5); w_local_get(b, 7); w_i64_store(b, 8);
                                w_local_get(b, 5); w_local_get(b, 8); w_i64_store(b, 16);
                                w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
                            w_end(b);
                        }
                        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_const(b, 9); w_i32_add(b);
                        w_local_get(b, 6); w_return_call(b, rt.fn_str_alloc);
                    w_end(b);
                w_end(b);
            w_end(b);
        w_end(b);
        // Short clean string near end of input (when `pos + 9 > len`, e.g. `{"id":"p1"}`).
        w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 6); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 0); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 5);
            w_i32_const(b, 34); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 5);
                w_local_get(b, 1); w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
                if rt.tmp_arena > 0 {
                    w_global_get(b, rt.g_tmp_arena_on);
                    w_local_get(b, 5); w_i32_const(b, 8); w_i32_le_u(b); w_i32_and(b);
                    w_global_get(b, rt.g_tmp_ptr); w_i32_const(b, 16); w_i32_add(b);
                    w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, 4);
                        w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                        w_local_get(b, 4); w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                        w_local_get(b, 4); w_i32_const(b, 8); w_i32_add(b);
                        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_const(b, 9); w_i32_add(b);
                        w_local_get(b, 5); w_memory_copy(b);
                        w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
                    w_end(b);
                }
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_const(b, 9); w_i32_add(b);
                w_local_get(b, 5); w_return_call(b, rt.fn_str_alloc);
            w_end(b);
            w_local_get(b, 5); w_i32_const(b, 32); w_i32_lt_u(b);
            w_local_get(b, 5); w_i32_const(b, 92); w_i32_eq(b); w_i32_or(b); w_br_if(b, 1);
            big_step(b, 6, 1); w_br(b, 0);
        w_end(b); w_end(b);
        w_i64_const(b, JS_HOLE); w_return(b);
    w_end(b);

    // 2. Non-negative integer immediately terminated by ',' or '}' (1-digit fast path!)
    w_local_get(b, 4); w_i32_const(b, 48); w_i32_sub(b); w_local_tee(b, 5); w_i32_const(b, 9); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, 3); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 9); w_local_tee(b, 6);
            w_i32_const(b, ','); w_i32_eq(b); w_local_get(b, 6); w_i32_const(b, '}'); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
                w_local_get(b, 5); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 5);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_i64_extend_i32_u(b); w_local_set(b, 7);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 6); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 6); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 15); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
                w_i32_const(b, 48); w_i32_sub(b); w_local_tee(b, 5); w_i32_const(b, 9); w_i32_gt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 4); w_i32_const(b, ','); w_i32_eq(b);
                    w_local_get(b, 4); w_i32_const(b, '}'); w_i32_eq(b); w_i32_or(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 1); w_local_get(b, 6); w_i32_store(b, 0);
                        w_local_get(b, 7); w_f64_convert_i64_u(b); w_i64_reinterpret_f64(b); w_return(b);
                    w_end(b);
                    w_br(b, 2);
                w_end(b);
                w_local_get(b, 7); w_i64_const(b, 10); w_i64_mul(b);
                w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, 7);
                big_step(b, 6, 1); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
        w_i64_const(b, JS_HOLE); w_return(b);
    w_end(b);

    // 3. true / false / null
    w_local_get(b, 4); w_i32_const(b, 't'); w_i32_eq(b);
    w_local_get(b, 2); w_i32_const(b, 4); w_i32_add(b); w_local_get(b, 3); w_i32_le_u(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load(b, 8); w_i32_const(b, 0x65757274); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 4); w_i32_add(b); w_i32_store(b, 0);
            w_i64_const(b, JS_TRUE); w_return(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 4); w_i32_const(b, 'f'); w_i32_eq(b);
    w_local_get(b, 2); w_i32_const(b, 5); w_i32_add(b); w_local_get(b, 3); w_i32_le_u(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load(b, 8); w_i32_const(b, 0x736c6166); w_i32_eq(b);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 12); w_i32_const(b, 'e'); w_i32_eq(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 5); w_i32_add(b); w_i32_store(b, 0);
            w_i64_const(b, JS_FALSE); w_return(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 4); w_i32_const(b, 'n'); w_i32_eq(b);
    w_local_get(b, 2); w_i32_const(b, 4); w_i32_add(b); w_local_get(b, 3); w_i32_le_u(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load(b, 8); w_i32_const(b, 0x6c6c756e); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 4); w_i32_add(b); w_i32_store(b, 0);
            w_i64_const(b, JS_NULL); w_return(b);
        w_end(b);
    w_end(b);

    // 4. Tail-call out-of-line compact array parser on '['.
    if rt.fn_json_parse_arr_fast >= 0 {
        w_local_get(b, 4); w_i32_const(b, 91); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2);
            w_return_call(b, rt.fn_json_parse_arr_fast);
        w_end(b);
    }
    w_i64_const(b, JS_HOLE);
    wm_set_func_body(wm, rt.fn_json_parse_val_fast, 4, 3, 0, b[..]);
}

fn emit_rt_json_parse(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    emit_json_string(wm, rt, m);
    emit_json_parse_record(wm, rt);
    if rt.json_shapes != 0 {
        emit_json_save_shape(wm, rt);
        emit_json_parse_shape(wm, rt);
        if rt.fn_json_parse_arr_fast >= 0 {
            emit_json_parse_arr_fast(wm, rt);
        }
        if rt.fn_json_parse_val_fast >= 0 {
            emit_json_parse_val_fast(wm, rt);
        }
    }
    // params: 0=str_ptr, 1=pos_ptr, 2=record. Save record in local 7,
    // reusing 2 for input length.
    w_local_get(b, 2); w_local_set(b, 7);
    // i32: 2=len, 3=pos, 4=c, 5=object or start, 6=key template or digit start,
    // 7=reviver record or decimal scale. i64: 8=res, 9=key, 10=val,
    // reused as numerator, divisor and quotient bits. f64: 11=number.
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 2);
    w_local_get(b, 1); w_i32_load(b, 0); w_local_tee(b, 5); w_local_set(b, 3);
    // Direct entry shape probe on compact root `{"...` objects (bypasses json_skip_space & tag dispatch, zero cross-shape thrashing!).
    if rt.json_shapes != 0 {
        w_local_get(b, 5); w_i32_eqz(b);
        w_local_get(b, 7); w_i32_eqz(b); w_i32_and(b);
        w_local_get(b, 2); w_i32_const(b, 6); w_i32_ge_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_load16_u(b, 8); w_i32_const(b, 0x227b); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_i32_load8_u(b, 10); w_i32_const(b, 31); w_i32_mul(b);
                w_local_get(b, 0); w_i32_load8_u(b, 11); w_i32_add(b);
                w_i32_const(b, JSON_SHAPE_BUCKETS - 1); w_i32_and(b);
                w_i32_const(b, 4); w_i32_shl(b); w_i32_const(b, rt.json_shapes); w_i32_add(b); w_local_set(b, 6);
                for way in 2 {
                    w_local_get(b, 6); w_i32_load(b, way * 4); w_local_tee(b, 4);
                    w_if(b, WT_VOID);
                        w_local_get(b, 0); w_local_get(b, 1); w_i32_const(b, 1); w_local_get(b, 4);
                        w_call(b, rt.fn_json_parse_shape); w_local_tee(b, 8);
                        w_i64_eqz(b); w_i32_eqz(b);
                        w_if(b, WT_VOID);
                            if way == 1 {
                                w_local_get(b, 6); w_local_get(b, 6); w_i32_load(b, 0); w_i32_store(b, 4);
                                w_local_get(b, 6); w_local_get(b, 4); w_i32_store(b, 0);
                            }
                            w_local_get(b, 8); w_return(b);
                        w_end(b);
                    w_end(b);
                }
            w_end(b);
        w_end(b);
    }
    json_skip_space(b);

    w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Unexpected end of JSON input");
        w_call(b, rt.fn_throw_err);
    w_end(b);
    // json_skip_space already left the first non-space byte in local 4.

    w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 16);
    w_local_get(b, 4); w_i32_const(b, 34); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 3); w_i32_const(b, -1); w_call(b, rt.fn_json_string); w_return(b);
    w_end(b);

    // Array [...]
    w_local_get(b, 4); w_i32_const(b, 91); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
        // A size hint is useful only after two nonempty root arrays needed
        // the same capacity. Never retain the input, keys or values.
        let prior = wm_add_global_i32(wm, true, 0);
        let hint = wm_add_global_i32(wm, true, 0);
        w_i32_const(b, 4); w_local_set(b, 6);
        w_local_get(b, 5); w_i32_eqz(b);
        w_if(b, WT_VOID);
            // At least two bytes per element. A malformed array cannot
            // keep using an old hint indefinitely.
            w_global_get(b, hint); w_local_get(b, 2); w_i32_le_u(b);
            w_if(b, WT_VOID); w_global_get(b, hint); w_local_set(b, 6); w_end(b);
            w_i32_const(b, 0); w_global_set(b, hint);
        w_end(b);
        w_i64_const(b, 0); w_local_set(b, 8);
        if rt.tmp_arena > 0 {
            w_global_get(b, rt.g_tmp_arena_on);
            w_local_get(b, 6); w_i32_const(b, 16); w_i32_le_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_i32_const(b, 4); w_i32_lt_u(b);
                w_if(b, WT_VOID); w_i32_const(b, 4); w_local_set(b, 6); w_end(b);
                w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, 4);
                w_local_get(b, 6); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, 48); w_i32_add(b); w_i32_add(b);
                w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 4); w_local_get(b, 6); w_i32_const(b, 3); w_i32_shl(b);
                    w_i32_const(b, 48); w_i32_add(b); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                    w_local_get(b, 4); w_global_get(b, rt.g_arr_proto); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b);
                    w_i64_const(b, OK_ARR); w_i64_or(b); w_i64_store(b, 0);
                    w_local_get(b, 4); w_i64_const(b, 0); w_i64_store(b, 8);
                    w_local_get(b, 4); w_i64_const(b, 0); w_i64_store(b, 16);
                    w_local_get(b, 4); w_local_get(b, 6); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_store(b, 24);
                    w_local_get(b, 4); w_local_get(b, 4); w_i32_const(b, 48); w_i32_add(b); w_i64_extend_i32_u(b); w_i64_store(b, 32);
                    w_local_get(b, 4); w_i64_const(b, 0); w_i64_store(b, 40);
                    w_loop(b, WT_VOID);
                        w_local_get(b, 6); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 6);
                        w_i32_const(b, 3); w_i32_shl(b); w_local_get(b, 4); w_i32_add(b);
                        w_i64_const(b, 0); w_i64_store(b, 48);
                        w_local_get(b, 6); w_br_if(b, 0);
                    w_end(b);
                    w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b); w_local_set(b, 8);
                w_end(b);
            w_end(b);
        }
        w_local_get(b, 8); w_i64_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_call(b, rt.fn_new_arr); w_local_set(b, 8);
        w_end(b);
        // Skip ws
        json_skip_space(b);
        w_local_get(b, 4); w_i32_const(b, ']'); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
            w_local_get(b, 8); w_return(b);
        w_end(b);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_i64_const(b, 0); w_local_set(b, 10);
            if rt.json_shapes != 0 {
                // Direct object-element shape fast path: skips recursive fn_json_parse_inner on compact `{...}` elements.
                w_local_get(b, 7); w_i32_eqz(b);
                w_local_get(b, 3); w_i32_const(b, 4); w_i32_add(b); w_local_get(b, 2); w_i32_le_u(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load16_u(b, 8); w_i32_const(b, 0x227b); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 1); w_i32_load(b, 12); w_local_tee(b, 6); w_i32_eqz(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 10);
                            w_i32_const(b, 31); w_i32_mul(b);
                            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 11); w_i32_add(b);
                            w_i32_const(b, JSON_SHAPE_BUCKETS - 1); w_i32_and(b);
                            w_i32_const(b, 4); w_i32_shl(b); w_i32_const(b, rt.json_shapes); w_i32_add(b);
                            w_i32_load(b, 0); w_local_set(b, 6);
                        w_end(b);
                        w_local_get(b, 6);
                        w_if(b, WT_VOID);
                            w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b);
                            w_local_get(b, 6); w_call(b, rt.fn_json_parse_shape); w_local_set(b, 10);
                        w_end(b);
                    w_end(b);
                w_end(b);
            }
            w_local_get(b, 10); w_i64_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
                json_parse_value(b, rt, 0, 1, 7); w_local_set(b, 10);
            w_end(b);
            // The new array is private and dense until the parse completes.
            // Append into its backing store, leaving growth to ArraySet.
            w_local_get(b, 8); w_i32_wrap_i64(b); w_local_tee(b, 6);
            w_i32_load(b, 24); w_local_tee(b, 4);
            w_local_get(b, 6); w_i32_load(b, 28); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_i32_load(b, 32);
                w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                w_local_get(b, 10); w_i64_store(b, 0);
                w_local_get(b, 6); w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 24);
            w_else(b);
                w_local_get(b, 6); w_local_get(b, 4); w_local_get(b, 10); w_call(b, rt.fn_arr_set);
            w_end(b);
            json_save_child(b, rt, true);
            json_separator(b, wm, rt, m, ']');
        w_end(b); w_end(b);
        w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
        w_local_get(b, 5); w_i32_eqz(b);
        w_if(b, WT_VOID);
            // Match normal geometric growth, cap speculation at 8 KiB.
            w_local_get(b, 8); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_tee(b, 6);
            w_i32_const(b, 1024); w_i32_gt_u(b);
            w_if(b, WT_I32); w_i32_const(b, 1024);
            w_else(b);
                w_i32_const(b, 1); w_i32_const(b, 32); w_local_get(b, 6); w_i32_const(b, 1);
                w_i32_sub(b); w_i32_clz(b); w_i32_sub(b); w_i32_shl(b);
            w_end(b);
            w_local_tee(b, 6); w_global_get(b, prior); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 6); w_global_set(b, hint); w_end(b);
            w_local_get(b, 6); w_global_set(b, prior);
        w_end(b);
        w_local_get(b, 8); w_return(b);
    w_end(b);

    // Object {...}
    w_local_get(b, 4); w_i32_const(b, 123); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
        json_skip_space(b);
        w_local_get(b, 4); w_i32_const(b, '}'); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
            if rt.tmp_arena > 0 {
                w_global_get(b, rt.g_tmp_arena_on);
                w_if(b, WT_VOID);
                    w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, 4);
                    w_i32_const(b, 48); w_i32_add(b);
                    w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 4); w_i32_const(b, 48); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                        w_local_get(b, 4); w_global_get(b, rt.g_obj_proto); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_store(b, 0);
                        for off in [8, 16, 24, 32, 40] {
                            w_local_get(b, 4); w_i64_const(b, 0); w_i64_store(b, off);
                        }
                        w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_return(b);
                    w_end(b);
                w_end(b);
            }
            w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_return(b);
        w_end(b);
        // Probe the 4-way canonical JSON shape cache on compact objects.
        if rt.json_shapes != 0 {
            w_local_get(b, 7); w_i32_eqz(b);
            w_local_get(b, 4); w_i32_const(b, 34); w_i32_eq(b); w_i32_and(b);
            w_local_get(b, 3); w_i32_const(b, 3); w_i32_add(b); w_local_get(b, 2); w_i32_le_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 9);
                w_i32_const(b, 31); w_i32_mul(b);
                w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 10); w_i32_add(b);
                w_i32_const(b, JSON_SHAPE_BUCKETS - 1); w_i32_and(b);
                w_i32_const(b, 4); w_i32_shl(b); w_i32_const(b, rt.json_shapes); w_i32_add(b); w_local_set(b, 6);
                for way in 4 {
                    w_local_get(b, 6); w_i32_load(b, way * 4); w_local_tee(b, 5);
                    w_if(b, WT_VOID);
                        w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 3); w_local_get(b, 5);
                        w_call(b, rt.fn_json_parse_shape); w_local_tee(b, 8);
                        w_i64_eqz(b); w_i32_eqz(b);
                        w_if(b, WT_VOID);
                            // Adjacent transposition keeps dominant shapes pinned in way 0.
                            if way >= 1 {
                                let prev_off = (way - 1) * 4;
                                w_local_get(b, 6); w_local_get(b, 6); w_i32_load(b, prev_off); w_i32_store(b, way * 4);
                                w_local_get(b, 6); w_local_get(b, 5); w_i32_store(b, prev_off);
                            }
                            w_local_get(b, 8); w_return(b);
                        w_end(b);
                    w_end(b);
                }
            w_end(b);
        }
        // A small object owns one allocation containing its header,
        // values and key snapshot. The last completed object at cursor
        // +20 predicts capacity and supplies a prefix of unique keys.
        // Only key strings are shared. Revivers run after the tree is
        // complete, so nested parses cannot mutate the prefix.
        w_i32_const(b, 4); w_local_set(b, 4);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_local_get(b, 1); w_i32_load(b, 20); w_local_tee(b, 6);
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_i32_load(b, 12); w_local_tee(b, 5); w_i32_const(b, 4); w_i32_gt_u(b);
            w_if(b, WT_VOID); w_i32_const(b, 8); w_local_set(b, 4); w_end(b);
            w_local_get(b, 6); w_i32_load(b, 24); w_local_set(b, 6);
        w_end(b);
        // A dictionary often follows another one. Start with an indexed
        // table of that size instead of growing into it.
        w_local_get(b, 5); w_i32_const(b, 8); w_i32_sub(b); w_i32_const(b, JSON_TABLE_MAX - 8); w_i32_lt_u(b);
        w_local_get(b, 6); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_i32_const(b, 32); w_local_get(b, 5); w_i32_clz(b); w_i32_sub(b); w_i32_shl(b); w_local_set(b, 4);
            w_local_get(b, 4); w_i32_const(b, PROP_ENTRY_SIZE + 8); w_i32_mul(b); w_call(b, rt.fn_alloc); w_local_set(b, 6);
            w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 5);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_store(b, 8);
            w_local_get(b, 5); w_local_get(b, 4); w_i32_store(b, 16);
            w_i32_const(b, 0); w_local_set(b, 6);
        w_else(b);
        w_local_get(b, 4); w_i32_const(b, 4); w_i32_shl(b); w_i32_const(b, RECORD_VALUE_OFFSET + 8); w_i32_add(b);
        w_call(b, rt.fn_alloc); w_local_tee(b, 5); w_global_get(b, rt.g_obj_proto); w_i32_store(b, 4);
        w_local_get(b, 5); w_local_get(b, 4); w_i32_store(b, 16);
        w_local_get(b, 5); w_i32_const(b, OF_RECORD); w_i32_store(b, 20);
        w_local_get(b, 5); w_local_get(b, 5); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b);
        w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i32_store(b, 24);
        w_end(b);
        w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_local_set(b, 8);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            // Keys must be strings. Only values need reviver source records.
            json_skip_space(b);
            w_local_get(b, 4); w_i32_const(b, 34); w_i32_ne(b);
            w_if(b, WT_VOID); json_syntax_error(b, wm, rt, m); w_end(b);
            w_i32_const(b, 0); w_local_set(b, 4);
            w_local_get(b, 6);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_i32_load(b, 12); w_local_set(b, 4);
                w_local_get(b, 4); w_local_get(b, 6); w_i32_load(b, 0); w_i32_lt_u(b);
                w_if(b, WT_I32);
                    w_local_get(b, 6); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i32_load(b, 8);
                w_else(b); w_i32_const(b, 0); w_end(b); w_local_set(b, 4);
            w_end(b);
            w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 3); w_local_get(b, 4);
            w_call(b, rt.fn_json_string); w_local_tee(b, 9); w_i32_wrap_i64(b); w_local_get(b, 4); w_i32_ne(b);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 6); w_end(b);
            w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 3);
            json_skip_space(b);
            w_local_get(b, 4); w_i32_const(b, ':'); w_i32_ne(b);
            w_if(b, WT_VOID); w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Expected ':' in JSON object"); w_call(b, rt.fn_throw_err); w_end(b);
            w_local_get(b, 1); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
            json_parse_value(b, rt, 0, 1, 7); w_local_set(b, 10);
            json_save_child(b, rt, false);
            // The first key and a matching prefix are unique. On a
            // mismatch, replace duplicate values at their original slot.
            w_block(b, WT_VOID);
                w_block(b, WT_VOID);
                    w_local_get(b, 5); w_i32_load(b, 24); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, 5); w_i32_load(b, 12); w_local_tee(b, 4); w_i32_eqz(b);
                    w_local_get(b, 6); w_i32_or(b); w_i32_eqz(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 5); w_local_get(b, 9); w_call(b, rt.fn_record_slot); w_local_tee(b, 3);
                        w_if(b, WT_VOID); w_local_get(b, 3); w_local_get(b, 10); w_i64_store(b, 0); w_br(b, 3); w_end(b);
                    w_end(b);
                    w_local_get(b, 4); w_local_get(b, 5); w_i32_load(b, 16); w_i32_ge_u(b);
                    w_if(b, WT_VOID);
                        // This key is known absent. Reserve its slot while
                        // expanding and avoid searching the new table again.
                        // Dictionaries in one text are often of similar size,
                        // so make room for as many keys as the last one had.
                        w_local_get(b, 5);
                        w_i32_const(b, MEM_JSON_TABLE); w_i32_load(b, 0); w_local_get(b, 4); w_i32_sub(b); w_local_tee(b, 3);
                        w_i32_const(b, 1); w_local_get(b, 3); w_i32_const(b, 0); w_i32_gt_s(b); w_select(b);
                        w_call(b, rt.fn_expand_record);
                        w_local_get(b, 5); w_local_get(b, 9); w_local_get(b, 10); w_i32_const(b, PDF_DEFAULT);
                        w_call(b, rt.fn_prop_append); w_br(b, 2);
                    w_end(b);
                    w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_local_set(b, 3);
                    w_local_get(b, 5); w_i32_load(b, 24); w_local_get(b, 3); w_i32_add(b); w_local_get(b, 9); w_i64_store(b, 8);
                    w_local_get(b, 5); w_local_get(b, 3); w_i32_add(b); w_local_get(b, 10); w_i64_store(b, RECORD_VALUE_OFFSET);
                    w_local_get(b, 5); w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 12);
                    w_br(b, 1);
                w_end(b);
                // No other code has seen this table. An indexed one takes a
                // key with a single search.
                w_block(b, WT_VOID);
                    w_local_get(b, 5); w_i32_load(b, 16); w_local_tee(b, 4); w_i32_const(b, PROP_INDEX_MIN); w_i32_lt_u(b); w_br_if(b, 0);
                    w_local_get(b, 5); w_i32_load(b, 12); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 0);
                    w_local_get(b, 5); w_local_get(b, 9); w_call(b, rt.fn_prop_bucket); w_local_tee(b, 4); w_i32_load(b, 0); w_local_tee(b, 3); w_i32_eqz(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 4);
                        w_local_get(b, 5); w_i32_load(b, 8); w_local_get(b, 5); w_i32_load(b, 12); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b);
                        w_local_tee(b, 3); w_i32_store(b, 0);
                        w_local_get(b, 3); w_local_get(b, 9); w_i64_store(b, 0);
                        w_local_get(b, 3); w_i64_const(b, PDF_DEFAULT); w_i64_store(b, PROP_FLAGS);
                        w_local_get(b, 5); w_local_get(b, 5); w_i32_load(b, 12); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 12);
                    w_end(b);
                    w_local_get(b, 3); w_local_get(b, 10); w_i64_store(b, 8); w_br(b, 1);
                w_end(b);
                w_local_get(b, 5); w_local_get(b, 9); w_local_get(b, 10); w_i32_const(b, PDF_DEFAULT);
                w_call(b, rt.fn_prop_def_raw);
            w_end(b);
            json_separator(b, wm, rt, m, '}');
        w_end(b); w_end(b);
        w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
        w_local_get(b, 5); w_i32_load(b, 24); w_local_tee(b, 6);
        w_if(b, WT_VOID); w_local_get(b, 6); w_local_get(b, 5); w_i32_load(b, 12); w_i32_store(b, 0);
        w_else(b);
            w_i32_const(b, MEM_JSON_TABLE);
            w_local_get(b, 5); w_i32_load(b, 12); w_local_tee(b, 4); w_i32_const(b, JSON_TABLE_MAX);
            w_local_get(b, 4); w_i32_const(b, JSON_TABLE_MAX); w_i32_lt_u(b); w_select(b); w_i32_store(b, 0);
        w_end(b);
        if rt.json_shapes != 0 {
            w_local_get(b, 7); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 5); w_call(b, rt.fn_json_save_shape); w_end(b);
        }
        w_local_get(b, 1); w_local_get(b, 5); w_i32_store(b, 20);
        w_local_get(b, 8); w_return(b);
    w_end(b);

    json_keyword(b, wm, rt, m, "true", JS_TRUE);
    json_keyword(b, wm, rt, m, "false", JS_FALSE);
    json_keyword(b, wm, rt, m, "null", JS_NULL);

    w_local_get(b, 3); w_local_set(b, 5);
    // Keep the delimiter already read by the digit loop in local 4.
    // At EOF the last digit cannot match a decimal point or exponent.
    w_local_get(b, 4); w_i32_const(b, '-'); w_i32_eq(b);
    w_if(b, WT_VOID); json_advance(b); json_peek(b); w_local_set(b, 4); w_end(b);
    w_local_get(b, 4); w_i32_const(b, '0'); w_i32_eq(b);
    w_if(b, WT_VOID); json_advance(b); json_peek(b); w_local_set(b, 4);
    w_else(b); json_digits(b, wm, rt, m, true); w_end(b);
    w_local_get(b, 4); w_i32_const(b, '.'); w_i32_eq(b);
    // Local 7 is no longer needed for child records. Use it for scale.
    w_i32_const(b, 0); w_local_set(b, 7);
    w_if(b, WT_VOID);
        json_advance(b); json_digits(b, wm, rt, m, true);
        w_local_get(b, 3); w_local_get(b, 6); w_i32_sub(b); w_local_set(b, 7);
    w_end(b);
    w_local_get(b, 4); w_i32_const(b, 32); w_i32_or(b); w_i32_const(b, 101); w_i32_eq(b);
    w_if(b, WT_VOID);
        json_advance(b); json_peek(b); w_local_tee(b, 4); w_i32_const(b, 43); w_i32_eq(b);
        w_local_get(b, 4); w_i32_const(b, 45); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); json_advance(b); w_end(b);
        json_digits(b, wm, rt, m, false);
    w_else(b);
        json_short_number(b);
    w_end(b);
    w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
    w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 5); w_i32_add(b);
    w_local_get(b, 3); w_local_get(b, 5); w_i32_sub(b);
    w_call(b, rt.fn_str_alloc);
    w_i32_wrap_i64(b); w_call(b, rt.fn_str_to_num); w_call(b, rt.fn_box_f64);
    wm_set_func_body(wm, rt.fn_json_parse_inner, 5, 3, 1, b[..]);
}

// ---------------------------------------------------------------------------
// Promise & Microtask Queue
// ---------------------------------------------------------------------------

// (promise, job): run the job once the promise is settled. Most promises
// have one reaction at most, which stays at 40. Only further ones make a list.
fn emit_promise_react(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_load(b, 24);
    w_if(b, WT_I32); w_global_get(b, rt.g_microtasks);
    w_else(b);
        w_local_get(b, 0); w_i64_load(b, 40); w_i64_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_local_get(b, 1); w_i64_store(b, 40); w_return(b); w_end(b);
        w_local_get(b, 0); w_i32_load(b, 28); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_i32_const(b, 2); w_call(b, rt.fn_new_arr); w_i32_wrap_i64(b); w_i32_store(b, 28); w_end(b);
        w_local_get(b, 0); w_i32_load(b, 28);
    w_end(b);
    w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
    w_local_get(b, 1); w_call(b, rt.fn_arr_push); w_drop(b);
    wm_set_func_body(wm, rt.fn_promise_react, 0, 0, 0, b[..]);
}

fn w_schedule_reactions(b: u8[>..]&, rt: const RtPlan&, ptr: i64, handlers: i64, count: i64, idx: i64) {
    // Move all pending reactions onto the FIFO exactly once.
    w_local_get(b, ptr); w_i64_load(b, 40); w_i64_eqz(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_microtasks); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
        w_local_get(b, ptr); w_i64_load(b, 40); w_call(b, rt.fn_arr_push); w_drop(b);
        w_local_get(b, ptr); w_i64_const(b, 0); w_i64_store(b, 40);
    w_end(b);
    w_block(b, WT_VOID);
    w_local_get(b, ptr); w_i32_load(b, 28); w_local_tee(b, handlers); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, handlers); w_i32_load(b, 24); w_local_set(b, count);
    w_i32_const(b, 0); w_local_set(b, idx);
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
        w_local_get(b, idx); w_local_get(b, count); w_i32_ge_u(b); w_br_if(b, 1);
        w_global_get(b, rt.g_microtasks); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
        w_local_get(b, handlers); w_i32_load(b, 32); w_local_get(b, idx); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
        w_call(b, rt.fn_arr_push); w_drop(b);
        w_local_get(b, idx); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, idx);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, handlers); w_i32_const(b, 0); w_i32_store(b, 24);
    w_end(b);
}

fn emit_rt_promises(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_promise_react(wm, rt);
    // rt_promise_new() -> i64 (TAG_OBJ kind=OK_PROMISE, state=0 pending)
    {
        var b: u8[>..] = [];
        // local i32: 0=ptr; local i64: 1=obj
        w_global_get(b, rt.g_promise_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 1);
        w_i32_wrap_i64(b); w_local_set(b, 0);
        w_local_get(b, 0); w_i32_const(b, OK_PROMISE); w_i32_store(b, 0);
        w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 24);
        w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 28);
        w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_store(b, 32);
        w_local_get(b, 1);
        wm_set_func_body(wm, rt.fn_promise_new, 1, 1, 0, b[..]);
    }
    // Resolve a fresh promise with a value. Reading then is synchronous,
    // invoking it runs in a later PromiseResolveThenableJob.
    {
        var b: u8[>..] = [];
        // 0=promise, 1=value, 2=ptr, 3..5=scratch, 6=sp, 7=then
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 2);
        w_global_get(b, rt.g_arg_sp); w_local_set(b, 6);
        w_block(b, WT_VOID); w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            w_local_get(b, 0); w_local_get(b, 1); w_i64_eq(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Promise cannot resolve to itself"); w_end(b);
            w_is_objlike_local(b, 1);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "then"); w_call(b, rt.fn_prop_get); w_local_set(b, 7);
                w_has_tag_local(b, 7, TAG_FN);
                w_if(b, WT_VOID);
                    w_global_get(b, rt.g_microtasks); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
                    w_i32_const(b, 3); w_call(b, rt.fn_new_arr);
                    w_local_get(b, 0); w_call(b, rt.fn_arr_push);
                    w_local_get(b, 1); w_call(b, rt.fn_arr_push);
                    w_local_get(b, 7); w_call(b, rt.fn_arr_push);
                    w_call(b, rt.fn_arr_push); w_drop(b);
                    w_local_get(b, 0); w_return(b);
                w_end(b);
            w_end(b);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_store(b, 24);
            w_local_get(b, 2); w_local_get(b, 1); w_i64_store(b, 32);
        w_end(b); w_br(b, 1); w_end(b);
            w_local_set(b, 7); w_local_get(b, 6); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 2); w_i32_const(b, 2); w_i32_store(b, 24);
            w_local_get(b, 2); w_local_get(b, 7); w_i64_store(b, 32);
        w_end(b);
        w_schedule_reactions(b, rt, 2, 3, 4, 5);
        w_local_get(b, 0);
        wm_set_func_body(wm, rt.fn_promise_fulfill, 5, 1, 0, b[..]);
    }
    // rt_promise_resolve_val(val: i64) -> i64 (settled fulfilled promise, or pass-through if already Promise)
    {
        var b: u8[>..] = [];
        // param 0: val; local i32: 1=ptr; local i64: 2=p
        w_is_objlike_local(b, 0);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PROMISE); w_i32_eq(b);
            w_if(b, WT_VOID);
                if rt.g_intrinsic_dirty >= 0 {
                    // Nothing can come between a plain promise and Promise.prototype.constructor.
                    w_global_get(b, rt.g_intrinsic_dirty); w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 12); w_i32_or(b); w_i32_eqz(b);
                    w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 4); w_global_get(b, rt.g_promise_proto); w_i32_eq(b); w_i32_and(b);
                    w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
                }
                w_local_get(b, 0); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR); w_call(b, rt.fn_prop_get);
                w_global_get(b, rt.g_promise_ctor); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_i64_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
            w_end(b);
        w_end(b);
        w_call(b, rt.fn_promise_new); w_local_get(b, 0); w_call(b, rt.fn_promise_fulfill);
        wm_set_func_body(wm, rt.fn_promise_resolve_val, 0, 0, 0, b[..]);
    }
    // rt_promise_reject_val(err: i64) -> i64 (settled rejected promise)
    {
        var b: u8[>..] = [];
        // param 0: err; local i32: 1=ptr; local i64: 2=p
        w_call(b, rt.fn_promise_new); w_local_tee(b, 2);
        w_i32_wrap_i64(b); w_local_set(b, 1);
        w_local_get(b, 1); w_i32_const(b, 2); w_i32_store(b, 24);
        w_local_get(b, 1); w_local_get(b, 0); w_i64_store(b, 32);
        w_local_get(b, 2);
        wm_set_func_body(wm, rt.fn_promise_reject_val, 1, 1, 0, b[..]);
    }
    // PerformPromiseThen. A zero capability selects the intrinsic Promise
    // path. For a subclass, the job retains the constructor's resolving
    // functions even if its result has no internal Promise slots.
    {
        var b: u8[>..] = [];
        // 0=promise, 1=fulfill handler, 2=reject handler, 3=capability,
        // 4=entries of the job, 5=result, 6=job
        w_local_get(b, 3); w_if(b, WT_I64); w_local_get(b, 3); w_i64_load(b, 16);
        w_else(b); w_call(b, rt.fn_promise_new); w_end(b); w_local_set(b, 5);
        w_i32_const(b, 5); w_call(b, rt.fn_new_arr); w_local_tee(b, 6); w_i32_wrap_i64(b); w_local_tee(b, 4); w_i32_const(b, 5); w_i32_store(b, 24);
        w_local_get(b, 4); w_i32_load(b, 32); w_local_set(b, 4);
        for k in 3 { w_local_get(b, 4); w_local_get(b, k); w_i64_store(b, k * 8); }
        w_local_get(b, 4); w_local_get(b, 5); w_i64_store(b, 24);
        w_local_get(b, 4); w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_store(b, 32);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_get(b, 6); w_call(b, rt.fn_promise_react);
        w_local_get(b, 5);
        wm_set_func_body(wm, rt.fn_promise_then, 1, 2, 0, b[..]);
    }
    // rt_promise_drain() -> void: drains all queued promise microtasks until empty!
    {
        var b: u8[>..] = [];
        // locals i32: 0=qptr, 1=head, 2=rptr, 3=pp, 4=st, 5=np, 6=sp, 7=data/hp, 8=length, 9=slot
        // local i32: 10=bytes. locals i64: 11=prom, 12=on_f, 13=on_r, 14=next_p, 15=val, 16=cb
        w_global_get(b, rt.g_microtasks); w_local_tee(b, 0); w_i32_eqz(b);
        w_if(b, WT_VOID); w_return(b); w_end(b);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            // Only collect between jobs. Avoid a final sweep on process exit
            // unless the test host explicitly requested one.
            w_global_get(b, rt.g_gc_requested);
            w_gc_due(b, rt);
            w_local_get(b, 0); w_i32_load(b, 20); w_local_get(b, 0); w_i32_load(b, 24); w_i32_lt_u(b);
            w_i32_and(b); w_i32_or(b);
            w_if(b, WT_VOID); w_call(b, rt.fn_gc_collect); w_end(b);
            // A self-replenishing Promise queue must not starve timed
            // waiters. Deliver only after the previous JS job returned.
            w_global_get(b, rt.g_wait_head); w_i32_eqz(b); w_global_get(b, rt.g_trace_depth); w_i32_or(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_i32_const(b, BI_ATOMIC_TICK); w_i64_const(b, JS_UNDEF);
                w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call_builtin); w_drop(b);
            w_end(b);
            // Publish the next head before calling JS. A nested drain can
            // consume more jobs, so read the head again on each iteration.
            w_local_get(b, 0); w_i32_load(b, 20); w_local_tee(b, 1);
            w_local_get(b, 0); w_i32_load(b, 24); w_local_tee(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 0); w_i32_load(b, 32); w_local_tee(b, 7);
            w_local_get(b, 1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_tee(b, 9);
            w_i32_load(b, 0); w_local_set(b, 2);
            w_local_get(b, 9); w_i64_const(b, JS_UNDEF); w_i64_store(b, 0);
            w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 1);
            // A self-replenishing queue may never empty. After consuming
            // half its capacity, move the pending jobs into the free prefix.
            // The GC scans the whole buffer, so clear the old copies too.
            w_i32_const(b, 1); w_i32_shl(b); w_local_get(b, 0); w_i32_load(b, 28); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 8); w_local_get(b, 1); w_i32_sub(b); w_local_tee(b, 8); w_i32_store(b, 24);
                w_local_get(b, 7); w_local_get(b, 9); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 9);
                w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_local_tee(b, 10); w_memory_copy(b);
                w_local_get(b, 9); w_i32_const(b, 0); w_local_get(b, 10); w_memory_fill(b);
                w_i32_const(b, 0); w_local_set(b, 1);
            w_end(b);
            w_local_get(b, 0); w_local_get(b, 1); w_i32_store(b, 20);

            w_local_get(b, 2); w_i32_load(b, 32); w_i64_load(b, 0); w_local_set(b, 11);
            w_local_get(b, 2); w_i32_load(b, 32); w_i64_load(b, 8); w_local_set(b, 12);
            // Internal await reaction [promise, async generator].
            w_local_get(b, 2); w_i32_load(b, 24); w_i32_const(b, 2); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 6); w_local_get(b, 11); w_i64_store(b, 0);
                w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_i32_const(b, BI_ASYNC_GEN_RESUME); w_local_get(b, 12); w_local_get(b, 6); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call_builtin); w_drop(b);
                w_local_get(b, 6); w_global_set(b, rt.g_arg_sp); w_br(b, 1);
            w_end(b);
            w_local_get(b, 2); w_i32_load(b, 32); w_i64_load(b, 16); w_local_set(b, 13);
            // Thenable job [target, receiver, then]. The record holds
            // both arguments needed to create fresh resolving functions.
            w_local_get(b, 2); w_i32_load(b, 24); w_i32_const(b, 3); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_i32_const(b, BI_PROMISE_THENABLE); w_local_get(b, 11);
                w_local_get(b, 2); w_i32_load(b, 32); w_i32_const(b, 8); w_i32_add(b);
                w_i32_const(b, 2); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin); w_drop(b); w_br(b, 1);
            w_end(b);
            w_local_get(b, 2); w_i32_load(b, 32); w_i64_load(b, 24); w_local_set(b, 14);
            w_local_get(b, 11); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 24); w_local_set(b, 4);
            w_local_get(b, 3); w_i64_load(b, 32); w_local_set(b, 15);
            w_local_get(b, 14); w_i32_wrap_i64(b); w_local_set(b, 5);

            w_local_get(b, 4); w_i32_const(b, 1); w_i32_eq(b);
            w_if(b, WT_I64); w_local_get(b, 12); w_else(b); w_local_get(b, 13); w_end(b);
            w_local_set(b, 16);

            w_has_tag_local(b, 16, TAG_FN);
            w_if(b, WT_VOID);
                // Only a throw from the handler becomes a rejection.
                w_block(b, WT_VOID);
                    w_block(b, WT_I64);
                    w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 6);
                        w_local_get(b, 15); w_i64_store(b, 0);
                        w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                        w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_local_get(b, 6); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                        w_call(b, rt.fn_call); w_local_set(b, 15);
                        w_i32_const(b, 1); w_local_set(b, 4); w_br(b, 2);
                    w_end(b); w_unreachable(b); w_end(b);
                    w_local_set(b, 15); w_i32_const(b, 2); w_local_set(b, 4);
                w_end(b);
                w_local_get(b, 6); w_global_set(b, rt.g_arg_sp);
            w_end(b);
            w_local_get(b, 2); w_i32_load(b, 32); w_i64_load(b, 32); w_i32_wrap_i64(b); w_local_tee(b, 7);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 6); w_local_get(b, 15); w_i64_store(b, 0);
                w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 7); w_local_get(b, 4); w_i32_const(b, 1); w_i32_sub(b);
                w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
                w_i64_const(b, JS_UNDEF); w_local_get(b, 6); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_drop(b); w_local_get(b, 6); w_global_set(b, rt.g_arg_sp);
            w_else(b);
                w_local_get(b, 4); w_i32_const(b, 1); w_i32_eq(b);
                w_if(b, WT_VOID);
                    if rt.fn_module_job >= 0 {
                        // A module job may return an internal completion promise.
                        // Forward its settlement without observing Promise.prototype.then.
                        w_has_tag_local(b, 16, TAG_FN); w_has_tag_local(b, 15, TAG_OBJ); w_i32_and(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 36); w_i32_const(b, BI_MODULE_JOB); w_i32_eq(b);
                            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 7); w_i32_load(b, 0); w_i32_const(b, OK_PROMISE); w_i32_eq(b); w_i32_and(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, 7);
                                w_i32_const(b, 5); w_call(b, rt.fn_new_arr);
                                w_local_get(b, 15); w_call(b, rt.fn_arr_push);
                                for j in 2 { w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_arr_push); }
                                w_local_get(b, 14); w_call(b, rt.fn_arr_push);
                                w_i64_const(b, 0); w_call(b, rt.fn_arr_push);
                                w_call(b, rt.fn_promise_react);
                                w_br(b, 4);
                            w_end(b);
                        w_end(b);
                    }
                    w_local_get(b, 14); w_local_get(b, 15); w_call(b, rt.fn_promise_fulfill); w_drop(b);
                w_else(b);
                    w_local_get(b, 5); w_i32_const(b, 2); w_i32_store(b, 24);
                    w_local_get(b, 5); w_local_get(b, 15); w_i64_store(b, 32);
                    w_schedule_reactions(b, rt, 5, 7, 8, 9);
                w_end(b);
            w_end(b);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 20);
        w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 24);
        wm_set_func_body(wm, rt.fn_promise_drain, 11, 6, 0, b[..]);
    }
    // rt_await(v: i64) -> i64: drains microtasks; if Promise, returns fulfilled value or throws rejection!
    {
        var b: u8[>..] = [];
        // param 0: v; local i32: 1=ptr, 2=st
        w_call(b, rt.fn_promise_drain);
        w_is_objlike_local(b, 0);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_load(b, 0); w_i32_const(b, OK_PROMISE); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_i32_load(b, 24); w_local_set(b, 2);
                w_local_get(b, 2); w_i32_const(b, 2); w_i32_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 1); w_i64_load(b, 32); w_throw(b, rt.tag_js_exn); w_end(b);
                w_local_get(b, 1); w_i64_load(b, 32); w_return(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 0);
        wm_set_func_body(wm, rt.fn_await, 2, 0, 0, b[..]);
    }
}
