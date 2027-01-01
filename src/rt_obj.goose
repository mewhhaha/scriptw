// Compiled Wasm runtime helpers for Strings, Objects, Properties, Arrays, Closures, Classes, and Globals.
import std;
import model;
import ir;
import wasm_enc;
import rt_layout;
import rt_shape;
import rt_function;
import rt_core;
import rt_bigint;

// Prototype links only retain a raw pointer. A callable proxy gets its
// function tag from the target, including after revocation.
fn w_prototype_value(b: u8[>..]&, ptr: i64) {
    w_local_get(b, ptr); w_i32_eqz(b);
    w_if(b, WT_I64); w_i64_const(b, JS_NULL);
    w_else(b);
        w_local_get(b, ptr); w_i64_extend_i32_u(b);
        w_local_get(b, ptr); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
        w_if(b, WT_I64);
            w_i64_const(b, TAG_FN); w_i64_const(b, TAG_OBJ);
            w_local_get(b, ptr); w_i64_load(b, 32); w_i64_const(b, TAG_MASK); w_i64_and(b);
            w_i64_const(b, TAG_FN); w_i64_eq(b); w_select(b);
        w_else(b);
            w_i64_const(b, TAG_FN); w_i64_const(b, TAG_ARR); w_i64_const(b, TAG_OBJ);
            w_local_get(b, ptr); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_eq(b); w_select(b);
            w_local_get(b, ptr); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_eq(b); w_select(b);
        w_end(b);
        w_i64_or(b);
    w_end(b);
}

fn w_builtin_one(b: u8[>..]&, rt: const RtPlan&, bi: i64, arg: i64, sp: i64) {
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, sp); w_local_get(b, arg); w_i64_store(b, 0);
    w_local_get(b, sp); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, bi); w_i64_const(b, JS_UNDEF); w_local_get(b, sp); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call_builtin); w_local_get(b, sp); w_global_set(b, rt.g_arg_sp);
}

// SpeciesConstructor for builtins. Read receiver 1, use scratch 16 and return the constructor in 18.
fn w_species_constructor(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, default_ctor: i64) {
    w_global_get(b, default_ctor); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_local_set(b, 18);
    w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR); w_call(b, rt.fn_prop_get);
    w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid constructor"); w_end(b);
        w_local_get(b, 16); w_i64_const(b, TAG_SYM | SYM_SPECIES); w_call(b, rt.fn_prop_get);
        w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_local_get(b, 16); w_i64_const(b, JS_NULL); w_i64_ne(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_has_tag_local(b, 16, TAG_FN); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid species constructor"); w_end(b);
            w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 20); w_i32_const(b, OF_NO_CTOR); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid species constructor"); w_end(b);
            w_local_get(b, 16); w_local_set(b, 18);
        w_end(b);
    w_end(b);
}

fn w_dense_item(b: u8[>..]&, arr: i64, i: i64) {
    w_local_get(b, arr); w_i32_wrap_i64(b); w_i32_load(b, 32);
    w_local_get(b, i); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
}

// ToObject keeps the same wrapper for every subsequent property read.
// Use the intrinsic constructor only after rejecting null and undefined.
fn w_to_object(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, loc: i64, sp: i64) {
    w_is_objlike_local(b, loc); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, loc); w_i64_const(b, JS_NULL); w_i64_eq(b);
        w_local_get(b, loc); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected an object-coercible value"); w_end(b);
        w_builtin_one(b, rt, BI_OBJ_CTOR, loc, sp); w_local_set(b, loc);
    w_end(b);
}

fn w_arraylike_length(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, loc: i64) {
    w_local_get(b, loc); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH);
    w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_u(b);
}

fn w_builtin_pair(b: u8[>..]&, rt: const RtPlan&, bi: i64, first: i64, second: i64, sp: i64) {
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, sp); w_local_get(b, first); w_i64_store(b, 0);
    w_local_get(b, sp); w_local_get(b, second); w_i64_store(b, 8);
    w_local_get(b, sp); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, bi); w_i64_const(b, JS_UNDEF); w_local_get(b, sp); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call_builtin); w_local_get(b, sp); w_global_set(b, rt.g_arg_sp);
}

fn w_type_error(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, msg: const u8[:]) {
    w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, msg); w_call(b, rt.fn_throw_err);
}

// GetMethod treats only null and undefined as absent. All other non-callable
// values must throw before the target's internal method can run.
fn w_has_method(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, loc: i64) {
    w_local_get(b, loc); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_local_get(b, loc); w_i64_const(b, JS_NULL); w_i64_ne(b); w_i32_and(b);
    w_if(b, WT_I32);
        w_has_tag_local(b, loc, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Method is not callable"); w_end(b);
        w_i32_const(b, 1);
    w_else(b); w_i32_const(b, 0); w_end(b);
}

// ---------------------------------------------------------------------------
// Strings
// ---------------------------------------------------------------------------

// Read a WTF-8 scalar into 5, advancing byte cursor 3. String pointer
// 0 and byte length 2 are preserved. Locals 6 and 7 are scratch.
fn w_read_wtf8(b: u8[>..]&) {
    w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 5);
    w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
    w_local_get(b, 5); w_i32_const(b, 128); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_i32_const(b, 192); w_i32_lt_u(b);
        w_if(b, WT_VOID); w_i32_const(b, 65533); w_local_set(b, 5);
        w_else(b);
            w_i32_const(b, 1);
            w_local_get(b, 5); w_i32_const(b, 224); w_i32_ge_u(b); w_i32_add(b);
            w_local_get(b, 5); w_i32_const(b, 240); w_i32_ge_u(b); w_i32_add(b); w_local_set(b, 6);
            w_local_get(b, 5); w_i32_const(b, 63); w_local_get(b, 6); w_i32_shr_u(b); w_i32_and(b); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b);
                w_if(b, WT_VOID); w_i32_const(b, 65533); w_local_set(b, 5); w_br(b, 2); w_end(b);
                w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 7);
                w_i32_const(b, 192); w_i32_and(b); w_i32_const(b, 128); w_i32_ne(b);
                w_if(b, WT_VOID); w_i32_const(b, 65533); w_local_set(b, 5); w_br(b, 2); w_end(b);
                w_local_get(b, 5); w_i32_const(b, 6); w_i32_shl(b);
                w_local_get(b, 7); w_i32_const(b, 63); w_i32_and(b); w_i32_or(b); w_local_set(b, 5);
                w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
                w_local_get(b, 6); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 6); w_br_if(b, 0);
            w_end(b); w_end(b);
        w_end(b);
    w_end(b);
}

// JSON and URI decoders share a cursor in the input and write into one
// unpublished string. Locals 0 input, 2 limit, 3 cursor, 4 output cursor,
// 5 code point, 6-7 and 10 scratch, 8 output string.
fn w_decode_range(b: u8[>..]&, loc: i64, lo: i64, hi: i64) {
    w_local_get(b, loc); w_i32_const(b, lo); w_i32_sub(b); w_i32_const(b, hi - lo); w_i32_le_u(b);
}

fn ensure_hex_digits(wm: WasmModule&, rt: RtPlan&) {
    // All non-hex bytes map to zero. Values 1..16 encode 0..15.
    if rt.hex_digits == 0 {
        rt.hex_digits = rt.data_end;
        rt.data_end += 256;
        var values: u8[>..] = [];
        values.resize(103 - 48, 0);
        for i in 10 { values[i] = (1 + i) as! u8; }
        for i in 6 {
            values[65 - 48 + i] = (11 + i) as! u8;
            values[97 - 48 + i] = (11 + i) as! u8;
        }
        wm_add_data(wm, rt.hex_digits + 48, values[..]);
    }
}

// Read %HH or a six-byte Unicode escape. Branch to the enclosing
// block on malformed input, leaving the cursor at the escape marker.
fn w_decode_hex(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, digits: i64) {
    ensure_hex_digits(wm, rt);
    let n = if digits == 4 { 6 } else { 3 };
    w_local_get(b, 2); w_local_get(b, 3); w_i32_sub(b); w_i32_const(b, n); w_i32_lt_u(b);
    w_br_if(b, 0);
    w_i32_const(b, 0); w_local_set(b, 5);
    for k in digits {
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8 + n - digits + k); w_local_set(b, 6);
        w_local_get(b, 6); w_i32_load8_u(b, rt.hex_digits); w_local_tee(b, 6); w_i32_eqz(b); w_br_if(b, 0);
        big_step(b, 6, -1);
        w_local_get(b, 5); w_i32_const(b, 4); w_i32_shl(b); w_local_get(b, 6); w_i32_or(b); w_local_set(b, 5);
    }
    big_step(b, 3, n);
}

fn w_decode_emit(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 5); w_i32_const(b, 128); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_local_get(b, 5); w_i32_store8(b, 0); big_step(b, 4, 1);
    w_else(b);
        // Coalesce adjacent decoded high and low surrogates into UTF-8.
        w_decode_range(b, 5, 0xdc00, 0xdfff);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 8); w_i32_sub(b); w_i32_const(b, 11); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_i32_const(b, 3); w_i32_sub(b); w_local_tee(b, 10); w_i32_load8_u(b, 0); w_i32_const(b, 237); w_i32_eq(b);
                w_local_get(b, 10); w_i32_load8_u(b, 1); w_local_set(b, 6); w_decode_range(b, 6, 160, 175); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_local_set(b, 4);
                    w_local_get(b, 6); w_i32_const(b, 15); w_i32_and(b); w_i32_const(b, 6); w_i32_shl(b);
                    w_local_get(b, 10); w_i32_load8_u(b, 2); w_i32_const(b, 63); w_i32_and(b); w_i32_or(b);
                    w_i32_const(b, 10); w_i32_shl(b); w_local_get(b, 5); w_i32_add(b); w_i32_const(b, 0x2400); w_i32_add(b); w_local_set(b, 5);
                w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 4); w_local_get(b, 5); w_call(b, rt.fn_encode_point); w_local_set(b, 4);
    w_end(b);
}

fn w_decode_finish(b: u8[>..]&) {
    w_local_get(b, 8); w_local_get(b, 4); w_local_get(b, 8); w_i32_sub(b); w_i32_const(b, 8); w_i32_sub(b); w_i32_store(b, 0);
    w_local_get(b, 8); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
}

// Copy `len` non-overlapping bytes from `src` to `dst`, avoiding memory.copy
// overhead for short strings (<= 32 bytes) without reading or writing past bounds.
fn w_copy_bytes(b: u8[>..]&, dst: i64, src: i64, len: i64) {
    w_local_get(b, len); w_i32_const(b, 16); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, len); w_i32_const(b, 8); w_i32_gt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, dst); w_local_get(b, src); w_i64_load(b, 0); w_i64_store(b, 0);
            w_local_get(b, dst); w_local_get(b, len); w_i32_add(b); w_i32_const(b, 8); w_i32_sub(b);
            w_local_get(b, src); w_local_get(b, len); w_i32_add(b); w_i32_const(b, 8); w_i32_sub(b);
            w_i64_load(b, 0); w_i64_store(b, 0);
        w_else(b);
            w_local_get(b, len); w_i32_const(b, 4); w_i32_gt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, dst); w_local_get(b, src); w_i32_load(b, 0); w_i32_store(b, 0);
                w_local_get(b, dst); w_local_get(b, len); w_i32_add(b); w_i32_const(b, 4); w_i32_sub(b);
                w_local_get(b, src); w_local_get(b, len); w_i32_add(b); w_i32_const(b, 4); w_i32_sub(b);
                w_i32_load(b, 0); w_i32_store(b, 0);
            w_else(b);
                w_local_get(b, len); w_i32_const(b, 2); w_i32_ge_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, dst); w_local_get(b, src); w_i32_load16_u(b, 0); w_i32_store16(b, 0);
                    w_local_get(b, dst); w_local_get(b, len); w_i32_add(b); w_i32_const(b, 2); w_i32_sub(b);
                    w_local_get(b, src); w_local_get(b, len); w_i32_add(b); w_i32_const(b, 2); w_i32_sub(b);
                    w_i32_load16_u(b, 0); w_i32_store16(b, 0);
                w_else(b);
                    w_local_get(b, len);
                    w_if(b, WT_VOID);
                        w_local_get(b, dst); w_local_get(b, src); w_i32_load8_u(b, 0); w_i32_store8(b, 0);
                    w_end(b);
                w_end(b);
            w_end(b);
        w_end(b);
    w_else(b);
        w_local_get(b, len); w_i32_const(b, 32); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, dst); w_local_get(b, src); w_i64_load(b, 0); w_i64_store(b, 0);
            w_local_get(b, dst); w_local_get(b, src); w_i64_load(b, 8); w_i64_store(b, 8);
            w_local_get(b, dst); w_local_get(b, len); w_i32_add(b); w_i32_const(b, 16); w_i32_sub(b);
            w_local_get(b, src); w_local_get(b, len); w_i32_add(b); w_i32_const(b, 16); w_i32_sub(b);
            w_i64_load(b, 0); w_i64_store(b, 0);
            w_local_get(b, dst); w_local_get(b, len); w_i32_add(b); w_i32_const(b, 8); w_i32_sub(b);
            w_local_get(b, src); w_local_get(b, len); w_i32_add(b); w_i32_const(b, 8); w_i32_sub(b);
            w_i64_load(b, 0); w_i64_store(b, 0);
        w_else(b);
            w_local_get(b, dst); w_local_get(b, src); w_local_get(b, len); w_memory_copy(b);
        w_end(b);
    w_end(b);
}

// Copy `len` non-overlapping bytes from `src` to `dst`, avoiding rep movsb
// up to 256 bytes using unrolled words (<= 32) and an 8-byte loop (33..256).
fn w_copy_bytes_256(b: u8[>..]&, dst: i64, src: i64, len: i64, idx: i64) {
    w_local_get(b, len); w_i32_const(b, 32); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_copy_bytes(b, dst, src, len);
    w_else(b);
        w_local_get(b, len); w_i32_const(b, 256); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 0); w_local_set(b, idx);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, idx); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, len); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, dst); w_local_get(b, idx); w_i32_add(b);
                w_local_get(b, src); w_local_get(b, idx); w_i32_add(b); w_i64_load(b, 0); w_i64_store(b, 0);
                w_local_get(b, idx); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, idx);
                w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, dst); w_local_get(b, len); w_i32_add(b); w_i32_const(b, 8); w_i32_sub(b);
            w_local_get(b, src); w_local_get(b, len); w_i32_add(b); w_i32_const(b, 8); w_i32_sub(b);
            w_i64_load(b, 0); w_i64_store(b, 0);
        w_else(b);
            w_local_get(b, dst); w_local_get(b, src); w_local_get(b, len); w_memory_copy(b);
        w_end(b);
    w_end(b);
}

// ECMAScript indexes UTF-16 code units. The runtime keeps UTF-8 byte lengths
// for WASI and accepts WTF-8 for lone surrogates. Index -1 asks for length.
fn emit_rt_utf16_at(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 string, 1 index, 2 byte length, 3 byte offset, 4 units, 5 scalar, 6 trailing/flags, 7 next
    w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 2);
    w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 0); w_i32_const(b, -1); w_local_get(b, 1); w_i32_const(b, -1); w_i32_eq(b); w_select(b); w_return(b);
    w_end(b);
    // O(1) header check: STR_FLAG_ASCII handles both length and charCodeAt directly;
    // STR_FLAG_UTF16_LEN handles length queries on non-ASCII strings of any length!
    w_local_get(b, 0); w_i32_load(b, 4); w_local_tee(b, 6);
    w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_const(b, -1); w_i32_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
        w_local_get(b, 1); w_local_get(b, 2); w_i32_ge_u(b);
        w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
        w_local_get(b, 0); w_local_get(b, 1); w_i32_add(b); w_i32_load8_u(b, 8); w_return(b);
    w_end(b);
    w_local_get(b, 1); w_i32_const(b, -1); w_i32_eq(b);
    w_local_get(b, 6); w_i32_const(b, STR_FLAG_UTF16_LEN); w_i32_and(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 6); w_i32_const(b, 3); w_i32_shr_u(b); w_return(b);
    w_end(b);
    // Single-word SWAR ASCII fast path for short strings (1..8 bytes) with header memoization!
    // Every nonempty string has at least one aligned 8-byte payload word at +8.
    w_local_get(b, 2); w_i32_const(b, 8); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i64_load(b, 8);
        w_i32_const(b, 8); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
        w_i64_extend_i32_u(b); w_i64_shl(b);
        w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0);
            w_local_get(b, 6); w_i32_const(b, 3); w_i32_and(b);
            w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_UTF16_LEN); w_i32_or(b);
            w_local_get(b, 2); w_i32_const(b, 3); w_i32_shl(b); w_i32_or(b);
            w_i32_store(b, 4);
            w_local_get(b, 1); w_i32_const(b, -1); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_ge_u(b);
            w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
            w_local_get(b, 0); w_local_get(b, 1); w_i32_add(b); w_i32_load8_u(b, 8); w_return(b);
        w_end(b);
    w_end(b);
    // Multi-word SWAR ASCII fast path for length queries (`index == -1`) with header memoization!
    w_local_get(b, 1); w_i32_const(b, -1); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 0); w_local_set(b, 3);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 2); w_i32_gt_u(b); w_br_if(b, 1);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i64_load(b, 8);
            w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_eqz(b); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 3); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 2); w_i32_gt_u(b);
        w_if(b, WT_VOID);
            // Check trailing 0..7 bytes using an overlapping final 8-byte word (byte_len > 8 here).
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 0);
            w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0);
                w_local_get(b, 6); w_i32_const(b, 3); w_i32_and(b);
                w_i32_const(b, STR_FLAG_ASCII); w_i32_or(b);
                w_local_get(b, 2); w_i32_const(b, 536870912); w_i32_lt_u(b);
                w_if(b, WT_I32);
                    w_local_get(b, 2); w_i32_const(b, 3); w_i32_shl(b);
                    w_i32_const(b, STR_FLAG_UTF16_LEN); w_i32_or(b);
                w_else(b); w_i32_const(b, 0); w_end(b);
                w_i32_or(b); w_i32_store(b, 4);
                w_local_get(b, 2); w_return(b);
            w_end(b);
        w_end(b);
        w_i32_const(b, 0); w_local_set(b, 3);
    w_end(b);
    // Remember one immutable string >= 16 bytes per instance (eliminates O(N^2) charCodeAt
    // scans on non-ASCII JSON/HTML strings!). Cache is invalidated on GC and tmp_arena rewind.
    w_local_get(b, 2); w_i32_const(b, 16); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_global_get(b, rt.g_utf16_string); w_i32_eq(b);
        w_local_get(b, 2); w_global_get(b, rt.g_utf16_bytes); w_i32_eq(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_const(b, -1); w_i32_eq(b);
            w_global_get(b, rt.g_utf16_length); w_i32_const(b, -1); w_i32_ne(b); w_i32_and(b);
            w_if(b, WT_VOID); w_global_get(b, rt.g_utf16_length); w_return(b); w_end(b);
            // A UTF-8 byte per UTF-16 unit proves ASCII. The cached
            // length survives backwards and nonsequential reads.
            w_global_get(b, rt.g_utf16_length); w_local_get(b, 2); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 2); w_i32_ge_u(b);
                w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
                w_local_get(b, 0); w_local_get(b, 1); w_i32_add(b); w_i32_load8_u(b, 8); w_return(b);
            w_end(b);
            w_local_get(b, 1); w_global_get(b, rt.g_utf16_index); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_utf16_offset); w_local_set(b, 3);
                w_global_get(b, rt.g_utf16_index); w_local_set(b, 4);
            w_end(b);
        w_else(b);
            w_local_get(b, 0); w_global_set(b, rt.g_utf16_string);
            w_local_get(b, 2); w_global_set(b, rt.g_utf16_bytes);
            w_i32_const(b, 0); w_global_set(b, rt.g_utf16_offset);
            w_i32_const(b, 0); w_global_set(b, rt.g_utf16_index);
            w_i32_const(b, -1); w_global_set(b, rt.g_utf16_length);
        w_end(b);
    w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        // 8-byte SWAR ASCII step: skips 8 ASCII bytes per iteration (or hits target index directly).
        w_local_get(b, 2); w_local_get(b, 3); w_i32_sub(b); w_i32_const(b, 8); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i64_load(b, 8);
            w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 4); w_i32_sub(b); w_local_tee(b, 5);
                w_i32_const(b, 8); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 2); w_i32_const(b, 16); w_i32_ge_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 3); w_local_get(b, 5); w_i32_add(b); w_i32_const(b, 1); w_i32_add(b); w_global_set(b, rt.g_utf16_offset);
                        w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_global_set(b, rt.g_utf16_index);
                    w_end(b);
                    w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_return(b);
                w_end(b);
                big_step(b, 3, 8); big_step(b, 4, 8); w_br(b, 2);
            w_end(b);
        w_end(b);
        w_read_wtf8(b);
        w_local_get(b, 5); w_i32_const(b, 65536); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 1); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_i32_const(b, 10); w_i32_shr_u(b); w_i32_const(b, 0xd7c0); w_i32_add(b); w_return(b);
            w_end(b);
            w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 4);
            w_local_get(b, 5); w_i32_const(b, 1023); w_i32_and(b); w_i32_const(b, 0xdc00); w_i32_or(b); w_local_set(b, 5);
        w_end(b);
        w_local_get(b, 4); w_local_get(b, 1); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i32_const(b, 16); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_global_set(b, rt.g_utf16_offset);
                w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_global_set(b, rt.g_utf16_index);
            w_end(b);
            w_local_get(b, 5); w_return(b);
        w_end(b);
        w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 4);
        w_br(b, 0);
    w_end(b); w_end(b);
    // Permanently memoize exact UTF-16 length (and STR_FLAG_ASCII if units == byte_len) into [s + 4]!
    w_local_get(b, 0); w_i32_load(b, 4); w_i32_const(b, 3); w_i32_and(b);
    w_i32_const(b, STR_FLAG_ASCII); w_i32_const(b, 0); w_local_get(b, 4); w_local_get(b, 2); w_i32_eq(b); w_select(b);
    w_i32_or(b);
    w_local_get(b, 4); w_i32_const(b, 536870912); w_i32_lt_u(b);
    w_if(b, WT_I32);
        w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b);
        w_i32_const(b, STR_FLAG_UTF16_LEN); w_i32_or(b);
    w_else(b); w_i32_const(b, 0); w_end(b);
    w_i32_or(b); w_local_set(b, 6);
    w_local_get(b, 0); w_local_get(b, 6); w_i32_store(b, 4);
    w_local_get(b, 2); w_i32_const(b, 16); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_local_get(b, 4); w_global_set(b, rt.g_utf16_length); w_end(b);
    w_local_get(b, 4); w_i32_const(b, -1); w_local_get(b, 1); w_i32_const(b, -1); w_i32_eq(b); w_select(b);
    wm_set_func_body(wm, rt.fn_utf16_at, 6, 0, 0, b[..]);
}

// Write one code point at the given address and return the next address.
fn emit_rt_encode_point(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    var limits: i64[4] = [128, 2048, 65536, 1114112];
    var prefix: i64[4] = [0, 192, 224, 240];
    for n in 4 {
        w_local_get(b, 1); w_i32_const(b, limits[n]); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            for j in (n + 1) {
                w_local_get(b, 0); w_local_get(b, 1);
                if n != j { w_i32_const(b, 6 * (n - j)); w_i32_shr_u(b); }
                if j != 0 { w_i32_const(b, 63); w_i32_and(b); w_i32_const(b, 128); w_i32_or(b); }
                else if n != 0 { w_i32_const(b, prefix[n]); w_i32_or(b); }
                w_i32_store8(b, j);
            }
            w_local_get(b, 0); w_i32_const(b, n + 1); w_i32_add(b); w_return(b);
        w_end(b);
    }
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_encode_point, 0, 0, 0, b[..]);
}

fn w_unit_string(b: u8[>..]&, rt: const RtPlan&, unit: i64) {
    w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, MEM_TMP_BUF); w_local_get(b, unit);
    w_call(b, rt.fn_encode_point); w_i32_const(b, MEM_TMP_BUF); w_i32_sub(b); w_call(b, rt.fn_str_alloc);
}

fn w_string_length(b: u8[>..]&, rt: const RtPlan&, str: i64) {
    w_local_get(b, str); w_i32_wrap_i64(b); w_i32_const(b, -1); w_call(b, rt.fn_utf16_at);
}

fn w_combine_surrogates(b: u8[>..]&, hi: i64, lo: i64) {
    w_local_get(b, hi); w_i32_const(b, 0xd7c0); w_i32_sub(b); w_i32_const(b, 10); w_i32_shl(b);
    w_local_get(b, lo); w_i32_const(b, 1023); w_i32_and(b); w_i32_or(b);
}

// Leave the wrapped string (if any) in dst and signal whether obj is a string object.
fn w_boxed_string(b: u8[>..]&, obj: i64, dst: i64) {
    w_has_tag_local(b, obj, TAG_OBJ);
    w_if(b, WT_I32);
        w_local_get(b, obj); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PRIM_WRAP); w_i32_eq(b);
        w_if(b, WT_I32);
            w_local_get(b, obj); w_i32_wrap_i64(b); w_i64_load(b, 32); w_local_set(b, dst);
            w_has_tag_local(b, dst, TAG_STR);
        w_else(b); w_i32_const(b, 0); w_end(b);
    w_else(b); w_i32_const(b, 0); w_end(b);
}

// The text of the ASCII character `code`, in static memory.
fn w_char_str(b: u8[>..]&, rt: const RtPlan&, code: i64, ptr: i64) {
    w_local_get(b, code); w_i32_const(b, 4); w_i32_shl(b); w_i32_const(b, rt.char_strs); w_i32_add(b); w_local_tee(b, ptr); w_i32_load(b, 0); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, ptr); w_i64_const(b, ((STR_FLAG_ASCII | STR_FLAG_UTF16_LEN | (1 << 3)) << 32) | 1); w_i64_store(b, 0);
        w_local_get(b, ptr); w_local_get(b, code); w_i32_store(b, 8);
    w_end(b);
    w_local_get(b, ptr); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
}

fn emit_ascii_chars(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 2 end, 3 target, 4 code, 5 character, 6 array
    w_local_get(b, 0); w_call(b, rt.fn_ascii); w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_load(b, 0); w_local_get(b, 1); w_i32_sub(b); w_local_tee(b, 2); w_call(b, rt.fn_new_arr); w_local_tee(b, 6);
    w_i32_wrap_i64(b); w_local_tee(b, 3); w_local_get(b, 2); w_i32_store(b, 24);
    w_local_get(b, 3); w_i32_load(b, 32); w_local_set(b, 3);
    w_local_get(b, 0); w_local_get(b, 1); w_i32_add(b); w_local_tee(b, 0); w_local_get(b, 2); w_i32_add(b); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_i32_load8_u(b, 8); w_local_set(b, 4);
        w_local_get(b, 3); w_char_str(b, rt, 4, 5); w_i64_store(b, 0);
        big_step(b, 0, 1); big_step(b, 3, 8); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 6);
    wm_set_func_body(wm, rt.fn_ascii_chars, 4, 1, 0, b[..]);
}

// rt_str_alloc(src_ptr: i32, len: i32) -> i64 (TAG_STR)
fn emit_rt_str_alloc(wm: WasmModule&, rt: RtPlan&, m: const Model&) {
    var b: u8[>..] = [];
    let empty_ptr = rt_static_str_atom(wm, rt, m, ATOM_EMPTY);
    // Keep short immutable strings in a 512-slot table pre-seeded with
    // compile-time static string pointers (1..8 bytes) so JSON.parse and
    // slice hits become pointer-identical to static literals and keys.
    let index_table = rt_align8(rt.data_end);
    rt.data_end = index_table + 512 * 16;
    let rt_pool = rt.data_end;
    rt.data_end = rt_pool + 512 * 16;

    var seeded: bool[>..] = [];
    seeded.resize(512, false);
    var entry_bytes: u8[>..] = [];
    for atom in rt.atom_ptr.len {
        let ptr = rt.atom_ptr[atom];
        if ptr == 0 { continue; }
        let s = model_atom_bytes(m, atom);
        if s.len < 1 || s.len > 8 { continue; }
        var word: u64 = 0;
        for k in s.len { word |= (s[k] as u64) << ((8 * k) as u64); }
        let slot = ((word * 0x9e3779b97f4a7c15) >> 55) as! i64;
        if seeded[slot] { continue; }
        seeded[slot] = true;
        entry_bytes.clear();
        for k in 8 { entry_bytes.push(((word >> ((8 * k) as u64)) & 255) as! u8); }
        for k in 4 { entry_bytes.push(((s.len >> (8 * k)) & 255) as! u8); }
        for k in 4 { entry_bytes.push(((ptr >> (8 * k)) & 255) as! u8); }
        wm_add_data(wm, index_table + slot * 16, entry_bytes[..]);
    }

    // params: 0=src, 1=len; locals i32: 2=entry/ptr, 3=slot_off/dst, 4=tmp1, 5=tmp2; local i64: 6=word
    w_local_get(b, 1); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_i64_const(b, TAG_STR | empty_ptr); w_return(b);
    w_end(b);
    w_local_get(b, 1); w_i32_const(b, 1); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_load8_u(b, 0); w_local_tee(b, 2); w_i32_const(b, 128); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_char_str(b, rt, 2, 3); w_return(b);
        w_end(b);
    w_end(b);
    w_block(b, WT_VOID);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 8); w_i32_ge_u(b); w_br_if(b, 0);
        // Load a word ending exactly at the end of the string. Discard
        // all bytes preceding the input before comparing or storing it.
        w_local_get(b, 0); w_i32_const(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
        w_local_get(b, 0); w_local_get(b, 1); w_i32_add(b); w_i32_const(b, 8); w_i32_sub(b); w_i64_load(b, 0);
        w_i32_const(b, 8); w_local_get(b, 1); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
        w_i64_extend_i32_u(b); w_i64_shr_u(b); w_local_tee(b, 6);
        w_i64_const(b, -7046029254386353131); w_i64_mul(b); w_i64_const(b, 51); w_i64_shr_u(b); w_i32_wrap_i64(b);
        w_i32_const(b, 8176); w_i32_and(b); w_local_tee(b, 3);
        w_i32_const(b, index_table); w_i32_add(b); w_local_tee(b, 2);
        w_i32_load(b, 8);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i32_load(b, 8); w_local_get(b, 1); w_i32_ne(b); w_br_if(b, 1);
            w_local_get(b, 2); w_i64_load(b, 0); w_local_get(b, 6); w_i64_ne(b); w_br_if(b, 1);
            w_local_get(b, 2); w_i32_load(b, 12); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
        w_else(b);
            w_local_get(b, 3); w_i32_const(b, rt_pool); w_i32_add(b); w_local_tee(b, 3);
            w_local_get(b, 1); w_i32_store(b, 0);
            w_local_get(b, 3); w_local_get(b, 6); w_i64_store(b, 8);
            w_local_get(b, 2); w_local_get(b, 6); w_i64_store(b, 0);
            w_local_get(b, 2); w_local_get(b, 1); w_i32_store(b, 8);
            w_local_get(b, 2); w_local_get(b, 3); w_i32_store(b, 12);
            w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
        w_end(b);
    w_end(b);
    // Inline TLAB bump fast path for strings below GC_BIN_MAX: writes header + len/hash +
    // trailing alignment word + exact bytes without calling fn_alloc or memory.fill.
    if rt.gc_idx > 0 {
        w_local_get(b, 1); w_i32_const(b, GC_BIN_MAX - 16); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_const(b, 23); w_i32_add(b); w_i32_const(b, -8); w_i32_and(b); w_local_set(b, 3);
            w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, 2); w_i32_sub(b);
            w_local_get(b, 3); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
                w_local_get(b, 2); w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                // Zero only the final 8-byte word (covers 0..7 trailing padding bytes).
                w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i32_const(b, 8); w_i32_sub(b);
                w_i64_const(b, 0); w_i64_store(b, 0);
                w_gc_idx_range(b, rt, 2, 3, 4, 5);
                w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 2);
                w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 3);
                w_copy_bytes_256(b, 3, 0, 1, 4);
                w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
            w_end(b);
        w_end(b);
    }
    w_local_get(b, 1); w_i32_const(b, 8); w_i32_add(b);
    w_call(b, rt.fn_alloc_text); w_local_tee(b, 2);
    w_local_get(b, 1); w_i32_store(b, 0);
    w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b);
    w_local_get(b, 0); w_local_get(b, 1); w_memory_copy(b);
    w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_str_alloc, 4, 1, 0, b[..]);
}

// Inspect own data descriptors without invoking getters. A replacement,
// proxy or foreign intrinsic needs normal dispatch.
fn w_replacement_guard(b: u8[>..]&, rt: const RtPlan&, method: i64) {
    w_local_tee(b, 1); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_br_if(b, 0);
    w_local_get(b, 1); w_i64_load(b, 8); w_local_set(b, 0);
    w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_load(b, 0);
    w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
    w_local_get(b, 1); w_i32_load(b, 36); w_i32_const(b, method);
    w_i32_ne(b); w_br_if(b, 0);
    w_local_get(b, 1); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b); w_br_if(b, 0);
}

fn emit_rt_replacement_map(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    for kind in 2 {
        let guard_fn = if kind == 0 { rt.fn_split_join_guard } else { rt.fn_replace_all_guard };
        if guard_fn < 0 { continue; }
        b.clear();
        w_block(b, WT_VOID);
            w_has_tag_local(b, 0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
            if kind == 0 {
                for k in 2 {
                    w_global_get(b, if k == 0 { rt.g_str_proto } else { rt.g_arr_proto }); w_i32_load(b, 8);
                    w_global_get(b, if k == 0 { rt.g_split_offset } else { rt.g_join_offset }); w_i32_add(b);
                    w_replacement_guard(b, rt, if k == 0 { BI_STR_SPLIT } else { BI_ARR_JOIN });
                }
            } else {
                // Only object search values consult Symbol.replace.
                // All separators in the composition are string literals.
                w_global_get(b, rt.g_str_proto); w_push_static_str(b, wm, rt, m, "replaceAll");
                w_call(b, rt.fn_prop_find_own); w_local_tee(b, 1); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 1); w_replacement_guard(b, rt, BI_STR_REPLACE_ALL);
            }
            w_i32_const(b, 1); w_return(b);
        w_end(b); w_i32_const(b, 0);
        wm_set_func_body(wm, guard_fn, 1, 0, 0, b[..]);
    }

    // Three 16-bit field ends and the total count in one non-pointer
    // word. Longer inputs take the original split. Indexing uses byte
    // offsets since an ASCII delimiter cannot bisect a WTF-8 sequence.
    if rt.fn_split_offsets >= 0 {
        b.clear();
        // 0 source, 1 separator, 2 highest index, 3 length, 4 cursor,
        // 5 field, 6 packed ends (i64), 7 pat (i64), 8 mask (i64).
        // Separate zero-branch 8-byte SWAR main loop + single shifted tail check!
        w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 3);
        w_i32_const(b, 32766); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, 72340172838076673); w_i64_mul(b); w_local_set(b, 7);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 4); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 3); w_i32_gt_u(b); w_br_if(b, 1);
            w_local_get(b, 0); w_local_get(b, 4); w_i32_add(b); w_i64_load(b, 8);
            w_local_get(b, 7); w_i64_xor(b); w_local_tee(b, 8);
            w_i64_const(b, 9187201950435737471); w_i64_and(b);
            w_i64_const(b, 9187201950435737471); w_i64_add(b);
            w_local_get(b, 8); w_i64_or(b);
            w_i64_const(b, 9187201950435737471); w_i64_or(b);
            w_i64_const(b, -1); w_i64_xor(b); w_local_tee(b, 8);
            w_i64_const(b, 0); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_loop(b, WT_VOID);
                    w_local_get(b, 6);
                    w_local_get(b, 4); w_local_get(b, 8); w_i64_ctz(b); w_i32_wrap_i64(b);
                    w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_i64_extend_i32_u(b);
                    w_local_get(b, 5); w_i32_const(b, 4); w_i32_shl(b); w_i64_extend_i32_u(b);
                    w_i64_shl(b);
                    w_i64_const(b, 0);
                    w_local_get(b, 5); w_i32_const(b, 3); w_i32_lt_u(b); w_select(b);
                    w_i64_or(b); w_local_set(b, 6);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
                    w_local_get(b, 8); w_local_get(b, 8); w_i64_const(b, 1); w_i64_sub(b); w_i64_and(b);
                    w_local_tee(b, 8); w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, 0);
                w_end(b);
            w_end(b);
            w_local_get(b, 4); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 4);
            w_br(b, 0);
        w_end(b); w_end(b);
        // Single shifted tail check (`cursor < len`).
        w_local_get(b, 4); w_local_get(b, 3); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 8); w_local_get(b, 3); w_local_get(b, 4); w_i32_sub(b); w_i32_sub(b);
            w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_local_set(b, 8);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i64_load(b, 0);
            w_local_get(b, 8); w_i64_shr_u(b);
            w_local_get(b, 7); w_i64_xor(b); w_local_tee(b, 7);
            w_i64_const(b, 9187201950435737471); w_i64_and(b);
            w_i64_const(b, 9187201950435737471); w_i64_add(b);
            w_local_get(b, 7); w_i64_or(b);
            w_i64_const(b, 9187201950435737471); w_i64_or(b);
            w_i64_const(b, -1); w_i64_xor(b);
            w_i64_const(b, -1); w_local_get(b, 8); w_i64_shr_u(b); w_i64_and(b); w_local_tee(b, 8);
            w_i64_const(b, 0); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_loop(b, WT_VOID);
                    w_local_get(b, 6);
                    w_local_get(b, 4); w_local_get(b, 8); w_i64_ctz(b); w_i32_wrap_i64(b);
                    w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_i64_extend_i32_u(b);
                    w_local_get(b, 5); w_i32_const(b, 4); w_i32_shl(b); w_i64_extend_i32_u(b);
                    w_i64_shl(b);
                    w_i64_const(b, 0);
                    w_local_get(b, 5); w_i32_const(b, 3); w_i32_lt_u(b); w_select(b);
                    w_i64_or(b); w_local_set(b, 6);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
                    w_local_get(b, 8); w_local_get(b, 8); w_i64_const(b, 1); w_i64_sub(b); w_i64_and(b);
                    w_local_tee(b, 8); w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, 0);
                w_end(b);
            w_end(b);
        w_end(b);
        // Record final field end at `len`.
        w_local_get(b, 6);
        w_local_get(b, 3); w_i64_extend_i32_u(b);
        w_local_get(b, 5); w_i32_const(b, 4); w_i32_shl(b); w_i64_extend_i32_u(b);
        w_i64_shl(b);
        w_i64_const(b, 0);
        w_local_get(b, 5); w_i32_const(b, 3); w_i32_lt_u(b); w_select(b);
        w_i64_or(b); w_local_set(b, 6);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 5);
        w_local_get(b, 2); w_i32_le_u(b);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, 48); w_i64_shl(b);
        w_local_get(b, 6); w_i64_or(b);
        wm_set_func_body(wm, rt.fn_split_offsets, 3, 3, 0, b[..]);
    }

    // ASCII substitutions are nonempty and cannot create surrogate
    // pairs at their boundaries. Accumulate expansion in i64 before
    // allocating, then fill the result once. A miss returns the input.
    b.clear();
    // 0 input (i64), 1 table (i32), 2 cursor (i32), 3 end (i32), 4 replacement (i32),
    // 5 length (i32), 6 output (i32), 7 destination (i32), 8 byte (i32), 9 matched (i32),
    // 10 first_match (i32), 11 meta/flag (i32), 12 src_ptr (i32),
    // 13 output length (i64), 14 word (i64), 15 pattern (i64).
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0);
    w_local_tee(b, 5); w_i64_extend_i32_u(b); w_local_set(b, 13);
    w_local_get(b, 2); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 3);
    w_local_get(b, 1); w_i32_load(b, 1024); w_local_tee(b, 11);
    w_if(b, WT_VOID);
        // Single-byte SWAR replacement path (e.g., replaceAll("+", " ")).
        w_local_get(b, 5); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
        w_local_get(b, 11); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 8);
        w_i64_extend_i32_u(b); w_i64_const(b, 72340172838076673); w_i64_mul(b); w_local_set(b, 15);
        // Zero-loop fast check for short strings (1..8 bytes): every nonempty
        // JS string has at least one aligned 8-byte payload word at +8.
        w_local_get(b, 5); w_i32_const(b, 8); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i64_load(b, 8); w_local_get(b, 15); w_i64_xor(b); w_local_tee(b, 14);
            w_i64_const(b, 72340172838076673); w_i64_sub(b);
            w_local_get(b, 14); w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
            w_i64_const(b, -9187201950435737472); w_i64_and(b);
            w_i64_ctz(b); w_i32_wrap_i64(b); w_i32_const(b, 3); w_i32_shr_u(b); w_local_tee(b, 11);
            w_local_get(b, 5); w_i32_ge_u(b);
            w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
            w_local_get(b, 2); w_local_get(b, 11); w_i32_add(b); w_local_set(b, 2);
        w_end(b);
        w_local_get(b, 1); w_local_get(b, 8); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b);
        w_i32_load(b, 0); w_local_tee(b, 4); w_i32_load(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 8); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i64_load(b, 8); w_local_get(b, 15); w_i64_xor(b); w_local_tee(b, 14);
                w_i64_const(b, 72340172838076673); w_i64_sub(b);
                w_local_get(b, 14); w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
                w_i64_const(b, -9187201950435737472); w_i64_and(b); w_local_tee(b, 14);
                w_i64_eqz(b); w_if(b, WT_VOID); big_step(b, 2, 8); w_br(b, 2); w_end(b);
                w_local_get(b, 2); w_local_get(b, 14); w_i64_ctz(b); w_i32_wrap_i64(b);
                w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, 2);
            w_else(b);
                w_local_get(b, 2); w_i32_load8_u(b, 8); w_local_get(b, 8); w_i32_ne(b);
                w_if(b, WT_VOID); big_step(b, 2, 1); w_br(b, 2); w_end(b);
            w_end(b);
            w_local_get(b, 9); w_i32_eqz(b);
            w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 9); w_local_get(b, 2); w_local_set(b, 10); w_end(b);
            w_local_get(b, 13); w_local_get(b, 5); w_i32_const(b, 1); w_i32_sub(b);
            w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, 13);
            big_step(b, 2, 1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 9); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
        w_local_get(b, 13); w_i64_const(b, 2147483639); w_i64_gt_u(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid string length"); w_end(b);
        w_local_get(b, 13); w_i32_wrap_i64(b); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text);
        w_local_tee(b, 6); w_local_get(b, 13); w_i32_wrap_i64(b); w_i32_store(b, 0);
        w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 7);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 2);
        w_local_get(b, 10); w_local_get(b, 2); w_i32_sub(b); w_local_tee(b, 11);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 12);
            w_copy_bytes(b, 7, 12, 11);
            w_local_get(b, 7); w_local_get(b, 11); w_i32_add(b); w_local_set(b, 7);
            w_local_get(b, 10); w_local_set(b, 2);
        w_end(b);
        w_local_get(b, 4); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 12);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 8); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i64_load(b, 8); w_local_tee(b, 14);
                w_local_get(b, 15); w_i64_xor(b); w_local_tee(b, 13);
                w_i64_const(b, 72340172838076673); w_i64_sub(b);
                w_local_get(b, 13); w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
                w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 7); w_local_get(b, 14); w_i64_store(b, 0);
                    big_step(b, 7, 8); big_step(b, 2, 8); w_br(b, 2);
                w_end(b);
            w_end(b);
            w_local_get(b, 2); w_i32_load8_u(b, 8); w_local_tee(b, 11);
            w_local_get(b, 8); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_copy_bytes(b, 7, 12, 5);
                w_local_get(b, 7); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 7);
            w_else(b);
                w_local_get(b, 7); w_local_get(b, 11); w_i32_store8(b, 0); big_step(b, 7, 1);
            w_end(b);
            big_step(b, 2, 1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 6); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
    w_end(b);
    // Multi-byte replacement map: skip clean prefix up to first_match and
    // copy short replacements without memory.copy overhead.
    for pass in 2 {
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_load8_u(b, 8); w_local_tee(b, 8);
            w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b); w_i32_load(b, 0); w_local_tee(b, 4);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_i32_load(b, 0); w_local_set(b, 5);
                if pass == 0 {
                    w_local_get(b, 9); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 9); w_local_get(b, 2); w_local_set(b, 10); w_end(b);
                    w_local_get(b, 13); w_local_get(b, 5); w_i32_const(b, 1); w_i32_sub(b);
                    w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, 13);
                } else {
                    w_local_get(b, 4); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 12);
                    w_copy_bytes(b, 7, 12, 5);
                    w_local_get(b, 7); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 7);
                    w_else(b);
                    w_local_get(b, 7); w_local_get(b, 8); w_i32_store8(b, 0); big_step(b, 7, 1);
                }
            w_end(b);
            big_step(b, 2, 1); w_br(b, 0);
        w_end(b); w_end(b);
        if pass == 0 {
            w_local_get(b, 9); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
            w_local_get(b, 13); w_i64_const(b, 2147483639); w_i64_gt_u(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid string length"); w_end(b);
            w_local_get(b, 13); w_i32_wrap_i64(b); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text);
            w_local_tee(b, 6); w_local_get(b, 13); w_i32_wrap_i64(b); w_i32_store(b, 0);
            w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 7);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 2);
            w_local_get(b, 10); w_local_get(b, 2); w_i32_sub(b); w_local_tee(b, 5);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 12);
                w_copy_bytes(b, 7, 12, 5);
                w_local_get(b, 7); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 7);
                w_local_get(b, 10); w_local_set(b, 2);
            w_end(b);
        }
    }
    w_local_get(b, 6); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_replace_map, 11, 3, 0, b[..]);
}

// rt_str_concat(a_val: i64, b_val: i64) -> i64 (TAG_STR)
fn emit_rt_str_concat(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // params: 0=a, 1=b; locals i32: 2=pa, 3=pb, 4=la, 5=lb, 6=dst, 7=s0, 8=s1
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_local_tee(b, 4);
    w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 1); w_return(b); w_end(b);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_local_tee(b, 5);
    w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    w_local_get(b, 4); w_local_get(b, 5); w_i32_add(b); w_i32_const(b, 8); w_i32_add(b);
    w_call(b, rt.fn_alloc_text); w_local_tee(b, 6);
    w_local_get(b, 4); w_local_get(b, 5); w_i32_add(b); w_i32_store(b, 0);
    w_concat_flags(b);
    w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 7);
    w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 8);
    w_copy_bytes(b, 7, 8, 4);
    w_concat_tail(b, rt);
    w_local_get(b, 6); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_str_concat, 7, 0, 0, b[..]);
}

// Two ASCII texts make an ASCII text. 2 and 3 are the operands, 6 the result.
fn w_concat_flags(b: u8[>..]&) {
    w_local_get(b, 6);
    w_local_get(b, 2); w_i32_load(b, 4); w_local_get(b, 3); w_i32_load(b, 4); w_i32_and(b);
    w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_and(b); w_i32_store(b, 4);
}

// The caller owns a string only after this helper returned successfully.
// Never return either argument directly, even for an empty prefix or suffix.
// The allocation remains a normal flat string and can escape on any read.
fn emit_rt_str_append(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 string, 1 RHS, 2 private flag then prefix pointer, 3..8 as in
    // str_concat, 9 required bytes. Convert before touching the prefix.
    w_is_objlike_local(b, 1);
    w_if(b, WT_VOID); w_local_get(b, 1); w_i32_const(b, 0); w_call(b, rt.fn_to_prim); w_local_set(b, 1); w_end(b);
    w_has_tag_local(b, 1, TAG_SYM);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot convert a Symbol value to a string"); w_end(b);
    w_local_get(b, 1); w_call(b, rt.fn_to_str); w_i32_wrap_i64(b); w_local_tee(b, 3);
    w_i32_load(b, 0); w_local_set(b, 5);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_tee(b, 4);
    w_local_get(b, 5); w_i32_add(b); w_local_tee(b, 9);
    w_i32_const(b, 2147483624); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid string length"); w_call(b, rt.fn_throw_err); w_end(b);
    w_local_get(b, 2); w_local_tee(b, 7);
    w_if(b, WT_VOID);
        // Subtract the collector and string headers from the block size.
        w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_const(b, 8); w_i32_sub(b);
        w_i32_load(b, 0); w_i32_const(b, -8); w_i32_and(b); w_i32_const(b, 16); w_i32_sub(b);
        w_local_get(b, 9); w_i32_ge_u(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 6); w_end(b);
    w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 2);
    w_local_get(b, 6); w_i32_eqz(b);
    w_if(b, WT_VOID);
        // Reserve spare space only for repeated appends. Keep the
        // doubled capacity and both headers within signed Wasm32.
        w_local_get(b, 9); w_local_get(b, 9); w_i32_const(b, 1073741812); w_i32_le_u(b);
        w_local_get(b, 7); w_i32_and(b); w_i32_shl(b); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 6);
        w_i32_const(b, 8); w_i32_add(b);
        w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 4); w_memory_copy(b);
    w_end(b);
    w_local_get(b, 6); w_local_get(b, 9); w_i32_store(b, 0);
    // The cached length no longer holds, even for a prefix grown in place.
    w_concat_flags(b);
    w_concat_tail(b, rt);
    w_local_get(b, 6); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_str_append, 7, 0, 0, b[..]);
}

// Combine validated high and low WTF-8 surrogate triples into a scalar.
fn w_surrogate_pair(b: u8[>..]&, high: i64, low: i64, offset: i64) {
    for i in 2 {
        let ptr = if i == 0 { high } else { low };
        let base = i * offset;
        w_local_get(b, ptr); w_i32_load8_u(b, base + 1); w_i32_const(b, 15); w_i32_and(b); w_i32_const(b, 6); w_i32_shl(b);
        w_local_get(b, ptr); w_i32_load8_u(b, base + 2); w_i32_const(b, 63); w_i32_and(b); w_i32_or(b);
        if i == 0 { w_i32_const(b, 10); w_i32_shl(b); }
    }
    w_i32_or(b); w_i32_const(b, 65536); w_i32_add(b);
}

// Copy the second string (3, length 5) after the first (2, length 4)
// into result 6. The first string may be the output buffer itself.
// Locals 7 and 8 are scratch. The final length is 4 + 5.
fn w_concat_tail(b: u8[>..]&, rt: const RtPlan&) {
    // Strings are canonical WTF-8. At a concatenation boundary two
    // previously lone surrogates can form one four-byte scalar.
    // Reject ASCII suffixes in one byte check before probing the prefix.
    w_local_get(b, 4); w_i32_const(b, 3); w_i32_ge_u(b);
    w_local_get(b, 5); w_i32_const(b, 3); w_i32_ge_u(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_load8_u(b, 8); w_i32_const(b, 237); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 4); w_i32_add(b); w_i32_const(b, 5); w_i32_add(b); w_local_set(b, 7);
            w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 8);
            w_local_get(b, 7); w_i32_load8_u(b, 0); w_i32_const(b, 237); w_i32_eq(b);
            w_local_get(b, 7); w_i32_load8_u(b, 1); w_i32_const(b, 240); w_i32_and(b); w_i32_const(b, 160); w_i32_eq(b); w_i32_and(b);
            w_local_get(b, 8); w_i32_load8_u(b, 1); w_i32_const(b, 240); w_i32_and(b); w_i32_const(b, 176); w_i32_eq(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_local_get(b, 4); w_i32_add(b); w_i32_const(b, 5); w_i32_add(b);
                w_surrogate_pair(b, 7, 8, 0); w_call(b, rt.fn_encode_point); w_drop(b);
                w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 4);
                w_local_get(b, 3); w_i32_const(b, 3); w_i32_add(b); w_local_set(b, 3);
                w_local_get(b, 5); w_i32_const(b, 3); w_i32_sub(b); w_local_set(b, 5);
                w_local_get(b, 6); w_local_get(b, 4); w_local_get(b, 5); w_i32_add(b); w_i32_store(b, 0);
            w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 4); w_i32_add(b); w_local_set(b, 7);
    w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 8);
    w_copy_bytes(b, 7, 8, 5);
}

// rt_str_eq(pa: i32, pb: i32) -> i32 (0/1)
fn emit_rt_str_eq(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // params: 0=pa, 1=pb; locals i32: 2=len, 3=i
    w_local_get(b, 0); w_local_get(b, 1); w_i32_eq(b);
    w_if(b, WT_VOID); w_i32_const(b, 1); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 2);
    w_local_get(b, 1); w_i32_load(b, 0); w_i32_ne(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 2); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, 1); w_return(b); w_end(b);
    // Every JS string has an 8-byte header, so [ptr + len .. ptr + len + 8)
    // is always in bounds for 1 <= len <= 8. Shift out leading header bytes.
    w_local_get(b, 2); w_i32_const(b, 8); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 0);
        w_local_get(b, 1); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 0);
        w_i64_xor(b);
        w_i32_const(b, 8); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
        w_i64_extend_i32_u(b); w_i64_shr_u(b); w_i64_eqz(b); w_return(b);
    w_end(b);
    // Compare 8 bytes per step, then check the overlapping final 8 bytes.
    w_i32_const(b, 0); w_local_set(b, 3);
    w_local_get(b, 2); w_i32_const(b, 8); w_i32_sub(b); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i64_load(b, 8);
        w_local_get(b, 1); w_local_get(b, 3); w_i32_add(b); w_i64_load(b, 8);
        w_i64_ne(b); w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 3);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 8);
    w_local_get(b, 1); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 8);
    w_i64_eq(b);
    wm_set_func_body(wm, rt.fn_str_eq, 2, 0, 0, b[..]);
}

// rt_str_cmp(pa: i32, pb: i32) -> i32 (<0, 0, >0)
fn emit_rt_str_cmp(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // params: 0=pa, 1=pb; locals i32: 2=la, 3=lb, 4=mlen, 5=i, 6=ca, 7=cb
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 2);
    w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 3);
    w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 2); w_local_get(b, 3); w_i32_lt_u(b); w_select(b); w_local_set(b, 4);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 6);
        w_local_get(b, 1); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 7);
        w_local_get(b, 6); w_local_get(b, 7); w_i32_ne(b);
        w_if(b, WT_VOID);
            // Byte order can diverge from UTF-16 at a four-byte scalar
            // versus a BMP character in or above the surrogate range.
            // Count the equal prefix once on this rare path and compare
            // the first mismatching UTF-16 units (including lone halves).
            w_local_get(b, 6); w_i32_const(b, 237); w_i32_ge_u(b);
            w_local_get(b, 7); w_i32_const(b, 237); w_i32_ge_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_local_set(b, 4);
                w_i32_const(b, 0); w_local_set(b, 5);
                w_i32_const(b, 0); w_local_set(b, 3);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 3); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 6);
                    w_local_get(b, 5); w_local_get(b, 6); w_i32_const(b, 192); w_i32_and(b); w_i32_const(b, 128); w_i32_ne(b); w_i32_add(b);
                    w_local_get(b, 6); w_i32_const(b, 240); w_i32_ge_u(b); w_i32_add(b); w_local_set(b, 5);
                    w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3); w_br(b, 0);
                w_end(b); w_end(b);
                w_loop(b, WT_VOID);
                    for i in 2 { w_local_get(b, i); w_local_get(b, 5); w_call(b, rt.fn_utf16_at); w_local_set(b, i+6); }
                    w_local_get(b, 6); w_local_get(b, 7); w_i32_sub(b); w_local_tee(b, 4);
                    w_if(b, WT_VOID); w_local_get(b, 4); w_return(b); w_end(b);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
                    w_local_get(b, 6); w_i32_const(b, -1); w_i32_ne(b); w_br_if(b, 0);
                w_end(b);
                w_i32_const(b, 0); w_return(b);
            w_end(b);
            w_local_get(b, 6); w_local_get(b, 7); w_i32_sub(b); w_return(b);
        w_end(b);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 2); w_local_get(b, 3); w_i32_sub(b);
    wm_set_func_body(wm, rt.fn_str_cmp, 6, 0, 0, b[..]);
}

// rt_str_slice(str_ptr: i32, start: i32, end: i32) -> i64 (TAG_STR)
fn emit_rt_str_slice(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // params: 0=ptr, 1=start, 2=end; local i32: 3=len
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 3);
    w_local_get(b, 1); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_local_get(b, 3); w_local_get(b, 1); w_i32_add(b); w_local_set(b, 1); w_end(b);
    w_local_get(b, 1); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 1); w_end(b);
    w_local_get(b, 1); w_local_get(b, 3); w_i32_gt_s(b);
    w_if(b, WT_VOID); w_local_get(b, 3); w_local_set(b, 1); w_end(b);
    w_local_get(b, 2); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_local_get(b, 3); w_local_get(b, 2); w_i32_add(b); w_local_set(b, 2); w_end(b);
    w_local_get(b, 2); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 2); w_end(b);
    w_local_get(b, 2); w_local_get(b, 3); w_i32_gt_s(b);
    w_if(b, WT_VOID); w_local_get(b, 3); w_local_set(b, 2); w_end(b);
    w_local_get(b, 2); w_local_get(b, 1); w_i32_le_s(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, ""); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 1); w_i32_add(b);
    w_local_get(b, 2); w_local_get(b, 1); w_i32_sub(b);
    w_call(b, rt.fn_str_alloc);
    wm_set_func_body(wm, rt.fn_str_slice, 1, 0, 0, b[..]);
}

// rt_str_index_of(hay_ptr: i32, needle_ptr: i32, from: i32) -> i32 (-1 if not found)
fn emit_rt_str_index_of(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // Byte offsets for internal strings. The public indexOf caller checks
    // ASCII or translates the byte position to a UTF-16 index.
    // 0 haystack, 1 needle, 2 position, 3 last possible start, 4 size,
    // 5 first byte, 6 matched bytes, 7 repeated byte, 8 word/mask.
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 3);
    w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 4);
    w_local_get(b, 2); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 2); w_end(b);
    w_local_get(b, 4); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 2); w_local_get(b, 3); w_i32_lt_u(b); w_select(b);
        w_return(b);
    w_end(b);
    w_local_get(b, 4); w_local_get(b, 3); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    w_local_get(b, 3); w_local_get(b, 4); w_i32_sub(b); w_local_set(b, 3);
    w_local_get(b, 1); w_i32_load8_u(b, 8); w_local_tee(b, 5);
    w_i64_extend_i32_u(b); w_i64_const(b, 72340172838076673); w_i64_mul(b); w_local_set(b, 7);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_gt_u(b); w_br_if(b, 1);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 7); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            // The first zero byte in the XOR is the first candidate.
            // Borrows can set later mask bits, so consume only that one.
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 8);
            w_local_get(b, 7); w_i64_xor(b); w_local_tee(b, 8);
            w_i64_const(b, 72340172838076673); w_i64_sub(b);
            w_local_get(b, 8); w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
            w_i64_const(b, -9187201950435737472); w_i64_and(b); w_local_tee(b, 8);
            w_i64_eqz(b); w_if(b, WT_VOID); big_step(b, 2, 8); w_br(b, 2); w_end(b);
            w_local_get(b, 2); w_local_get(b, 8); w_i64_ctz(b); w_i32_wrap_i64(b);
            w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, 2);
        w_else(b);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8);
            w_local_get(b, 5); w_i32_ne(b);
            w_if(b, WT_VOID); big_step(b, 2, 1); w_br(b, 2); w_end(b);
        w_end(b);
        w_i32_const(b, 1); w_local_set(b, 6);
        w_loop(b, WT_VOID);
            w_local_get(b, 6); w_local_get(b, 4); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 8);
            w_local_get(b, 1); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 8);
            w_i32_ne(b); w_if(b, WT_VOID); big_step(b, 2, 1); w_br(b, 2); w_end(b);
            big_step(b, 6, 1); w_br(b, 0);
        w_end(b);
    w_end(b); w_end(b);
    w_i32_const(b, -1);
    wm_set_func_body(wm, rt.fn_str_index_of, 4, 2, 0, b[..]);
}

// Fast ASCII string helpers for g_intrinsic_dirty == 0 paths. Return 0 on bailout
// so the caller can invoke the full Unicode/generic builtin without re-evaluating args.
fn w_hex_byte(b: u8[>..]&, rt: const RtPlan&, base: i64, off: i64, tmp: i64, out_loc: i64, err_depth: i64) {
    w_local_get(b, base); w_i32_load8_u(b, off);
    w_i32_load8_u(b, rt.hex_digits); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, tmp);
    w_local_get(b, base); w_i32_load8_u(b, off + 1);
    w_i32_load8_u(b, rt.hex_digits); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, out_loc);
    w_i32_or(b); w_i32_const(b, 16); w_i32_ge_u(b); w_br_if(b, err_depth);
    w_local_get(b, tmp); w_i32_const(b, 4); w_i32_shl(b);
    w_local_get(b, out_loc); w_i32_or(b); w_local_set(b, out_loc);
}

fn emit_fast_str_helpers(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    if rt.fn_fast_str_trim >= 0 {
        var b: u8[>..] = [];
        // param 0: val(i64). i32: 1=ptr, 2=len, 3=s, 4=e, 5=ch
        w_has_tag_local(b, 0, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1);
        w_i32_load(b, 0); w_local_tee(b, 2); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
        // Quick clean-edge check: neither first nor last byte is <= 32 or >= 128.
        w_local_get(b, 1); w_i32_load8_u(b, 8); w_local_tee(b, 5);
        w_i32_const(b, 33); w_i32_sub(b); w_i32_const(b, 94); w_i32_le_u(b);
        w_local_get(b, 1); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 7);
        w_i32_const(b, 33); w_i32_sub(b); w_i32_const(b, 94); w_i32_le_u(b); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
        w_i32_const(b, 0); w_local_set(b, 3);
        w_block(b, WT_VOID); // br 0 -> non-ASCII bailout
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 1); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 5);
                w_i32_const(b, 195); w_i32_eq(b); w_br_if(b, 1); // 0xC3 = Latin-1 U+00C0..U+00FF (never whitespace!)
                w_local_get(b, 5); w_i32_const(b, 128); w_i32_ge_u(b); w_br_if(b, 2);
                w_local_get(b, 5); w_i32_const(b, 32); w_i32_eq(b);
                w_local_get(b, 5); w_i32_const(b, 9); w_i32_sub(b); w_i32_const(b, 4); w_i32_le_u(b); w_i32_or(b);
                w_i32_eqz(b); w_br_if(b, 1);
                big_step(b, 3, 1); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 2); w_local_set(b, 4);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 4); w_local_get(b, 3); w_i32_le_u(b); w_br_if(b, 1);
                w_local_get(b, 1); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 7); w_local_tee(b, 5);
                w_i32_const(b, 128); w_i32_ge_u(b);
                w_if(b, WT_VOID);
                    // 2-byte Latin-1 U+00C0..U+00FF (lead byte 0xC3) is never whitespace!
                    w_local_get(b, 4); w_local_get(b, 3); w_i32_sub(b); w_i32_const(b, 2); w_i32_ge_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 1); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 6);
                        w_i32_const(b, 195); w_i32_eq(b); w_br_if(b, 3);
                    w_end(b);
                    w_br(b, 3);
                w_end(b);
                w_local_get(b, 5); w_i32_const(b, 32); w_i32_eq(b);
                w_local_get(b, 5); w_i32_const(b, 9); w_i32_sub(b); w_i32_const(b, 4); w_i32_le_u(b); w_i32_or(b);
                w_i32_eqz(b); w_br_if(b, 1);
                big_step(b, 4, -1); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 3); w_i32_eqz(b); w_local_get(b, 4); w_local_get(b, 2); w_i32_eq(b); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
            w_local_get(b, 1); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 3); w_i32_add(b);
            w_local_get(b, 4); w_local_get(b, 3); w_i32_sub(b);
            w_call(b, rt.fn_str_alloc); w_local_set(b, 0);
            w_local_get(b, 1); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_and(b); w_local_tee(b, 5);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2);
                w_local_get(b, 2); w_i32_load(b, 4); w_local_get(b, 5); w_i32_or(b); w_i32_store(b, 4);
            w_end(b);
            w_local_get(b, 0); w_return(b);
        w_end(b);
        w_i64_const(b, 0);
        wm_set_func_body(wm, rt.fn_fast_str_trim, 5, 0, 0, b[..]);
    }
    if rt.fn_str_trim_utf16_len >= 0 {
        var b: u8[>..] = [];
        // param 0: str_ptr(i32) -> i32 UTF-16 length of trim(str_ptr), or -1 on exotic Unicode edge whitespace.
        // i32 locals: 1=slen, 2=lo, 3=hi, 4=ch, 5=out
        w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
        w_i32_const(b, 0); w_local_set(b, 2);
        w_block(b, WT_VOID); // br 0 -> exotic Unicode bailout
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
                w_i32_const(b, 195); w_i32_eq(b); w_br_if(b, 1);
                w_local_get(b, 4); w_i32_const(b, 128); w_i32_ge_u(b); w_br_if(b, 2);
                w_local_get(b, 4); w_i32_const(b, 32); w_i32_eq(b);
                w_local_get(b, 4); w_i32_const(b, 9); w_i32_sub(b); w_i32_const(b, 4); w_i32_le_u(b); w_i32_or(b);
                w_i32_eqz(b); w_br_if(b, 1);
                big_step(b, 2, 1); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
            w_local_get(b, 1); w_local_set(b, 3);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 2); w_i32_le_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 7); w_local_tee(b, 4);
                w_i32_const(b, 128); w_i32_ge_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 3); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 2); w_i32_ge_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 6);
                        w_i32_const(b, 195); w_i32_eq(b); w_br_if(b, 3);
                    w_end(b);
                    w_br(b, 3);
                w_end(b);
                w_local_get(b, 4); w_i32_const(b, 32); w_i32_eq(b);
                w_local_get(b, 4); w_i32_const(b, 9); w_i32_sub(b); w_i32_const(b, 4); w_i32_le_u(b); w_i32_or(b);
                w_i32_eqz(b); w_br_if(b, 1);
                big_step(b, 3, -1); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 0); w_i32_load(b, 4); w_local_tee(b, 4);
            w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 2); w_i32_sub(b); w_return(b);
            w_end(b);
            w_local_get(b, 4); w_i32_const(b, STR_FLAG_UTF16_LEN); w_i32_and(b);
            w_if(b, WT_VOID);
                // Every stripped leading/trailing byte was 1-byte ASCII (= 1 UTF-16 unit).
                w_local_get(b, 4); w_i32_const(b, 3); w_i32_shr_u(b);
                w_local_get(b, 2); w_i32_sub(b);
                w_local_get(b, 1); w_local_get(b, 3); w_i32_sub(b); w_i32_sub(b);
                w_return(b);
            w_end(b);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
                w_i32_const(b, 128); w_i32_lt_u(b);
                w_if(b, WT_VOID); big_step(b, 5, 1); big_step(b, 2, 1);
                w_else(b);
                    w_local_get(b, 4); w_i32_const(b, 224); w_i32_lt_u(b);
                    w_if(b, WT_VOID); big_step(b, 5, 1); big_step(b, 2, 2);
                    w_else(b);
                        w_local_get(b, 4); w_i32_const(b, 240); w_i32_lt_u(b);
                        w_if(b, WT_VOID); big_step(b, 5, 1); big_step(b, 2, 3);
                        w_else(b); big_step(b, 5, 2); big_step(b, 2, 4);
                        w_end(b);
                    w_end(b);
                w_end(b);
                w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 5); w_return(b);
        w_end(b);
        w_i32_const(b, -1);
        wm_set_func_body(wm, rt.fn_str_trim_utf16_len, 5, 0, 0, b[..]);
    }
    if rt.fn_json_trim_str_utf16_len >= 0 {
        var b: u8[>..] = [];
        // param 0: str_ptr(i32) -> i32 quoted JSON UTF-16 length of trim(str_ptr), or -1 on exotic Unicode edge whitespace.
        // i32 locals: 1=slen, 2=lo, 3=hi, 4=ch, 5=out
        w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i32_const(b, 2); w_return(b); w_end(b);
        w_i32_const(b, 0); w_local_set(b, 2);
        w_block(b, WT_VOID); // br 0 -> exotic Unicode bailout
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
                w_i32_const(b, 195); w_i32_eq(b); w_br_if(b, 1);
                w_local_get(b, 4); w_i32_const(b, 128); w_i32_ge_u(b); w_br_if(b, 2);
                w_local_get(b, 4); w_i32_const(b, 32); w_i32_eq(b);
                w_local_get(b, 4); w_i32_const(b, 9); w_i32_sub(b); w_i32_const(b, 4); w_i32_le_u(b); w_i32_or(b);
                w_i32_eqz(b); w_br_if(b, 1);
                big_step(b, 2, 1); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b);
            w_if(b, WT_VOID); w_i32_const(b, 2); w_return(b); w_end(b);
            w_local_get(b, 1); w_local_set(b, 3);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 2); w_i32_le_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 7); w_local_tee(b, 4);
                w_i32_const(b, 128); w_i32_ge_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 3); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 2); w_i32_ge_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 6);
                        w_i32_const(b, 195); w_i32_eq(b); w_br_if(b, 3);
                    w_end(b);
                    w_br(b, 3);
                w_end(b);
                w_local_get(b, 4); w_i32_const(b, 32); w_i32_eq(b);
                w_local_get(b, 4); w_i32_const(b, 9); w_i32_sub(b); w_i32_const(b, 4); w_i32_le_u(b); w_i32_or(b);
                w_i32_eqz(b); w_br_if(b, 1);
                big_step(b, 3, -1); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 0); w_i32_load(b, 4); w_local_tee(b, 4);
            w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_and(b);
            w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 2); w_i32_add(b); w_return(b);
            w_end(b);
            w_local_get(b, 4); w_i32_const(b, STR_FLAG_UTF16_LEN | STR_FLAG_JSON_CLEAN); w_i32_and(b);
            w_i32_const(b, STR_FLAG_UTF16_LEN | STR_FLAG_JSON_CLEAN); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_i32_const(b, 3); w_i32_shr_u(b);
                w_local_get(b, 2); w_i32_sub(b);
                w_local_get(b, 1); w_local_get(b, 3); w_i32_sub(b); w_i32_sub(b);
                w_i32_const(b, 2); w_i32_add(b); w_return(b);
            w_end(b);
            w_i32_const(b, 2); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
                w_i32_const(b, 128); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 4); w_i32_const(b, 32); w_i32_ge_u(b);
                    w_local_get(b, 4); w_i32_const(b, 34); w_i32_ne(b); w_i32_and(b);
                    w_local_get(b, 4); w_i32_const(b, 92); w_i32_ne(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        big_step(b, 5, 1);
                    w_else(b);
                        w_local_get(b, 4); w_i32_const(b, 34); w_i32_eq(b);
                        w_local_get(b, 4); w_i32_const(b, 92); w_i32_eq(b); w_i32_or(b);
                        w_local_get(b, 4); w_i32_const(b, 8); w_i32_eq(b); w_i32_or(b);
                        w_local_get(b, 4); w_i32_const(b, 9); w_i32_eq(b); w_i32_or(b);
                        w_local_get(b, 4); w_i32_const(b, 10); w_i32_eq(b); w_i32_or(b);
                        w_local_get(b, 4); w_i32_const(b, 12); w_i32_eq(b); w_i32_or(b);
                        w_local_get(b, 4); w_i32_const(b, 13); w_i32_eq(b); w_i32_or(b);
                        w_if(b, WT_VOID); big_step(b, 5, 2); w_else(b); big_step(b, 5, 6); w_end(b);
                    w_end(b);
                    big_step(b, 2, 1);
                w_else(b);
                    w_local_get(b, 4); w_i32_const(b, 224); w_i32_lt_u(b);
                    w_if(b, WT_VOID); big_step(b, 5, 1); big_step(b, 2, 2);
                    w_else(b);
                        w_local_get(b, 4); w_i32_const(b, 240); w_i32_lt_u(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 4); w_i32_const(b, 237); w_i32_eq(b);
                            w_local_get(b, 2); w_i32_const(b, 2); w_i32_add(b); w_local_get(b, 3); w_i32_lt_u(b); w_i32_and(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 9);
                                w_i32_const(b, 160); w_i32_ge_u(b);
                                w_if(b, WT_VOID); big_step(b, 5, 6); w_else(b); big_step(b, 5, 1); w_end(b);
                            w_else(b);
                                big_step(b, 5, 1);
                            w_end(b);
                            big_step(b, 2, 3);
                        w_else(b);
                            big_step(b, 5, 2); big_step(b, 2, 4);
                        w_end(b);
                    w_end(b);
                w_end(b);
                w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 5); w_return(b);
        w_end(b);
        w_i32_const(b, -1);
        wm_set_func_body(wm, rt.fn_json_trim_str_utf16_len, 5, 0, 0, b[..]);
    }
    if rt.fn_fast_decode_uri >= 0 {
        var b: u8[>..] = [];
        // params: 0=val(i64), 1=plus(i32). i32: 2=ptr, 3=len, 4=i, 5=ch, 6=first_plus, 7=out
        w_has_tag_local(b, 0, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2);
        w_i32_load(b, 0); w_local_set(b, 3);
        w_i32_const(b, -1); w_local_set(b, 6);
        w_i32_const(b, 0); w_local_set(b, 4);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 2); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 5);
            w_i32_const(b, 37); w_i32_eq(b);
            w_if(b, WT_VOID);
                // Found '%'. If plus mode, check if '+' appears at or after i too.
                w_local_get(b, 1); w_local_get(b, 6); w_i32_const(b, 0); w_i32_lt_s(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, 7); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                        w_local_get(b, 2); w_local_get(b, 7); w_i32_add(b); w_i32_load8_u(b, 8);
                        w_i32_const(b, 43); w_i32_eq(b);
                        w_if(b, WT_VOID); w_local_get(b, 7); w_local_set(b, 6); w_br(b, 2); w_end(b);
                        big_step(b, 7, 1); w_br(b, 0);
                    w_end(b); w_end(b);
                w_end(b);
                w_local_get(b, 6); w_i32_const(b, 0); w_i32_lt_s(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 2); w_i32_const(b, BI_DECODE_URI_COMP); w_call(b, rt.fn_uri); w_return(b);
                w_end(b);
                w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 7);
                w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_memory_copy(b);
                w_local_get(b, 6); w_local_set(b, 4);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 4); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 7); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 8);
                    w_i32_const(b, 43); w_i32_eq(b);
                    w_if(b, WT_VOID); w_local_get(b, 7); w_local_get(b, 4); w_i32_add(b); w_i32_const(b, 32); w_i32_store8(b, 8); w_end(b);
                    big_step(b, 4, 1); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 7); w_i32_const(b, BI_DECODE_URI_COMP); w_call(b, rt.fn_uri); w_return(b);
            w_end(b);
            w_local_get(b, 1); w_local_get(b, 5); w_i32_const(b, 43); w_i32_eq(b); w_i32_and(b);
            w_local_get(b, 6); w_i32_const(b, 0); w_i32_lt_s(b); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 4); w_local_set(b, 6); w_end(b);
            big_step(b, 4, 1); w_br(b, 0);
        w_end(b); w_end(b);
        // No '%': return original string untouched if no '+', else single-pass '+' -> ' '.
        w_local_get(b, 6); w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 7);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_memory_copy(b);
        w_local_get(b, 6); w_local_set(b, 4);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 7); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 8);
            w_i32_const(b, 43); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 7); w_local_get(b, 4); w_i32_add(b); w_i32_const(b, 32); w_i32_store8(b, 8); w_end(b);
            big_step(b, 4, 1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 7); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
        wm_set_func_body(wm, rt.fn_fast_decode_uri, 6, 0, 0, b[..]);
    }
    if rt.fn_decode_uri_range >= 0 {
        // Fast single-pass UTF-8 percent-decoder over an ASCII slice `[start .. start+len)` of `str_ptr`.
        // params: 0=str_ptr(i32), 1=start(i32), 2=len(i32), 3=plus(i32) -> TAG_STR i64.
        // i32 locals: 4=p, 5=end, 6=out, 7=ch, 8=b0, 9=b1, 10=b2, 11=b3, 12=tmp, 13=tlab_hdr, 14=non_ascii; i64 locals: 15=w0, 16=w1, 17=t
        ensure_hex_digits(wm, rt);
        var b: u8[>..] = [];
        w_local_get(b, 2); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_push_static_str(b, wm, rt, m, ""); w_return(b);
        w_end(b);
        // Ultra-fast SWAR check for 1..8 byte slices (e.g. query keys "q", "tag", "limit" & short values):
        // if no '%' (0x25) and (plus==0 || no '+' (0x2B)), tail-call fn_str_alloc directly (hits static pool!).
        w_local_get(b, 2); w_i32_const(b, 8); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 1); w_i32_add(b); w_local_get(b, 2); w_i32_add(b);
            w_i64_load(b, 0);
            w_i32_const(b, 8); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
            w_i64_extend_i32_u(b); w_i64_shr_u(b); w_local_tee(b, 15);
            // Check for '%' (0x2525252525252525 = 2676586395008836901). Leading zero bytes in unused lanes != 0x25!
            w_i64_const(b, 2676586395008836901); w_i64_xor(b); w_local_tee(b, 16);
            w_i64_const(b, 72340172838076673); w_i64_sub(b);
            w_local_get(b, 16); w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
            w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_eqz(b);
            w_if(b, WT_VOID);
                // No '%'. If plus == 0 or no '+' (0x2B2B2B2B2B2B2B2B = 3110627432037296939), allocate directly!
                w_local_get(b, 3); w_i32_eqz(b);
                w_if(b, WT_I32); w_i32_const(b, 1);
                w_else(b);
                    w_local_get(b, 15); w_i64_const(b, 3110627432037296939); w_i64_xor(b); w_local_tee(b, 16);
                    w_i64_const(b, 9187201950435737471); w_i64_and(b);
                    w_i64_const(b, 9187201950435737471); w_i64_add(b);
                    w_local_get(b, 16); w_i64_or(b);
                    w_i64_const(b, 9187201950435737471); w_i64_or(b);
                    w_i64_const(b, -1); w_i64_xor(b); w_local_tee(b, 16); w_i64_eqz(b);
                w_end(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 1); w_i32_add(b);
                    w_local_get(b, 2); w_return_call(b, rt.fn_str_alloc);
                w_end(b);
                // Zero '%' and '+' IS present in 1..8B slice: decode all '+' -> ' ' in 1 SWAR op directly into TLAB!
                if rt.gc_idx > 0 {
                    w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, 13); w_i32_sub(b);
                    w_i32_const(b, 24); w_i32_ge_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 13); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
                        w_local_get(b, 13); w_i64_const(b, 24); w_i64_store(b, 0);
                        w_local_get(b, 13); w_local_get(b, 2); w_i64_extend_i32_u(b);
                        w_local_get(b, 0); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
                        w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_or(b); w_i64_store(b, 8);
                        w_local_get(b, 13);
                        w_local_get(b, 15);
                        w_local_get(b, 16); w_i64_const(b, 7); w_i64_shr_u(b); w_i64_const(b, 11); w_i64_mul(b);
                        w_i64_xor(b); w_i64_store(b, 16);
                        w_gc_idx_const(b, rt, 13, 24, 9);
                        w_local_get(b, 13); w_i32_const(b, 8); w_i32_add(b);
                        w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
                    w_end(b);
                }
            w_end(b);
        w_else(b);
            // Ultra-fast 9..16B no-'%' SWAR '+' -> ' ' Direct-TLAB path (e.g. "green+tea")!
            if rt.gc_idx > 0 {
                w_local_get(b, 2); w_i32_const(b, 16); w_i32_le_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 1); w_i32_add(b); w_i64_load(b, 8); w_local_set(b, 15);
                    w_local_get(b, 0); w_local_get(b, 1); w_i32_add(b); w_local_get(b, 2); w_i32_add(b);
                    w_i64_load(b, 0);
                    w_i32_const(b, 16); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
                    w_i64_extend_i32_u(b); w_i64_shr_u(b); w_local_set(b, 16);
                    // Check neither w0 (15) nor w1 (16) contains '%' (0x25).
                    w_local_get(b, 15); w_i64_const(b, 2676586395008836901); w_i64_xor(b); w_local_tee(b, 17);
                    w_i64_const(b, 72340172838076673); w_i64_sub(b);
                    w_local_get(b, 17); w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
                    w_local_get(b, 16); w_i64_const(b, 2676586395008836901); w_i64_xor(b); w_local_tee(b, 17);
                    w_i64_const(b, 72340172838076673); w_i64_sub(b);
                    w_local_get(b, 17); w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
                    w_i64_or(b); w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_eqz(b);
                    w_if(b, WT_VOID);
                        w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, 13); w_i32_sub(b);
                        w_i32_const(b, 32); w_i32_ge_u(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 3);
                            w_if(b, WT_VOID);
                                w_local_get(b, 15); w_i64_const(b, 3110627432037296939); w_i64_xor(b); w_local_tee(b, 17);
                                w_i64_const(b, 9187201950435737471); w_i64_and(b);
                                w_i64_const(b, 9187201950435737471); w_i64_add(b);
                                w_local_get(b, 17); w_i64_or(b);
                                w_i64_const(b, 9187201950435737471); w_i64_or(b);
                                w_i64_const(b, -1); w_i64_xor(b);
                                w_i64_const(b, 7); w_i64_shr_u(b); w_i64_const(b, 11); w_i64_mul(b);
                                w_local_get(b, 15); w_i64_xor(b); w_local_set(b, 15);
                                w_local_get(b, 16); w_i64_const(b, 3110627432037296939); w_i64_xor(b); w_local_tee(b, 17);
                                w_i64_const(b, 9187201950435737471); w_i64_and(b);
                                w_i64_const(b, 9187201950435737471); w_i64_add(b);
                                w_local_get(b, 17); w_i64_or(b);
                                w_i64_const(b, 9187201950435737471); w_i64_or(b);
                                w_i64_const(b, -1); w_i64_xor(b);
                                w_i64_const(b, 7); w_i64_shr_u(b); w_i64_const(b, 11); w_i64_mul(b);
                                w_local_get(b, 16); w_i64_xor(b); w_local_set(b, 16);
                            w_end(b);
                            w_local_get(b, 13); w_i32_const(b, 32); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
                            w_local_get(b, 13); w_i64_const(b, 32); w_i64_store(b, 0);
                            w_local_get(b, 13); w_local_get(b, 2); w_i64_extend_i32_u(b);
                            w_local_get(b, 0); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
                            w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_or(b); w_i64_store(b, 8);
                            w_local_get(b, 13); w_local_get(b, 15); w_i64_store(b, 16);
                            w_local_get(b, 13); w_local_get(b, 16); w_i64_store(b, 24);
                            w_gc_idx_const(b, rt, 13, 32, 9);
                            w_local_get(b, 13); w_i32_const(b, 8); w_i32_add(b);
                            w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
                        w_end(b);
                    w_end(b);
                w_end(b);
            }
        w_end(b);
        w_local_get(b, 2); w_i32_const(b, 240); w_i32_gt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 1); w_i32_add(b);
            w_local_get(b, 2); w_call(b, rt.fn_str_alloc);
            w_local_get(b, 3); w_call(b, rt.fn_fast_decode_uri); w_return(b);
        w_end(b);
        w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 1); w_i32_add(b); w_local_tee(b, 4);
        w_local_get(b, 2); w_i32_add(b); w_local_set(b, 5);
        w_local_get(b, 0); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b); w_i32_eqz(b); w_local_set(b, 14);
        if rt.gc_idx > 0 {
            // Decode directly into active TLAB when >= len + 24 bytes remain (zero MEM_TMP_BUF double-copy!).
            w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, 13); w_i32_sub(b);
            w_local_get(b, 2); w_i32_const(b, 24); w_i32_add(b); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 13); w_i32_const(b, 16); w_i32_add(b); w_local_set(b, 6);
            w_else(b);
                w_i32_const(b, 0); w_local_set(b, 13);
                w_i32_const(b, MEM_TMP_BUF); w_local_set(b, 6);
            w_end(b);
        } else {
            w_i32_const(b, 0); w_local_set(b, 13);
            w_i32_const(b, MEM_TMP_BUF); w_local_set(b, 6);
        }
        w_block(b, WT_VOID); // br 0 = URIError
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                // Tight inner loop for ordinary bytes & '+' -> ' ' (ZERO w_if!).
                w_block(b, WT_VOID);
                    w_loop(b, WT_VOID);
                        w_local_get(b, 4); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 3);
                        w_local_get(b, 4); w_i32_load8_u(b, 0); w_local_tee(b, 7);
                        w_i32_const(b, 37); w_i32_eq(b); w_br_if(b, 1);
                        w_local_get(b, 6);
                        w_i32_const(b, 32); w_local_get(b, 7);
                        w_local_get(b, 3); w_local_get(b, 7); w_i32_const(b, 43); w_i32_eq(b); w_i32_and(b);
                        w_select(b); w_i32_store8(b, 0);
                        big_step(b, 6, 1); big_step(b, 4, 1); w_br(b, 0);
                    w_end(b);
                w_end(b);
                // Saw '%' at `p` (local 4): depth 0 = outer loop, 1 = done, 2 = URIError.
                w_local_get(b, 4); w_i32_const(b, 3); w_i32_add(b); w_local_get(b, 5); w_i32_gt_u(b); w_br_if(b, 2);
                w_hex_byte(b, rt, 4, 1, 12, 8, 2);
                // 1-byte ASCII (< 0x80)
                w_local_get(b, 8); w_i32_const(b, 128); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 6); w_local_get(b, 8); w_i32_store8(b, 0);
                    big_step(b, 6, 1); big_step(b, 4, 3); w_br(b, 1);
                w_end(b);
                // 2-byte UTF-8 (0xC2..0xDF)
                w_local_get(b, 8); w_i32_const(b, 194); w_i32_sub(b); w_i32_const(b, 29); w_i32_le_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 4); w_i32_const(b, 6); w_i32_add(b); w_local_get(b, 5); w_i32_gt_u(b); w_br_if(b, 3);
                    w_local_get(b, 4); w_i32_load8_u(b, 3); w_i32_const(b, 37); w_i32_ne(b); w_br_if(b, 3);
                    w_hex_byte(b, rt, 4, 4, 12, 9, 3);
                    w_local_get(b, 9); w_i32_const(b, 192); w_i32_and(b); w_i32_const(b, 128); w_i32_ne(b); w_br_if(b, 3);
                    w_local_get(b, 6); w_local_get(b, 8); w_i32_store8(b, 0);
                    w_local_get(b, 6); w_local_get(b, 9); w_i32_store8(b, 1);
                    w_i32_const(b, 1); w_local_set(b, 14);
                    big_step(b, 6, 2); big_step(b, 4, 6); w_br(b, 1);
                w_end(b);
                // 3-byte UTF-8 (0xE0..0xEF, rejecting overlong E0 <A0 and surrogates ED >=A0)
                w_local_get(b, 8); w_i32_const(b, 224); w_i32_sub(b); w_i32_const(b, 15); w_i32_le_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 4); w_i32_const(b, 9); w_i32_add(b); w_local_get(b, 5); w_i32_gt_u(b); w_br_if(b, 3);
                    w_local_get(b, 4); w_i32_load8_u(b, 3); w_i32_const(b, 37); w_i32_ne(b);
                    w_local_get(b, 4); w_i32_load8_u(b, 6); w_i32_const(b, 37); w_i32_ne(b); w_i32_or(b); w_br_if(b, 3);
                    w_hex_byte(b, rt, 4, 4, 12, 9, 3);
                    w_hex_byte(b, rt, 4, 7, 12, 10, 3);
                    w_local_get(b, 9); w_i32_const(b, 192); w_i32_and(b); w_i32_const(b, 128); w_i32_ne(b);
                    w_local_get(b, 10); w_i32_const(b, 192); w_i32_and(b); w_i32_const(b, 128); w_i32_ne(b); w_i32_or(b); w_br_if(b, 3);
                    w_local_get(b, 8); w_i32_const(b, 224); w_i32_eq(b);
                    w_local_get(b, 9); w_i32_const(b, 160); w_i32_lt_u(b); w_i32_and(b); w_br_if(b, 3);
                    w_local_get(b, 8); w_i32_const(b, 237); w_i32_eq(b);
                    w_local_get(b, 9); w_i32_const(b, 160); w_i32_ge_u(b); w_i32_and(b); w_br_if(b, 3);
                    w_local_get(b, 6); w_local_get(b, 8); w_i32_store8(b, 0);
                    w_local_get(b, 6); w_local_get(b, 9); w_i32_store8(b, 1);
                    w_local_get(b, 6); w_local_get(b, 10); w_i32_store8(b, 2);
                    w_i32_const(b, 1); w_local_set(b, 14);
                    big_step(b, 6, 3); big_step(b, 4, 9); w_br(b, 1);
                w_end(b);
                // 4-byte UTF-8 (0xF0..0xF4, rejecting overlong F0 <90 and >10FFFF F4 >=90)
                w_local_get(b, 8); w_i32_const(b, 240); w_i32_sub(b); w_i32_const(b, 4); w_i32_le_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 4); w_i32_const(b, 12); w_i32_add(b); w_local_get(b, 5); w_i32_gt_u(b); w_br_if(b, 3);
                    w_local_get(b, 4); w_i32_load8_u(b, 3); w_i32_const(b, 37); w_i32_ne(b);
                    w_local_get(b, 4); w_i32_load8_u(b, 6); w_i32_const(b, 37); w_i32_ne(b); w_i32_or(b);
                    w_local_get(b, 4); w_i32_load8_u(b, 9); w_i32_const(b, 37); w_i32_ne(b); w_i32_or(b); w_br_if(b, 3);
                    w_hex_byte(b, rt, 4, 4, 12, 9, 3);
                    w_hex_byte(b, rt, 4, 7, 12, 10, 3);
                    w_hex_byte(b, rt, 4, 10, 12, 11, 3);
                    w_local_get(b, 9); w_i32_const(b, 192); w_i32_and(b); w_i32_const(b, 128); w_i32_ne(b);
                    w_local_get(b, 10); w_i32_const(b, 192); w_i32_and(b); w_i32_const(b, 128); w_i32_ne(b); w_i32_or(b);
                    w_local_get(b, 11); w_i32_const(b, 192); w_i32_and(b); w_i32_const(b, 128); w_i32_ne(b); w_i32_or(b); w_br_if(b, 3);
                    w_local_get(b, 8); w_i32_const(b, 240); w_i32_eq(b);
                    w_local_get(b, 9); w_i32_const(b, 144); w_i32_lt_u(b); w_i32_and(b); w_br_if(b, 3);
                    w_local_get(b, 8); w_i32_const(b, 244); w_i32_eq(b);
                    w_local_get(b, 9); w_i32_const(b, 144); w_i32_ge_u(b); w_i32_and(b); w_br_if(b, 3);
                    w_local_get(b, 6); w_local_get(b, 8); w_i32_store8(b, 0);
                    w_local_get(b, 6); w_local_get(b, 9); w_i32_store8(b, 1);
                    w_local_get(b, 6); w_local_get(b, 10); w_i32_store8(b, 2);
                    w_local_get(b, 6); w_local_get(b, 11); w_i32_store8(b, 3);
                    w_i32_const(b, 1); w_local_set(b, 14);
                    big_step(b, 6, 4); big_step(b, 4, 12); w_br(b, 1);
                w_end(b);
                w_br(b, 2); // invalid UTF-8 lead byte -> URIError
            w_end(b); w_end(b);
            if rt.gc_idx > 0 {
                w_local_get(b, 13);
                w_if(b, WT_VOID);
                    w_local_get(b, 6); w_local_get(b, 13); w_i32_sub(b); w_i32_const(b, 16); w_i32_sub(b); w_local_tee(b, 7);
                    w_i32_eqz(b);
                    w_if(b, WT_VOID);
                        w_push_static_str(b, wm, rt, m, ""); w_return(b);
                    w_end(b);
                    w_local_get(b, 7); w_i32_const(b, 23); w_i32_add(b); w_i32_const(b, -8); w_i32_and(b); w_local_set(b, 8);
                    w_local_get(b, 6); w_i64_const(b, 0); w_i64_store(b, 0);
                    w_local_get(b, 13); w_local_get(b, 8); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
                    w_local_get(b, 13); w_local_get(b, 8); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                    w_local_get(b, 13); w_local_get(b, 7); w_i64_extend_i32_u(b);
                    w_i64_const(b, 0); w_i64_const(b, STR_FLAG_ASCII << 32); w_local_get(b, 14); w_select(b);
                    w_i64_or(b); w_i64_store(b, 8);
                    // Size <= 256B guaranteed (len <= 240): 1-check 256B boundary crossing skip!
                    w_local_get(b, 13); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 255); w_i32_and(b);
                    w_local_get(b, 8); w_i32_add(b); w_i32_const(b, 256); w_i32_ge_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 13); w_i32_const(b, 255); w_i32_add(b); w_i32_const(b, 8); w_i32_shr_u(b); w_local_tee(b, 9);
                        w_i32_const(b, GC_IDX_BUCKETS); w_i32_lt_u(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 9); w_i32_const(b, 2); w_i32_shl(b);
                            w_local_get(b, 13); w_i32_store(b, rt.gc_idx);
                        w_end(b);
                    w_end(b);
                    w_local_get(b, 13); w_i32_const(b, 8); w_i32_add(b);
                    w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
                w_end(b);
            }
            w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 6); w_i32_const(b, MEM_TMP_BUF); w_i32_sub(b);
            w_call(b, rt.fn_str_alloc); w_return(b);
        w_end(b);
        if rt.gc_idx > 0 && rt.g_run_dirty >= 0 {
            w_local_get(b, 13);
            w_if(b, WT_VOID); w_i32_const(b, 1); w_global_set(b, rt.g_run_dirty); w_end(b);
        }
        w_i32_const(b, 5); w_push_static_str(b, wm, rt, m, "URI malformed"); w_call(b, rt.fn_throw_err);
        w_i64_const(b, JS_UNDEF);
        wm_set_func_body(wm, rt.fn_decode_uri_range, 11, 3, 0, b[..]);
    }
    if rt.fn_trim_lower_range >= 0 {
        // Fused single-pass trim + toLowerCase on an already-verified ASCII slice `[start..start+len)` of `str_ptr`.
        // params: 0=str_ptr(i32), 1=start(i32), 2=len(i32) -> TAG_STR i64.
        // i32 locals: 3=base, 4=i, 5=ch, 6=out; i64 local: 7=word
        var b: u8[>..] = [];
        w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 1); w_i32_add(b); w_local_set(b, 3);
        // Trim leading ASCII whitespace (`' '` or `\t..\r`).
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 3); w_i32_load8_u(b, 0); w_local_tee(b, 5);
            w_i32_const(b, 32); w_i32_eq(b);
            w_local_get(b, 5); w_i32_const(b, 9); w_i32_sub(b); w_i32_const(b, 4); w_i32_le_u(b); w_i32_or(b);
            w_i32_eqz(b); w_br_if(b, 1);
            big_step(b, 3, 1); big_step(b, 2, -1); w_br(b, 0);
        w_end(b); w_end(b);
        // Trim trailing ASCII whitespace.
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_add(b); w_i32_const(b, 1); w_i32_sub(b); w_i32_load8_u(b, 0); w_local_tee(b, 5);
            w_i32_const(b, 32); w_i32_eq(b);
            w_local_get(b, 5); w_i32_const(b, 9); w_i32_sub(b); w_i32_const(b, 4); w_i32_le_u(b); w_i32_or(b);
            w_i32_eqz(b); w_br_if(b, 1);
            big_step(b, 2, -1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 2); w_i32_eqz(b);
        w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, ""); w_return(b); w_end(b);
        // Zero-w_if scan for uppercase A-Z.
        w_i32_const(b, 0); w_local_set(b, 4);
        w_block(b, WT_VOID); // br 0 -> found uppercase
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 4); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 2); w_i32_gt_u(b); w_br_if(b, 1);
                w_local_get(b, 3); w_local_get(b, 4); w_i32_add(b); w_i64_load(b, 0); w_local_tee(b, 7);
                w_i64_const(b, 4557430888798830399); w_i64_add(b);
                w_local_get(b, 7); w_i64_const(b, 2676586395008836901); w_i64_add(b);
                w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
                w_i64_const(b, -9187201950435737472); w_i64_and(b);
                w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, 2);
                big_step(b, 4, 8); w_br(b, 0);
            w_end(b); w_end(b);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 4); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 3); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 0);
                w_i32_const(b, 65); w_i32_sub(b); w_i32_const(b, 25); w_i32_le_u(b); w_br_if(b, 2);
                big_step(b, 4, 1); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 3); w_local_get(b, 2); w_call(b, rt.fn_str_alloc);
            w_local_tee(b, 7); w_i32_wrap_i64(b); w_i32_const(b, STR_FLAG_ASCII); w_i32_store(b, 4);
            w_local_get(b, 7); w_return(b);
        w_end(b);
        // Lowercase into MEM_TMP_BUF -> fn_str_alloc when <= 256B, else fn_alloc.
        w_local_get(b, 2); w_i32_const(b, 256); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4);
            w_if(b, WT_VOID);
                w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 3); w_local_get(b, 4); w_memory_copy(b);
            w_end(b);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 4); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 3); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 0); w_local_set(b, 5);
                w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 4); w_i32_add(b);
                w_local_get(b, 5); w_i32_const(b, 32); w_i32_or(b);
                w_local_get(b, 5);
                w_local_get(b, 5); w_i32_const(b, 65); w_i32_sub(b); w_i32_const(b, 25); w_i32_le_u(b);
                w_select(b); w_i32_store8(b, 0);
                big_step(b, 4, 1); w_br(b, 0);
            w_end(b); w_end(b);
            w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 2); w_call(b, rt.fn_str_alloc);
            w_local_tee(b, 7); w_i32_wrap_i64(b); w_i32_const(b, STR_FLAG_ASCII); w_i32_store(b, 4);
            w_local_get(b, 7); w_return(b);
        w_end(b);
        w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 6);
        w_local_get(b, 2); w_i32_store(b, 0);
        w_local_get(b, 6); w_i32_const(b, STR_FLAG_ASCII); w_i32_store(b, 4);
        w_local_get(b, 4);
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 3); w_local_get(b, 4); w_memory_copy(b);
        w_end(b);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 3); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 0); w_local_set(b, 5);
            w_local_get(b, 6); w_local_get(b, 4); w_i32_add(b);
            w_local_get(b, 5); w_i32_const(b, 32); w_i32_or(b);
            w_local_get(b, 5);
            w_local_get(b, 5); w_i32_const(b, 65); w_i32_sub(b); w_i32_const(b, 25); w_i32_le_u(b);
            w_select(b); w_i32_store8(b, 8);
            big_step(b, 4, 1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 6); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
        wm_set_func_body(wm, rt.fn_trim_lower_range, 4, 1, 0, b[..]);
    }
}

fn emit_sb_helpers(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    if rt.fn_sb_init < 0 { return; }
    // 1. fn_sb_init() -> i32
    {
        var b: u8[>..] = [];
        // local 0: p (i32)
        w_global_get(b, rt.g_sb_busy); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_global_set(b, rt.g_sb_busy);
            w_i32_const(b, rt.str_scratch); w_local_tee(b, 0); w_i32_const(b, 0); w_i32_store(b, 0);
            w_local_get(b, 0); w_i32_const(b, STR_SCRATCH_BYTES - 8); w_i32_store(b, 4);
            w_local_get(b, 0); w_return(b);
        w_end(b);
        w_i32_const(b, 264); w_call(b, rt.fn_alloc); w_local_tee(b, 0);
        w_i32_const(b, 0); w_i32_store(b, 0);
        w_local_get(b, 0); w_i32_const(b, 256); w_i32_store(b, 4);
        w_local_get(b, 0);
        wm_set_func_body(wm, rt.fn_sb_init, 1, 0, 0, b[..]);
    }
    // 2. fn_sb_grow(0: sb i32, 1: need i32) -> i32
    {
        var b: u8[>..] = [];
        // i32 locals: 2=len, 3=cap, 4=req, 5=new_sb
        // Spill speculative Direct-TLAB SB (`g_run_ptr + 8`) into `str_scratch` before any allocation/GC!
        if rt.gc_idx > 0 && rt.str_scratch > 0 {
            w_local_get(b, 0); w_global_get(b, rt.g_run_ptr); w_i32_const(b, 8); w_i32_add(b); w_i32_eq(b);
            w_if(b, WT_VOID);
                if rt.g_run_dirty >= 0 { w_i32_const(b, 1); w_global_set(b, rt.g_run_dirty); }
                w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 2);
                w_i32_const(b, 1); w_global_set(b, rt.g_sb_busy);
                w_i32_const(b, rt.str_scratch); w_local_get(b, 0);
                w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_memory_copy(b);
                w_i32_const(b, rt.str_scratch); w_local_tee(b, 0);
                w_i32_const(b, STR_SCRATCH_BYTES - 8); w_i32_store(b, 4);
            w_end(b);
        }
        w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 2);
        w_local_get(b, 1); w_i32_add(b); w_local_tee(b, 4);
        w_local_get(b, 0); w_i32_load(b, 4); w_local_tee(b, 3); w_i32_le_u(b);
        w_local_get(b, 4); w_local_get(b, 2); w_i32_ge_u(b); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
        w_local_get(b, 4); w_local_get(b, 2); w_i32_lt_u(b);
        w_local_get(b, 4); w_i32_const(b, 2147483639); w_i32_gt_u(b); w_i32_or(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid string length"); w_end(b);
        // new_cap = max(req, cap * 2)
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_shl(b);
        w_local_get(b, 4);
        w_local_get(b, 3); w_i32_const(b, 1073741819); w_i32_le_u(b);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_shl(b); w_local_get(b, 4); w_i32_ge_u(b); w_i32_and(b);
        w_select(b); w_local_set(b, 3);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 5);
        w_local_get(b, 2); w_i32_store(b, 0);
        w_local_get(b, 5); w_local_get(b, 3); w_i32_store(b, 4);
        w_local_get(b, 2);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_i32_const(b, 8); w_i32_add(b);
            w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b);
            w_local_get(b, 2); w_memory_copy(b);
        w_end(b);
        w_local_get(b, 0); w_i32_const(b, rt.str_scratch); w_i32_eq(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_sb_busy); w_end(b);
        w_local_get(b, 5);
        wm_set_func_body(wm, rt.fn_sb_grow, 4, 0, 0, b[..]);
    }
    // 3. fn_sb_push_bytes(0: sb i32, 1: src i32, 2: slen i32) -> i32
    {
        var b: u8[>..] = [];
        // i32 locals: 3=len, 4=dst, 5=b1, 6=b2, 7=cp
        w_local_get(b, 2); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
        w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 3);
        w_local_get(b, 2); w_i32_add(b); w_local_tee(b, 4);
        w_local_get(b, 0); w_i32_load(b, 4); w_i32_gt_u(b);
        w_local_get(b, 4); w_local_get(b, 3); w_i32_lt_u(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 2); w_call(b, rt.fn_sb_grow); w_local_set(b, 0);
        w_end(b);
        w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 3); w_i32_add(b); w_local_set(b, 4);
        // WTF-8 boundary merge: trailing high surrogate (ED A0..AF xx) + leading low surrogate (ED B0..BF xx) -> 4-byte UTF-8!
        w_local_get(b, 3); w_i32_const(b, 3); w_i32_ge_u(b);
        w_local_get(b, 2); w_i32_const(b, 3); w_i32_ge_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_load8_u(b, 0); w_i32_const(b, 0xED); w_i32_eq(b);
            w_local_get(b, 4); w_i32_const(b, 3); w_i32_sub(b); w_i32_load8_u(b, 0); w_i32_const(b, 0xED); w_i32_eq(b);
            w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_i32_const(b, 2); w_i32_sub(b); w_i32_load8_u(b, 0); w_local_tee(b, 5);
                w_i32_const(b, 0xF0); w_i32_and(b); w_i32_const(b, 0xA0); w_i32_eq(b);
                w_local_get(b, 1); w_i32_load8_u(b, 1); w_local_tee(b, 6);
                w_i32_const(b, 0xF0); w_i32_and(b); w_i32_const(b, 0xB0); w_i32_eq(b);
                w_i32_and(b);
                w_if(b, WT_VOID);
                    // cp = 0x10000 + ((((b1 & 0x0F) << 6) | (sb[len-1] & 0x3F)) << 10) + (((s1 & 0x0F) << 6) | (src[2] & 0x3F))
                    w_i32_const(b, 0x10000);
                    w_local_get(b, 5); w_i32_const(b, 0x0F); w_i32_and(b); w_i32_const(b, 6); w_i32_shl(b);
                    w_local_get(b, 4); w_i32_const(b, 1); w_i32_sub(b); w_i32_load8_u(b, 0); w_i32_const(b, 0x3F); w_i32_and(b);
                    w_i32_or(b); w_i32_const(b, 10); w_i32_shl(b); w_i32_add(b);
                    w_local_get(b, 6); w_i32_const(b, 0x0F); w_i32_and(b); w_i32_const(b, 6); w_i32_shl(b);
                    w_local_get(b, 1); w_i32_load8_u(b, 2); w_i32_const(b, 0x3F); w_i32_and(b);
                    w_i32_or(b); w_i32_add(b); w_local_set(b, 7);
                    // Overwrite 3-byte high surrogate at [dst-3..dst] with 4-byte UTF-8 at [dst-3..dst+1]!
                    w_local_get(b, 4); w_i32_const(b, 3); w_i32_sub(b); w_local_set(b, 4);
                    w_local_get(b, 4); w_i32_const(b, 0xF0); w_local_get(b, 7); w_i32_const(b, 18); w_i32_shr_u(b); w_i32_or(b); w_i32_store8(b, 0);
                    w_local_get(b, 4); w_i32_const(b, 0x80); w_local_get(b, 7); w_i32_const(b, 12); w_i32_shr_u(b); w_i32_const(b, 0x3F); w_i32_and(b); w_i32_or(b); w_i32_store8(b, 1);
                    w_local_get(b, 4); w_i32_const(b, 0x80); w_local_get(b, 7); w_i32_const(b, 6); w_i32_shr_u(b); w_i32_const(b, 0x3F); w_i32_and(b); w_i32_or(b); w_i32_store8(b, 2);
                    w_local_get(b, 4); w_i32_const(b, 0x80); w_local_get(b, 7); w_i32_const(b, 0x3F); w_i32_and(b); w_i32_or(b); w_i32_store8(b, 3);
                    w_local_get(b, 2); w_i32_const(b, 3); w_i32_sub(b); w_local_tee(b, 2);
                    w_if(b, WT_VOID);
                        w_local_get(b, 4); w_i32_const(b, 4); w_i32_add(b); w_local_set(b, 4);
                        w_local_get(b, 1); w_i32_const(b, 3); w_i32_add(b); w_local_set(b, 1);
                        w_copy_bytes(b, 4, 1, 2);
                    w_end(b);
                    w_local_get(b, 0); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, 2); w_i32_add(b); w_i32_store(b, 0);
                    w_local_get(b, 0); w_return(b);
                w_end(b);
            w_end(b);
        w_end(b);
        w_copy_bytes(b, 4, 1, 2);
        w_local_get(b, 0); w_local_get(b, 3); w_local_get(b, 2); w_i32_add(b); w_i32_store(b, 0);
        w_local_get(b, 0);
        wm_set_func_body(wm, rt.fn_sb_push_bytes, 5, 0, 0, b[..]);
    }
    // 4. fn_sb_push_val(0: sb i32, 1: val i64, 2: mode i32) -> i32
    // mode 0 = Array.join (null/undefined -> empty), mode 1 = '+' concat (obj -> to_prim default)
    {
        var b: u8[>..] = [];
        // i32 locals: 3=len, 4=iv, 5=s, 6=d, 7=k, 8=p; f64: 9=f
        // Spill speculative Direct-TLAB SB before ToString/allocation can touch `g_run_ptr`!
        if rt.gc_idx > 0 && rt.str_scratch > 0 {
            w_local_get(b, 0); w_global_get(b, rt.g_run_ptr); w_i32_const(b, 8); w_i32_add(b); w_i32_eq(b);
            w_if(b, WT_VOID);
                if rt.g_run_dirty >= 0 { w_i32_const(b, 1); w_global_set(b, rt.g_run_dirty); }
                w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 3);
                w_i32_const(b, 1); w_global_set(b, rt.g_sb_busy);
                w_i32_const(b, rt.str_scratch); w_local_get(b, 0);
                w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_memory_copy(b);
                w_i32_const(b, rt.str_scratch); w_local_tee(b, 0);
                w_i32_const(b, STR_SCRATCH_BYTES - 8); w_i32_store(b, 4);
            w_end(b);
        }
        w_local_get(b, 2); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
        w_end(b);
        w_has_tag_local(b, 1, TAG_STR);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 5);
            w_local_get(b, 0); w_local_get(b, 5); w_i32_const(b, 8); w_i32_add(b);
            w_local_get(b, 5); w_i32_load(b, 0);
            w_return_call(b, rt.fn_sb_push_bytes);
        w_end(b);
        // Fast inline decimal formatting for non-negative integers < 1_000_000_000.
        w_is_num_local(b, 1);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_f64_reinterpret_i64(b); w_local_tee(b, 9);
            w_i32_trunc_sat_f64_u(b); w_local_tee(b, 4);
            w_f64_convert_i32_u(b); w_local_get(b, 9); w_f64_eq(b);
            w_local_get(b, 4); w_i32_const(b, 1000000000); w_i32_lt_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 3);
                w_i32_const(b, 12); w_i32_add(b); w_local_get(b, 0); w_i32_load(b, 4); w_i32_gt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_i32_const(b, 12); w_call(b, rt.fn_sb_grow); w_local_set(b, 0);
                w_end(b);
                w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 3); w_i32_add(b); w_local_set(b, 8);
                w_local_get(b, 4); w_i32_const(b, 10); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 8); w_local_get(b, 4); w_i32_const(b, 48); w_i32_add(b); w_i32_store8(b, 0);
                    w_local_get(b, 0); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
                    w_local_get(b, 0); w_return(b);
                w_end(b);
                w_local_get(b, 4); w_i32_const(b, 100); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 8); w_local_get(b, 4); w_i32_const(b, 10); w_i32_div_u(b); w_i32_const(b, 48); w_i32_add(b); w_i32_store8(b, 0);
                    w_local_get(b, 8); w_local_get(b, 4); w_i32_const(b, 10); w_i32_rem_u(b); w_i32_const(b, 48); w_i32_add(b); w_i32_store8(b, 1);
                    w_local_get(b, 0); w_local_get(b, 3); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                    w_local_get(b, 0); w_return(b);
                w_end(b);
                // 3..9 digits: write reverse into [p..p+k), then reverse in place.
                w_i32_const(b, 0); w_local_set(b, 7);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 4); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 8); w_local_get(b, 7); w_i32_add(b);
                    w_local_get(b, 4); w_i32_const(b, 10); w_i32_rem_u(b); w_i32_const(b, 48); w_i32_add(b);
                    w_i32_store8(b, 0);
                    w_local_get(b, 4); w_i32_const(b, 10); w_i32_div_u(b); w_local_set(b, 4);
                    big_step(b, 7, 1); w_br(b, 0);
                w_end(b); w_end(b);
                w_i32_const(b, 0); w_local_set(b, 5);
                w_local_get(b, 7); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 6);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_s(b); w_br_if(b, 1);
                    w_local_get(b, 8); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 0); w_local_set(b, 4);
                    w_local_get(b, 8); w_local_get(b, 5); w_i32_add(b);
                    w_local_get(b, 8); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 0); w_i32_store8(b, 0);
                    w_local_get(b, 8); w_local_get(b, 6); w_i32_add(b); w_local_get(b, 4); w_i32_store8(b, 0);
                    big_step(b, 5, 1); big_step(b, 6, -1); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 0); w_local_get(b, 3); w_local_get(b, 7); w_i32_add(b); w_i32_store(b, 0);
                w_local_get(b, 0); w_return(b);
            w_end(b);
        w_end(b);
        // General fallback (objects, floats, negative numbers, symbols, booleans).
        w_local_get(b, 2); w_i32_const(b, 1); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_is_objlike_local(b, 1);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_i32_const(b, 0); w_call(b, rt.fn_to_prim); w_local_set(b, 1);
            w_end(b);
        w_end(b);
        // Both Array.prototype.join (mode 0) and string '+' concatenation (mode 1) use abstract ToString,
        // which throws TypeError on Symbol values (unlike String(sym)).
        w_has_tag_local(b, 1, TAG_SYM);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_const(b, rt.str_scratch); w_i32_eq(b);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_sb_busy); w_end(b);
            w_type_error(b, wm, rt, m, "Cannot convert a Symbol value to a string");
        w_end(b);
        w_local_get(b, 1); w_call(b, rt.fn_to_str); w_i32_wrap_i64(b); w_local_set(b, 5);
        w_local_get(b, 0); w_local_get(b, 5); w_i32_const(b, 8); w_i32_add(b);
        w_local_get(b, 5); w_i32_load(b, 0);
        w_return_call(b, rt.fn_sb_push_bytes);
        wm_set_func_body(wm, rt.fn_sb_push_val, 6, 0, 1, b[..]);
    }
    // 5. fn_sb_push_replace(0: sb i32, 1: val i64, 2: map i32) -> i32
    // Equivalent to String(val) followed by single-pass replacement map streamed into sb.
    {
        var b: u8[>..] = [];
        // i32 locals: 3=s, 4=slen, 5=i, 6=start, 7=ch, 8=rep, 9=len, 10=iv; f64: 11=f
        // Fast path for small integers 0..99 (zero String() heap allocation).
        w_is_num_local(b, 1);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_f64_reinterpret_i64(b); w_local_tee(b, 11);
            w_i32_trunc_sat_f64_u(b); w_local_tee(b, 10);
            w_f64_convert_i32_u(b); w_local_get(b, 11); w_f64_eq(b);
            w_local_get(b, 10); w_i32_const(b, 100); w_i32_lt_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 10); w_i32_const(b, 10); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_i32_const(b, 48); w_i32_add(b); w_local_set(b, 7);
                    w_local_get(b, 2); w_local_get(b, 7); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b); w_i32_load(b, 0);
                    w_local_tee(b, 8); w_i32_eqz(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 9);
                        w_local_get(b, 0); w_i32_load(b, 4); w_i32_ge_u(b);
                        w_if(b, WT_VOID); w_local_get(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_sb_grow); w_local_set(b, 0); w_end(b);
                        w_local_get(b, 0); w_local_get(b, 9); w_i32_add(b); w_local_get(b, 7); w_i32_store8(b, 8);
                        w_local_get(b, 0); w_local_get(b, 9); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
                        w_local_get(b, 0); w_return(b);
                    w_end(b);
                    w_local_get(b, 0); w_local_get(b, 8); w_i32_const(b, 8); w_i32_add(b);
                    w_local_get(b, 8); w_i32_load(b, 0); w_return_call(b, rt.fn_sb_push_bytes);
                w_end(b);
                // 10..99: emit directly if neither digit is in the replacement map.
                w_local_get(b, 10); w_i32_const(b, 10); w_i32_div_u(b); w_i32_const(b, 48); w_i32_add(b); w_local_set(b, 7);
                w_local_get(b, 10); w_i32_const(b, 10); w_i32_rem_u(b); w_i32_const(b, 48); w_i32_add(b); w_local_set(b, 5);
                w_local_get(b, 2); w_local_get(b, 7); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b); w_i32_load(b, 0);
                w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b); w_i32_load(b, 0);
                w_i32_or(b); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 9);
                    w_i32_const(b, 2); w_i32_add(b); w_local_get(b, 0); w_i32_load(b, 4); w_i32_gt_u(b);
                    w_if(b, WT_VOID); w_local_get(b, 0); w_i32_const(b, 2); w_call(b, rt.fn_sb_grow); w_local_set(b, 0); w_end(b);
                    w_local_get(b, 0); w_local_get(b, 9); w_i32_add(b); w_local_get(b, 7); w_i32_store8(b, 8);
                    w_local_get(b, 0); w_local_get(b, 9); w_i32_add(b); w_local_get(b, 5); w_i32_store8(b, 9);
                    w_local_get(b, 0); w_local_get(b, 9); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                    w_local_get(b, 0); w_return(b);
                w_end(b);
            w_end(b);
        w_end(b);
        w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID);
            // Spill speculative Direct-TLAB SB before fn_to_str can allocate on the TLAB!
            if rt.gc_idx > 0 && rt.str_scratch > 0 {
                w_local_get(b, 0); w_global_get(b, rt.g_run_ptr); w_i32_const(b, 8); w_i32_add(b); w_i32_eq(b);
                w_if(b, WT_VOID);
                    if rt.g_run_dirty >= 0 { w_i32_const(b, 1); w_global_set(b, rt.g_run_dirty); }
                    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 9);
                    w_i32_const(b, 1); w_global_set(b, rt.g_sb_busy);
                    w_i32_const(b, rt.str_scratch); w_local_get(b, 0);
                    w_local_get(b, 9); w_i32_const(b, 8); w_i32_add(b); w_memory_copy(b);
                    w_i32_const(b, rt.str_scratch); w_local_tee(b, 0);
                    w_i32_const(b, STR_SCRATCH_BYTES - 8); w_i32_store(b, 4);
                w_end(b);
            }
            w_local_get(b, 1); w_call(b, rt.fn_to_str); w_local_set(b, 1);
        w_end(b);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_local_set(b, 4);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_i32_const(b, 0); w_local_set(b, 6);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 3); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 7);
            w_i32_const(b, 128); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 7); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b); w_i32_load(b, 0);
                w_local_tee(b, 8);
                w_if(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 6); w_i32_gt_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 0); w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 6); w_i32_add(b);
                        w_local_get(b, 5); w_local_get(b, 6); w_i32_sub(b);
                        w_call(b, rt.fn_sb_push_bytes); w_local_set(b, 0);
                    w_end(b);
                    w_local_get(b, 0); w_local_get(b, 8); w_i32_const(b, 8); w_i32_add(b);
                    w_local_get(b, 8); w_i32_load(b, 0);
                    w_call(b, rt.fn_sb_push_bytes); w_local_set(b, 0);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6);
                w_end(b);
            w_end(b);
            big_step(b, 5, 1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 4); w_local_get(b, 6); w_i32_gt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 6); w_i32_add(b);
            w_local_get(b, 4); w_local_get(b, 6); w_i32_sub(b);
            w_call(b, rt.fn_sb_push_bytes); w_local_set(b, 0);
        w_end(b);
        w_local_get(b, 0);
        wm_set_func_body(wm, rt.fn_sb_push_replace, 8, 0, 1, b[..]);
    }
    // 6. fn_sb_finish(0: sb i32) -> i64
    {
        var b: u8[>..] = [];
        // i32 local: 1=len; i64 local: 2=res
        w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 1); w_i32_eqz(b);
        w_if(b, WT_I64);
            w_push_static_str(b, wm, rt, m, "");
        w_else(b);
            w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 1);
            w_call(b, rt.fn_str_alloc);
        w_end(b);
        w_local_set(b, 2);
        w_local_get(b, 0); w_i32_const(b, rt.str_scratch); w_i32_eq(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_sb_busy); w_end(b);
        w_local_get(b, 2);
        wm_set_func_body(wm, rt.fn_sb_finish, 1, 1, 0, b[..]);
    }
}

// ---------------------------------------------------------------------------
// Objects & Properties
// ---------------------------------------------------------------------------

// Use this before traversing a descriptor table directly. Ordinary
// property lookup performs the same transition before returning a slot.
fn w_expand_record(b: u8[>..]&, rt: const RtPlan&, obj: i64) {
    w_expand_function(b, rt, obj);
    if rt.fn_expand_record < 0 { return; }
    w_local_get(b, obj); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
    w_if(b, WT_VOID); w_local_get(b, obj); w_i32_const(b, 0); w_call(b, rt.fn_expand_record); w_end(b);
}

fn emit_literal_record(wm: WasmModule&, rt: const RtPlan&) {
    if rt.fn_new_literal < 0 { return; }
    var b: u8[>..] = [];
    // Keep one spare value for the first ordinary extension.
    // 0 shape, 1 ptr/hdr, 2 cap, 3 total, 4 tmp1, 5 tmp2.
    w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 2);
    w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b); w_local_set(b, 3);
    if rt.gc_idx > 0 {
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 4);
        w_i32_const(b, GC_BIN_MAX); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, 1); w_i32_sub(b);
            w_local_get(b, 4); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 4); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
                w_local_get(b, 1); w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                w_gc_idx_range(b, rt, 1, 4, 3, 5);
                w_local_get(b, 1); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 1);
                w_global_get(b, rt.g_obj_proto); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_store(b, 0);
                w_local_get(b, 1); w_i64_const(b, 0); w_i64_store(b, 8);
                w_local_get(b, 1); w_local_get(b, 2); w_i64_extend_i32_u(b);
                w_i64_const(b, OF_RECORD << 32); w_i64_or(b); w_i64_store(b, 16);
                w_local_get(b, 1); w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_store(b, 24);
                w_local_get(b, 1); w_i64_const(b, 0); w_i64_store(b, 32);
                w_local_get(b, 1); w_i64_const(b, 0); w_i64_store(b, 40);
                w_global_get(b, rt.g_run_dirty);
                w_if(b, WT_VOID);
                    w_local_get(b, 1); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b); w_local_set(b, 3);
                    w_local_get(b, 3); w_local_get(b, 2); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 5);
                    w_loop(b, WT_VOID);
                        w_local_get(b, 3); w_i64_const(b, 0); w_i64_store(b, 0);
                        w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 3);
                        w_local_get(b, 5); w_i32_lt_u(b); w_br_if(b, 0);
                    w_end(b);
                w_end(b);
                w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_return(b);
            w_end(b);
        w_end(b);
    }
    w_local_get(b, 3); w_call(b, rt.fn_alloc);
    w_local_tee(b, 1); w_global_get(b, rt.g_obj_proto); w_i32_store(b, 4);
    w_local_get(b, 1); w_local_get(b, 2); w_i32_store(b, 16);
    w_local_get(b, 1); w_i32_const(b, OF_RECORD); w_i32_store(b, 20);
    w_local_get(b, 1); w_local_get(b, 0); w_i32_store(b, 24);
    w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_new_literal, 5, 0, 0, b[..]);

    // Check out one ordinary heap record before evaluating initializers.
    // It may escape, so a miss or exception needs no promotion or cleanup.
    if rt.fn_borrow_literal >= 0 {
        b.clear();
        w_global_get(b, rt.g_spare_record); w_local_tee(b, 1);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_load(b, 16); w_local_get(b, 0); w_i32_load(b, 0); w_i32_gt_u(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 0); w_global_set(b, rt.g_spare_record);
                // The record may subsequently escape through a guard miss.
                // A narrower layout must not retain old trailing values.
                w_local_get(b, 1); w_i32_load(b, 12); w_local_get(b, 0); w_i32_load(b, 0); w_i32_gt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 1); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b); w_i32_const(b, 0);
                    w_local_get(b, 1); w_i32_load(b, 12); w_i32_const(b, 3); w_i32_shl(b); w_memory_fill(b);
                w_end(b);
                w_local_get(b, 1); w_global_get(b, rt.g_obj_proto); w_i32_store(b, 4);
                w_local_get(b, 1); w_i32_const(b, 0); w_i32_store(b, 12);
                w_local_get(b, 1); w_local_get(b, 0); w_i32_store(b, 24);
                w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_return(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 0); w_return_call(b, rt.fn_new_literal);
        wm_set_func_body(wm, rt.fn_borrow_literal, 1, 0, 0, b[..]);
    }
}

// Literal and parsed records use the same value slots and descriptor transition.
fn emit_packed_fields(wm: WasmModule&, rt: const RtPlan&) {
    if rt.fn_record_slot < 0 { return; }
    var b: u8[>..] = [];
    // Initializers may suspend. Append only after each one completes.
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2);
    w_local_get(b, 2); w_i32_load(b, 12); w_local_tee(b, 3);
    w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
    w_local_get(b, 1); w_i64_store(b, RECORD_VALUE_OFFSET);
    w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 12);
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_literal_field, 2, 0, 0, b[..]);

    // Computed property names need content equality, including keys
    // parsed at runtime. Return the value address or zero on a miss.
    b.clear();
    w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_load(b, 24); w_local_set(b, 2);
    w_local_get(b, 0); w_i32_load(b, 12); w_local_set(b, 3);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_set(b, 4);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 1);
        w_block(b, WT_VOID);
            w_local_get(b, 2); w_i32_load(b, 8); w_local_tee(b, 5);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_ne(b);
            w_if(b, WT_VOID);
                // A private key has no text.
                if rt.fn_define_private >= 0 { w_local_get(b, 2); w_i32_load(b, 12); w_i32_const(b, TAG_STR >> 32); w_i32_ne(b); w_br_if(b, 1); }
                w_local_get(b, 5); w_i32_load(b, 0); w_local_get(b, 4); w_i32_ne(b); w_br_if(b, 1);
                w_local_get(b, 5); w_local_get(b, 1); w_i32_wrap_i64(b); w_call(b, rt.fn_str_eq); w_i32_eqz(b); w_br_if(b, 1);
                // A parsed key and a static name can have equal bytes but
                // distinct addresses. Keep the immortal name in the heap
                // snapshot so later reads can compare the key directly.
                w_local_get(b, 2); w_i32_const(b, rt.data_end); w_i32_ge_u(b);
                w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_const(b, rt.data_end); w_i32_lt_u(b); w_i32_and(b);
                w_if(b, WT_VOID); w_local_get(b, 2); w_local_get(b, 1); w_i64_store(b, 8); w_end(b);
            w_end(b);
            if rt.fn_text_slot >= 0 {
                // Whoever asks may keep the text, so the field no longer owns it.
                w_local_get(b, 0); w_i64_load(b, RECORD_VALUE_OFFSET); w_marked_text(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 0); w_i64_load(b, RECORD_VALUE_OFFSET);
                    w_i64_const(b, ~(STR_OWNED | STR_LENT)); w_i64_and(b); w_i64_store(b, RECORD_VALUE_OFFSET);
                w_end(b);
            }
            w_local_get(b, 0); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b); w_return(b);
        w_end(b);
        big_step(b, 2, 8); big_step(b, 0, 8); big_step(b, 3, -1); w_br(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_record_slot, 4, 0, 0, b[..]);

    // Reify descriptors once, preserving identity and insertion order.
    // Clear the old values so they cannot retain references after a
    // later mutation. Local 1 reserves room for a pending insertion.
    b.clear();
    // The eventual hash index masks by capacity, so start at the next
    // power of two even for odd counts.
    w_local_get(b, 0); w_i32_load(b, 12); w_local_set(b, 5);
    w_local_get(b, 0); w_i32_const(b, 1); w_i32_const(b, 32);
    w_local_get(b, 5); w_local_get(b, 1); w_i32_add(b); w_i32_const(b, 1); w_i32_sub(b); w_i32_clz(b);
    w_i32_sub(b); w_i32_shl(b); w_i32_store(b, 16);
    w_local_get(b, 0); w_i32_load(b, 16); w_local_set(b, 7);
    w_table_storage(b, rt, 7); w_local_set(b, 2);
    w_local_get(b, 0); w_local_get(b, 2); w_i32_store(b, 8);
    w_local_get(b, 0); w_i32_load(b, 24); w_local_set(b, 3);
    w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_FROZEN); w_i32_and(b);
    w_if(b, WT_I32); w_i32_const(b, PDF_ENUM);
    w_else(b);
        w_i32_const(b, PDF_ENUM | PDF_WRITABLE); w_i32_const(b, PDF_DEFAULT);
        w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_SEALED); w_i32_and(b); w_select(b);
    w_end(b); w_local_set(b, 6);
    w_local_get(b, 0); w_local_set(b, 4);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 2); w_local_get(b, 3); w_i64_load(b, 8); w_i64_store(b, 0);
        w_local_get(b, 2); w_local_get(b, 4); w_i64_load(b, RECORD_VALUE_OFFSET); w_i64_store(b, 8);
        if rt.fn_text_slot >= 0 {
            w_local_get(b, 2); w_i64_load(b, 8); w_marked_text(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 2); w_i64_load(b, 8); w_i64_const(b, ~(STR_OWNED | STR_LENT)); w_i64_and(b); w_i64_store(b, 8);
            w_end(b);
        }
        w_local_get(b, 4); w_i64_const(b, 0); w_i64_store(b, RECORD_VALUE_OFFSET);
        w_local_get(b, 2); w_local_get(b, 6);
        if rt.fn_define_private >= 0 {
            w_i32_const(b, PDF_PRIVATE_METHOD); w_i32_const(b, 0); w_local_get(b, 3); w_i32_load(b, 12); w_i32_const(b, PRIVATE_METHOD >> 32); w_i32_and(b); w_select(b);
            w_local_get(b, 3); w_i32_load(b, 12); w_i32_const(b, TAG_STR >> 32); w_i32_eq(b); w_select(b);
        }
        w_i64_extend_i32_u(b); w_i64_store(b, PROP_FLAGS);
        w_local_get(b, 7); w_i32_const(b, PROP_INDEX_MIN); w_i32_ge_u(b);
        w_if(b, WT_VOID); w_index_entry(b, rt, 0, 2); w_end(b);
        big_step(b, 3, 8); big_step(b, 4, 8); big_step(b, 2, PROP_ENTRY_SIZE);
        big_step(b, 5, -1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 0); w_local_get(b, 0); w_i32_load(b, 20);
    w_i32_const(b, ~OF_RECORD); w_i32_and(b); w_i32_store(b, 20);
    w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 24);
    wm_set_func_body(wm, rt.fn_expand_record, 6, 0, 0, b[..]);
}

// Store a fresh record and its small property table in one GC allocation.
// Keep the usual table ABI so all later operations, including growth,
// accessors and deletion, use the same object code.
fn emit_rt_record(wm: WasmModule&, rt: const RtPlan&) {
    emit_literal_record(wm, rt);
    emit_packed_fields(wm, rt);
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_const(b, 48); w_i32_add(b);
    w_call(b, rt.fn_alloc); w_local_tee(b, 1); w_global_get(b, rt.g_obj_proto); w_i32_store(b, 4);
    w_local_get(b, 1); w_local_get(b, 1); w_i32_const(b, 48); w_i32_add(b); w_i32_store(b, 8);
    w_local_get(b, 1); w_local_get(b, 0); w_i32_store(b, 16);
    w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_new_record, 1, 0, 0, b[..]);

    // Append a known unique field to a preallocated ordinary property table.
    b.clear();
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3);
    w_local_get(b, 3); w_i32_load(b, 12); w_local_tee(b, 4);
    w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b); w_local_set(b, 5);
    w_local_get(b, 5); w_local_get(b, 2); w_i64_store(b, 48);
    w_local_get(b, 5); w_local_get(b, 1); w_i64_store(b, 56);
    w_local_get(b, 5); w_i64_const(b, PDF_DEFAULT); w_i64_store(b, 48 + PROP_FLAGS);
    w_local_get(b, 3); w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 12);
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_record_field, 3, 0, 0, b[..]);
}

// rt_new_obj(proto_ptr: i32) -> i64 (TAG_OBJ)
fn emit_rt_new_obj(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // param 0: proto_ptr; local i32: 1=ptr/hdr, 2=tmp
    if rt.gc_idx > 0 {
        w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, 1); w_i32_sub(b);
        w_i32_const(b, 56); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_const(b, 56); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
            w_local_get(b, 1); w_i64_const(b, 56); w_i64_store(b, 0);
            w_gc_idx_const(b, rt, 1, 56, 2);
            w_local_get(b, 1); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 1);
            w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_store(b, 0);
            for off in [8, 16, 24, 32, 40] {
                w_local_get(b, 1); w_i64_const(b, 0); w_i64_store(b, off);
            }
            w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_return(b);
        w_end(b);
    }
    w_i32_const(b, 48); w_call(b, rt.fn_alloc); w_local_tee(b, 1);
    w_local_get(b, 0); w_i32_store(b, 4);
    w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_new_obj, 2, 0, 0, b[..]);
}

// Round directly from binary64 to binary16. Scaling by a power of two keeps
// halfway cases exact and avoids double rounding through binary32.
fn w_pack_half(b: u8[>..]&, value: i64, magnitude: i64) {
    w_local_get(b, value); w_f64_abs(b); w_local_tee(b, magnitude); w_local_get(b, magnitude); w_f64_ne(b);
    w_if(b, WT_I32); w_i32_const(b, 0x7e00);
    w_else(b);
        w_local_get(b, magnitude); w_f64_const(b, 65520.0); w_f64_ge(b);
        w_if(b, WT_I32); w_i32_const(b, 0x7c00);
        w_else(b);
            w_local_get(b, magnitude); w_i64_reinterpret_f64(b); w_i64_const(b, 52); w_i64_shr_u(b); w_i32_wrap_i64(b); w_local_tee(b, 7);
            w_i32_const(b, 1009); w_i32_lt_u(b);
            w_if(b, WT_I32);
                w_local_get(b, magnitude); w_f64_const(b, 16777216.0); w_f64_mul(b); w_f64_nearest(b); w_i32_trunc_sat_f64_u(b);
            w_else(b);
                w_local_get(b, magnitude); w_i32_const(b, 2056); w_local_get(b, 7); w_i32_sub(b);
                w_i64_extend_i32_u(b); w_i64_const(b, 52); w_i64_shl(b); w_f64_reinterpret_i64(b);
                w_f64_mul(b); w_f64_nearest(b); w_i32_trunc_sat_f64_u(b);
                w_local_get(b, 7); w_i32_const(b, 1009); w_i32_sub(b); w_i32_const(b, 10); w_i32_shl(b); w_i32_add(b);
            w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, value); w_i64_reinterpret_f64(b); w_i64_const(b, 48); w_i64_shr_u(b); w_i32_wrap_i64(b);
    w_i32_const(b, 32768); w_i32_and(b); w_i32_or(b);
}

fn w_unpack_half(b: u8[>..]&) {
    w_i32_load16_u(b, 0);
    w_unpack_half_bits(b);
}

fn w_unpack_half_bits(b: u8[>..]&) {
    w_local_tee(b, 7); w_i32_const(b, 10); w_i32_shr_u(b);
    w_i32_const(b, 31); w_i32_and(b); w_local_set(b, 8);
    w_local_get(b, 7); w_i32_const(b, 1023); w_i32_and(b); w_local_set(b, 6);
    w_local_get(b, 8); w_i32_eqz(b);
    w_if(b, WT_F64);
        w_local_get(b, 6); w_f64_convert_i32_u(b); w_f64_const(b, 16777216.0); w_f64_div(b);
    w_else(b);
        w_i32_const(b, 2047); w_local_get(b, 8); w_i32_const(b, 1008); w_i32_add(b);
        w_local_get(b, 8); w_i32_const(b, 31); w_i32_eq(b); w_select(b);
        w_i64_extend_i32_u(b); w_i64_const(b, 52); w_i64_shl(b);
        w_local_get(b, 6); w_i64_extend_i32_u(b); w_i64_const(b, 42); w_i64_shl(b); w_i64_or(b); w_f64_reinterpret_i64(b);
    w_end(b);
    w_local_get(b, 7); w_i64_extend_i32_u(b); w_i64_const(b, 48); w_i64_shl(b); w_f64_reinterpret_i64(b);
    w_f64_copysign(b);
}

// A typed array stores the declared count (-1 for tracking), kind, data,
// byte offset and tagged backing buffer at +24/+28/+32/+36/+40.
fn w_typed_size(b: u8[>..]&, kind: i64) {
    w_i32_const(b, 1); w_typed_shift(b, kind); w_i32_shl(b);
}

// The binary logarithm of an element's size.
fn w_typed_shift(b: u8[>..]&, kind: i64) {
    w_local_get(b, kind); w_i32_const(b, TAK_F16); w_i32_eq(b);
    w_if(b, WT_I32); w_i32_const(b, 1); w_else(b);
    w_local_get(b, kind); w_i32_const(b, TAK_I16); w_i32_ge_u(b);
    w_local_get(b, kind); w_i32_const(b, TAK_I32); w_i32_ge_u(b); w_i32_add(b);
    w_local_get(b, kind); w_i32_const(b, TAK_F64); w_i32_ge_u(b); w_i32_add(b);
    w_end(b);
}

// Return -1 for detached or out-of-bounds views, distinguishing valid empty views.
fn emit_rt_typed_length(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_load(b, 40); w_local_tee(b, 1); w_i32_load(b, 20); w_i32_const(b, OF_DETACHED); w_i32_and(b);
    w_local_get(b, 1); w_i32_load(b, 24); w_local_get(b, 0); w_i32_load(b, 36); w_i32_sub(b); w_local_tee(b, 2);
    w_i32_const(b, 0); w_i32_lt_s(b); w_i32_or(b);
    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_load(b, 28); w_local_set(b, 3);
    w_local_get(b, 2); w_typed_shift(b, 3); w_i32_shr_u(b); w_local_set(b, 2);
    w_local_get(b, 0); w_i32_load(b, 24); w_local_tee(b, 3); w_i32_const(b, -1); w_i32_eq(b);
    w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
    w_local_get(b, 3); w_i32_const(b, -1); w_local_get(b, 3); w_local_get(b, 2); w_i32_le_u(b); w_select(b);
    wm_set_func_body(wm, rt.fn_typed_length, 3, 0, 0, b[..]);
}

// (argument vector, count, callee or 0 for a strict function) -> arguments
// object. The table follows the object in the same block: first the elements
// in order, then length, callee and the iterator. Entries never move within
// the table, so an index finds its entry for as long as it isn't deleted.
fn cg_new_arguments(wm: WasmModule&, rt: RtPlan&, m: Model&) -> i64 {
    if rt.fn_new_arguments >= 0 { return rt.fn_new_arguments; }
    rt.fn_new_arguments = wm_reserve_func(wm, rt.ty_str_slice);
    var b: u8[>..] = [];
    // 3 capacity, 4 object, 5 entry, 6 index, 7 character, 8 value
    w_i32_const(b, 1); w_i32_const(b, 32);
    w_local_get(b, 1); w_i32_const(b, 2); w_i32_add(b); w_i32_clz(b); w_i32_sub(b); w_i32_shl(b); w_local_set(b, 3);
    w_local_get(b, 3);
    w_i32_const(b, PROP_ENTRY_SIZE + 8); w_i32_const(b, PROP_ENTRY_SIZE);
    w_local_get(b, 3); w_i32_const(b, PROP_INDEX_MIN); w_i32_ge_u(b); w_select(b);
    w_i32_mul(b); w_i32_const(b, 48); w_i32_add(b); w_call(b, rt.fn_alloc); w_local_tee(b, 4);
    w_global_get(b, rt.g_obj_proto); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_const(b, OK_ARGS); w_i64_or(b); w_i64_store(b, 0);
    w_local_get(b, 4); w_local_get(b, 4); w_i32_const(b, 48); w_i32_add(b); w_local_tee(b, 5); w_i32_store(b, 8);
    w_local_get(b, 4); w_local_get(b, 1); w_i32_const(b, 3); w_i32_add(b); w_i32_store(b, 12);
    w_local_get(b, 4); w_local_get(b, 3); w_i32_store(b, 16);
    w_local_get(b, 4); w_local_get(b, 1); w_i32_store(b, 24);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 6); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 5);
        w_local_get(b, 6); w_i32_const(b, 10); w_i32_lt_u(b);
        w_if(b, WT_I64);
            w_local_get(b, 6); w_i32_const(b, '0'); w_i32_add(b); w_local_set(b, 3);
            w_char_str(b, rt, 3, 7);
        w_else(b); w_local_get(b, 6); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str); w_end(b);
        w_i64_store(b, 0);
        w_local_get(b, 5); w_local_get(b, 0); w_i64_load(b, 0); w_i64_store(b, 8);
        w_local_get(b, 5); w_i64_const(b, PDF_DEFAULT); w_i64_store(b, PROP_FLAGS);
        big_step(b, 0, 8); big_step(b, 5, PROP_ENTRY_SIZE); big_step(b, 6, 1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 1); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
    w_function_entry(b, 5, 8, 0, rt_static_str_atom(wm, rt, m, ATOM_LENGTH), PDF_WRITABLE | PDF_CONFIG);
    w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
    w_function_entry(b, 5, 8, 1, rt_static_str(wm, rt, m, "callee"), PDF_WRITABLE | PDF_CONFIG);
    w_local_get(b, 2); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_throw_type_error); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
        w_function_entry(b, 5, 8, 1, rt_static_str(wm, rt, m, "callee"), PDF_ACCESSOR);
        w_local_get(b, 5); w_global_get(b, rt.g_throw_type_error); w_i32_store(b, PROP_ENTRY_SIZE + PROP_SETTER);
    w_end(b);
    w_local_get(b, 5); w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_i64_store(b, 2 * PROP_ENTRY_SIZE);
    w_local_get(b, 5); w_global_get(b, rt.g_array_values); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_i64_store(b, 2 * PROP_ENTRY_SIZE + 8);
    w_local_get(b, 5); w_i64_const(b, PDF_WRITABLE | PDF_CONFIG); w_i64_store(b, 2 * PROP_ENTRY_SIZE + PROP_FLAGS);
    // A large table also needs its index.
    w_local_get(b, 4); w_i32_load(b, 16); w_i32_const(b, PROP_INDEX_MIN); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_i32_const(b, 48); w_i32_add(b); w_local_set(b, 5);
        w_local_get(b, 1); w_i32_const(b, 3); w_i32_add(b); w_local_set(b, 6);
        w_loop(b, WT_VOID);
            w_index_entry(b, rt, 4, 5);
            big_step(b, 5, PROP_ENTRY_SIZE); big_step(b, 6, -1); w_local_get(b, 6); w_br_if(b, 0);
        w_end(b);
    w_end(b);
    w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_new_arguments, 5, 1, 0, b[..]);
    return rt.fn_new_arguments;
}

// Read an argument, or leave the enclosing block: 24 holds the count.
fn w_argument_read(b: u8[>..]&, object: i64, index: i64, entry: i64, flags: i64) {
    w_local_get(b, index); w_local_get(b, object); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 0);
    w_local_get(b, object); w_i32_load(b, 8); w_local_get(b, index); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b); w_local_tee(b, entry);
    w_i32_load(b, PROP_FLAGS); w_local_tee(b, flags); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_br_if(b, 0);
    w_local_get(b, entry); w_i32_const(b, 8); w_i32_add(b);
    w_local_get(b, entry); w_i32_load(b, PROP_ARG_CELL);
    w_local_get(b, flags); w_i32_const(b, PDF_MAPPED); w_i32_and(b); w_i32_eqz(b); w_select(b); w_i64_load(b, 0);
}

// The trace entry records the callee and the argument vector until
// the JS frame unwinds. Direct calls keep their register arguments in
// the entry itself. Generic calls already have a stable argument vector.
fn w_record_call(b: u8[>..]&, rt: const RtPlan&, target: i64, scratch: i64, count: i64, args: i64) {
    if rt.fn_active_function < 0 { return; }
    w_global_get(b, rt.g_trace_depth); w_i32_const(b, TRACE_FRAMES); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_trace_depth); w_i32_const(b, ACTIVE_FRAME_SIZE); w_i32_mul(b);
        w_i32_const(b, rt.frames_base); w_i32_add(b); w_local_tee(b, scratch);
        w_local_get(b, target); w_i32_store(b, 0);
        if count < 0 {
            w_local_get(b, scratch); w_local_get(b, 3); w_i32_store(b, 4);
            w_local_get(b, scratch); w_local_get(b, 2); w_i32_store(b, 8);
        } else {
            w_local_get(b, scratch); w_i32_const(b, count); w_i32_store(b, 4);
            w_local_get(b, scratch); w_local_get(b, scratch); w_i32_const(b, 16); w_i32_add(b); w_i32_store(b, 8);
            for i in count {
                w_local_get(b, scratch); w_local_get(b, args + i); w_i64_store(b, 16 + 8*i);
            }
        }
    w_end(b);
}

// Resolve legacy data properties at lookup, including descriptor reads.
// Strict functions, methods and arrows never install these properties.
fn emit_rt_active_function(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // Sloppy f.arguments can publish or mutate a borrowed argument.
    w_cancel_batch(b, rt);
    w_publish_argument(b, rt);
    // 0 function pointer, 1 property flags, 2 frame, 3 caller,
    // 4 argv, 5 argc.
    w_global_get(b, rt.g_trace_depth); w_i32_const(b, TRACE_FRAMES); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_NULL); w_return(b); w_end(b);
    w_global_get(b, rt.g_trace_depth); w_i32_const(b, ACTIVE_FRAME_SIZE); w_i32_mul(b);
    w_i32_const(b, rt.frames_base); w_i32_add(b); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, rt.frames_base); w_i32_eq(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_NULL); w_return(b); w_end(b);
        w_local_get(b, 2); w_i32_const(b, ACTIVE_FRAME_SIZE); w_i32_sub(b); w_local_tee(b, 2);
        w_i32_load(b, 0); w_local_get(b, 0); w_i32_eq(b); w_br_if(b, 1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 1); w_i32_const(b, PDF_CALLER); w_i32_and(b);
    w_if(b, WT_VOID);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_i32_const(b, rt.frames_base); w_i32_eq(b); w_br_if(b, 1);
            w_local_get(b, 2); w_i32_const(b, ACTIVE_FRAME_SIZE); w_i32_sub(b); w_local_tee(b, 2);
            w_i32_load(b, 0); w_local_tee(b, 3); w_i32_const(b, -1); w_i32_eq(b); w_br_if(b, 0);
            w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_return(b);
        w_end(b); w_end(b);
        w_i64_const(b, JS_NULL); w_return(b);
    w_end(b);
    w_local_get(b, 2); w_i32_load(b, 4); w_local_set(b, 5);
    w_local_get(b, 2); w_i32_load(b, 8); w_local_set(b, 4);
    // Only the consumer's first argument can refer to an unmaterialized batch.
    if rt.fn_batch_publish >= 0 {
        w_local_get(b, 5); w_if(b, WT_VOID);
            w_local_get(b, 4); w_i64_load(b, 0); w_call(b, rt.fn_batch_publish);
        w_end(b);
    }
    w_local_get(b, 4); w_local_get(b, 5); w_local_get(b, 0); w_call(b, cg_new_arguments(wm, rt, m));
    wm_set_func_body(wm, rt.fn_active_function, 4, 0, 0, b[..]);
}

fn w_refresh_legacy_value(b: u8[>..]&, rt: const RtPlan&, entry: i64, owner: i64) {
    if rt.fn_active_function < 0 { return; }
    w_local_get(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_CALLER | PDF_ARGUMENTS); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, entry); w_local_get(b, owner); w_local_get(b, entry); w_i32_load(b, PROP_FLAGS);
        w_call(b, rt.fn_active_function); w_i64_store(b, 8);
    w_end(b);
}

fn w_refresh_own_value(b: u8[>..]&, rt: const RtPlan&, entry: i64) {
    w_refresh_argument(b, entry);
    w_refresh_legacy_value(b, rt, entry, 0);
}

fn w_mark_mapped(b: u8[>..]&, entry: i64) {
    w_local_get(b, entry); w_local_get(b, entry); w_i32_load(b, PROP_FLAGS);
    w_i32_const(b, PDF_MAPPED); w_i32_or(b); w_i32_store(b, PROP_FLAGS);
}

// Push the getter (0) or setter (1) of an accessor entry.
fn w_load_accessor(b: u8[>..]&, entry: i64, half: i64) {
    if half == 0 { w_local_get(b, entry); w_i64_load(b, 8); return; }
    w_local_get(b, entry); w_i32_load(b, PROP_SETTER);
    w_if(b, WT_I64); w_local_get(b, entry); w_i32_load(b, PROP_SETTER); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
    w_else(b); w_i64_const(b, JS_UNDEF); w_end(b);
}

// A setter is a function or undefined, which is stored as zero.
fn w_store_setter(b: u8[>..]&, entry: i64, value: i64) {
    w_local_get(b, entry);
    w_local_get(b, value); w_i32_wrap_i64(b); w_has_tag_local(b, value, TAG_FN); w_i32_mul(b);
    w_i32_store(b, PROP_SETTER);
}

fn w_refresh_argument(b: u8[>..]&, entry: i64) {
    w_local_get(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_MAPPED); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, entry); w_local_get(b, entry); w_i32_load(b, PROP_ARG_CELL); w_i64_load(b, 0); w_i64_store(b, 8);
    w_end(b);
}

fn w_write_argument(b: u8[>..]&, entry: i64, value: i64) {
    w_local_get(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_MAPPED); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, entry); w_i32_load(b, PROP_ARG_CELL); w_local_get(b, value); w_i64_store(b, 0);
    w_end(b);
}

// Multiply the word on the stack and fold its high half into the low one.
fn w_mix_word(b: u8[>..]&, hash: i64) {
    w_i64_const(b, -7046029254386353131); w_i64_mul(b); w_local_tee(b, hash);
    w_local_get(b, hash); w_i64_const(b, 32); w_i64_shr_u(b); w_i64_xor(b); w_local_set(b, hash);
}

// Return the address of the matching bucket or the first empty bucket.
// Entries remain in insertion order. A deleted entry stays in its probe
// chain until growth, with the flag checked by lookup.
fn emit_rt_prop_bucket(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 object, 1 key, 2 capacity/mask, 3 buckets, 4 hash, 5 string,
    // 6 index/bucket, 7 length/entry.
    w_local_get(b, 0); w_i32_load(b, 16); w_local_set(b, 2);
    w_local_get(b, 0); w_i32_load(b, 8); w_local_get(b, 2); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b); w_local_set(b, 3);
    w_local_get(b, 2); w_i32_const(b, 2); w_i32_mul(b); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 2);
    w_has_tag_local(b, 1, TAG_STR);
    w_if(b, WT_VOID);
        // Hash whole words of the bytes compared by String equality. Strings
        // are padded to a word, so only the last one needs a mask.
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0); w_local_tee(b, 7);
        w_i64_extend_i32_u(b); w_local_set(b, 8);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 7); w_i32_const(b, 8); w_i32_lt_u(b); w_br_if(b, 1);
            w_local_get(b, 8); w_local_get(b, 5); w_i64_load(b, 8); w_i64_xor(b); w_mix_word(b, 8);
            big_step(b, 5, 8); big_step(b, 7, -8); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 7);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_local_get(b, 5); w_i64_load(b, 8);
            w_i64_const(b, -1); w_i32_const(b, 64); w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b); w_i32_sub(b);
            w_i64_extend_i32_u(b); w_i64_shr_u(b); w_i64_and(b); w_i64_xor(b); w_mix_word(b, 8);
        w_end(b);
        w_local_get(b, 8); w_i32_wrap_i64(b); w_local_set(b, 4);
    w_else(b);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 4);
    w_end(b);
    w_loop(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 4); w_local_get(b, 2); w_i32_and(b);
        w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b); w_local_tee(b, 6);
        w_i32_load(b, 0); w_local_tee(b, 7); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 6); w_return(b); w_end(b);
        w_local_get(b, 7); w_i64_load(b, 0); w_local_get(b, 1); w_i64_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 6); w_return(b); w_end(b);
        w_local_get(b, 7); w_i64_load(b, 0); w_local_get(b, 1); w_call(b, rt.fn_seq);
        w_if(b, WT_VOID); w_local_get(b, 6); w_return(b); w_end(b);
        w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 4); w_br(b, 0);
    w_end(b); w_unreachable(b);
    wm_set_func_body(wm, rt.fn_prop_bucket, 6, 1, 0, b[..]);
}

// Allocate the entries and, for indexed tables, two bucket pointers
// per entry. Both growth and first materialization use this layout.
fn w_table_storage(b: u8[>..]&, rt: const RtPlan&, capacity: i64) {
    w_local_get(b, capacity);
    w_i32_const(b, PROP_ENTRY_SIZE + 8); w_i32_const(b, PROP_ENTRY_SIZE);
    w_local_get(b, capacity); w_i32_const(b, PROP_INDEX_MIN); w_i32_ge_u(b); w_select(b);
    w_i32_mul(b); w_call(b, rt.fn_alloc);
}

fn w_index_entry(b: u8[>..]&, rt: const RtPlan&, object: i64, entry: i64) {
    w_local_get(b, object); w_local_get(b, entry); w_i64_load(b, 0); w_call(b, rt.fn_prop_bucket);
    w_local_get(b, entry); w_i32_store(b, 0);
}

// Deferred namespaces ignore symbols and "then". All other property
// queries evaluate the initializer first, even for an absent key.
fn w_touch_module(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, ptr: i64, key: i64) {
    if !rt.has_defer { return; }
    w_local_get(b, ptr); w_i32_load(b, 0); w_i32_const(b, OK_MODULE); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, ptr); w_i32_load(b, 32);
        w_if(b, WT_VOID);
            if key >= 0 {
                w_has_tag_local(b, key, TAG_SYM);
                w_local_get(b, key); w_push_static_str(b, wm, rt, m, "then"); w_call(b, rt.fn_seq);
                w_i32_or(b); w_i32_eqz(b); w_if(b, WT_VOID);
            }
            w_local_get(b, ptr); w_i32_load(b, 32); w_i32_const(b, 2); w_i32_add(b);
            w_call(b, rt.fn_module_load); w_drop(b);
            if key >= 0 { w_end(b); }
        w_end(b);
    w_end(b);
}

fn emit_prop_scan(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_prop_scan >= 0 { return rt.fn_prop_scan; }
    let scan = wm_reserve_func(wm, rt.ty_i32_i64_i32);
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_load(b, 16); w_i32_const(b, PROP_INDEX_MIN); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_prop_bucket); w_i32_load(b, 0); w_return(b);
    w_end(b);

    // Small tables are contiguous. Compare the key first, touching
    // descriptor metadata only for a match. Deleted entries can precede
    // a newer definition of the same name.
    w_local_get(b, 0); w_i32_load(b, 8); w_local_set(b, 3);
    w_local_get(b, 0); w_i32_load(b, 12); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
        w_block(b, WT_VOID);
            w_local_get(b, 3); w_i64_load(b, 0); w_local_tee(b, 4); w_local_get(b, 1); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_has_tag_local(b, 4, TAG_STR); w_has_tag_local(b, 1, TAG_STR); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_load(b, 0);
                w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_ne(b); w_br_if(b, 1);
                w_local_get(b, 4); w_i32_wrap_i64(b); w_local_get(b, 1); w_i32_wrap_i64(b); w_call(b, rt.fn_str_eq);
                w_i32_eqz(b); w_br_if(b, 1);
            w_end(b);
            w_local_get(b, 3); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_DELETED); w_i32_and(b); w_br_if(b, 0);
            w_local_get(b, 3); w_return(b);
        w_end(b);
        w_local_get(b, 3); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_add(b); w_local_set(b, 3);
        w_local_get(b, 2); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 2);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, scan, 2, 1, 0, b[..]);
    rt.fn_prop_scan = scan;
    return scan;
}

// Return the entry address, or zero when absent.
fn emit_rt_prop_find_own(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 object, 1 key, 2 count, 3 descriptor, 4 cache slot, 5 table and count.
    w_local_get(b, 0); w_i32_eqz(b); w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_touch_module(b, wm, rt, m, 0, 1);
    w_lazy_function_find(b, rt, 0, 1);
    w_expand_record(b, rt, 0);
    let scan = emit_prop_scan(wm, rt);
    w_local_get(b, 0); w_i32_load(b, 12); w_local_tee(b, 2); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    // Cache the location (including absence), never a value. Entries
    // are append-only. A new definition changes the count, growth also
    // changes the base, and in-place deletion leaves a tombstone.
    // Only use immutable static keys or symbol IDs, and tables below the
    // scratch allocation range. Collection clears the weak slots.
    w_block(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, 5); w_i32_ge_u(b);
        w_local_get(b, 0); w_i64_load(b, 8); w_local_tee(b, 5); w_i32_wrap_i64(b);
        w_global_get(b, rt.g_gc_end); w_i32_lt_u(b); w_i32_and(b);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_const(b, rt.data_end); w_i32_lt_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_i32_wrap_i64(b);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_xor(b);
            w_i32_const(b, -1640531527); w_i32_mul(b); w_i32_const(b, 32 - PROP_CACHE_BITS); w_i32_shr_u(b);
            w_i32_const(b, PROP_CACHE_SLOT); w_i32_mul(b); w_i32_const(b, rt.prop_cache); w_i32_add(b); w_local_tee(b, 4);
            w_i64_load(b, 0); w_local_get(b, 5); w_i64_eq(b);
            w_local_get(b, 4); w_i64_load(b, 8); w_local_get(b, 1); w_i64_eq(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_i32_load(b, 16); w_local_set(b, 3); w_br(b, 2);
            w_end(b);
            w_local_get(b, 0); w_local_get(b, 1); w_call(b, scan); w_local_set(b, 3);
            w_local_get(b, 4); w_local_get(b, 5); w_i64_store(b, 0);
            w_local_get(b, 4); w_local_get(b, 1); w_i64_store(b, 8);
            w_local_get(b, 4); w_local_get(b, 3); w_i32_store(b, 16);
        w_else(b);
            w_local_get(b, 0); w_local_get(b, 1); w_call(b, scan); w_local_set(b, 3);
        w_end(b);
    w_end(b);
    w_local_get(b, 3); w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_DELETED | PDF_LAZY | PDF_MAPPED | PDF_ARGUMENTS | PDF_CALLER); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_DELETED); w_i32_and(b);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
            w_local_get(b, 3); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_LAZY); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 3); w_call(b, rt.fn_lazy_method); w_end(b);
            w_refresh_own_value(b, rt, 3);
        w_end(b);
    w_end(b);
    w_local_get(b, 3);
    wm_set_func_body(wm, rt.fn_prop_find_own, 3, 1, 0, b[..]);
}

// CreateDataPropertyOrThrow for class fields and custom array species.
// A new key on an extensible ordinary object cannot trigger JS. Reuse
// DefineOwnProperty for existing keys, proxies and exotic receivers.
fn emit_create_data(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_i32_eqz(b);
    w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_property_key(b, rt, 1);
        if rt.fn_shape_append >= 0 {
            w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
            w_if(b, WT_I32); w_local_get(b, 3); w_local_get(b, 1); w_call(b, rt.fn_record_slot);
            w_else(b);
        }
        w_local_get(b, 3); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own);
        if rt.fn_shape_append >= 0 { w_end(b); }
        w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 0); w_return(b);
        w_end(b);
    w_end(b);
    w_define_own_data(b, wm, rt, m, BI_OBJ_DEFINE_PROP, 0, 1, 2, 5, 4);
    wm_set_func_body(wm, rt.fn_create_data, 2, 1, 0, b[..]);
}

// Define an enumerable, writable and configurable data property. The caller
// selects the throwing Object or boolean Reflect operation. Use a private
// null-prototype descriptor so inherited accessors cannot affect conversion.
fn w_define_own_data(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&,
                     builtin: i64, target: i64, key: i64, value: i64, desc: i64, sp: i64) {
    w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_tee(b, desc); w_i32_wrap_i64(b); w_local_set(b, sp);
    let names: const u8[:][4] = ["value", "enumerable", "writable", "configurable"];
    for i in 4 {
        w_local_get(b, sp); w_push_static_str(b, wm, rt, m, names[i]);
        if i == 0 { w_local_get(b, value); } else { w_i64_const(b, JS_TRUE); }
        w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
    }
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, sp); w_local_get(b, target); w_i64_store(b, 0);
    w_local_get(b, sp); w_local_get(b, key); w_i64_store(b, 8);
    w_local_get(b, sp); w_local_get(b, desc); w_i64_store(b, 16);
    w_local_get(b, sp); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, builtin); w_i64_const(b, JS_UNDEF); w_local_get(b, sp); w_i32_const(b, 3); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call_builtin); w_local_get(b, sp); w_global_set(b, rt.g_arg_sp);
}

// rt_prop_def_raw(obj_ptr: i32, key_val: i64, val: i64, pflags: i32) -> void
// Sets or appends own property entry cleanly (growing table if needed).
fn emit_rt_prop_def_raw(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // params: 0=obj_ptr, 1=key_val, 2=val, 3=pflags
    // locals i32: 4=entry, 5=len, 6=cap, 7=new_cap, 8=new_props, 9=old_props
    // Normalize non-symbol key to string!
    w_has_tag_local(b, 1, TAG_STR); w_has_tag_local(b, 1, TAG_SYM); w_i32_or(b); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 1); w_call(b, rt.fn_to_str); w_local_set(b, 1); w_end(b);

    // Naming a new function does not need its table.
    w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_LAZY_FN); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME); w_i64_eq(b);
        w_local_get(b, 3); w_i32_const(b, PDF_CONFIG); w_i32_eq(b); w_i32_and(b);
        w_has_tag_local(b, 2, TAG_STR); w_i32_and(b);
        w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_wrap_i64(b); w_i32_store(b, FN_NAME);
            w_local_get(b, 0); w_i32_load(b, 16); w_i32_const(b, LAZY_LENGTH); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 0); w_i32_const(b, LAZY_NAMED); w_i32_store(b, 16); w_end(b);
            w_return(b);
        w_end(b);
    w_end(b);
    if rt.fn_shape_append >= 0 {
        // An absent key needs no descriptors.
        w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_record_slot); w_local_tee(b, 4); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 3);
                w_return_call(b, rt.fn_prop_append);
            w_end(b);
            // Fields of an extensible record have the default attributes.
            w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_RECORD | OF_FROZEN | OF_SEALED); w_i32_and(b); w_i32_const(b, OF_RECORD); w_i32_eq(b);
            w_local_get(b, 3); w_i32_const(b, PDF_DEFAULT); w_i32_eq(b); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 4); w_local_get(b, 2); w_i64_store(b, 0); w_return(b); w_end(b);
        w_end(b);
    }
    w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 4);
    w_if(b, WT_VOID);
        w_touch_intrinsic_entry(b, rt, 0, 4);
        // An accessor definition detaches the mapping. A data definition
        // updates the shared value before possibly making it read-only.
        w_local_get(b, 3); w_i32_const(b, ~PDF_MAPPED); w_i32_and(b); w_local_set(b, 3);
        w_local_get(b, 4); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_MAPPED); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID); w_write_argument(b, 4, 2); w_end(b);
            w_local_get(b, 3); w_i32_const(b, PDF_ACCESSOR | PDF_WRITABLE); w_i32_and(b);
            w_i32_const(b, PDF_WRITABLE); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 3); w_i32_const(b, PDF_MAPPED); w_i32_or(b); w_local_set(b, 3); w_end(b);
        w_end(b);
        // Update existing entry.
        w_local_get(b, 3); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b);
        w_if(b, WT_VOID);
            // The two halves arrive separately. The first one also drops a
            // data value and its argument cell.
            w_local_get(b, 4); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_store(b, 8);
                w_local_get(b, 4); w_i32_const(b, 0); w_i32_store(b, PROP_SETTER);
            w_end(b);
            // Bit 31 of the attributes marks the setter.
            w_local_get(b, 3); w_i32_const(b, 0); w_i32_lt_s(b);
            w_if(b, WT_VOID); w_store_setter(b, 4, 2);
            w_else(b); w_local_get(b, 4); w_local_get(b, 2); w_i64_store(b, 8);
            w_end(b);
            w_local_get(b, 4); w_local_get(b, 3); w_i32_const(b, 0x7FFFFFFF); w_i32_and(b); w_i32_store(b, PROP_FLAGS);
        w_else(b);
            w_local_get(b, 4); w_local_get(b, 2); w_i64_store(b, 8);
            w_local_get(b, 4); w_local_get(b, 3); w_i32_store(b, PROP_FLAGS);
            w_local_get(b, 3); w_i32_const(b, PDF_MAPPED); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 4); w_i32_const(b, 0); w_i32_store(b, PROP_SETTER); w_end(b);
        w_end(b);
        w_return(b);
    w_end(b);

    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 3);
    w_call(b, rt.fn_prop_append);
    wm_set_func_body(wm, rt.fn_prop_def_raw, 1, 0, 0, b[..]);

    // The key is normalized and known absent. Realm method tables
    // can enter here directly. Keep growth and indexing shared.
    b.clear();
    w_touch_intrinsic(b, rt, 0);
    w_expand_function(b, rt, 0);
    if rt.fn_shape_append >= 0 {
        w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_CHAIN); w_i32_and(b);
        w_if(b, WT_VOID); w_shape_epoch(b, rt); w_end(b);
    }
    if rt.fn_expand_record >= 0 {
        // Reserve space for this insertion during expansion, including
        // the index if the new capacity crosses PROP_INDEX_MIN.
        w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
        w_if(b, WT_VOID);
            // The first new string key can reuse the spare value slot.
            // Copy the key snapshot, never the prequoted JSON tokens.
            // The new snapshot is traced through the object's shape field.
            w_block(b, WT_VOID);
                w_local_get(b, 3); w_i32_const(b, PDF_DEFAULT); w_i32_ne(b); w_br_if(b, 0);
                if rt.fn_shape_append >= 0 {
                    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_call(b, rt.fn_shape_append);
                    w_if(b, WT_VOID); w_return(b); w_end(b);
                }
                w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 0); w_i32_load(b, 12); w_local_tee(b, 5);
                w_local_get(b, 0); w_i32_load(b, 16); w_i32_ge_u(b); w_br_if(b, 0);
                if rt.fn_shape_append >= 0 {
                    // An object that outgrows the shared shapes is likely
                    // a dictionary. Copying its keys each time would not pay.
                    w_local_get(b, 5); w_i32_eqz(b);
                    w_local_get(b, 0); w_i32_load(b, 24); w_i32_const(b, rt.shape_arena); w_i32_sub(b);
                    w_i32_const(b, SHAPE_ARENA_BYTES); w_i32_lt_u(b); w_i32_or(b); w_br_if(b, 0);
                }
                w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_local_tee(b, 6);
                w_i32_const(b, 16); w_i32_add(b); w_call(b, rt.fn_alloc); w_local_tee(b, 7);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
                w_local_get(b, 7); w_i32_const(b, 8); w_i32_add(b);
                w_local_get(b, 0); w_i32_load(b, 24); w_i32_const(b, 8); w_i32_add(b);
                w_local_get(b, 6); w_memory_copy(b);
                w_local_get(b, 7); w_local_get(b, 6); w_i32_add(b); w_local_get(b, 1); w_i64_store(b, 8);
                w_local_get(b, 0); w_local_get(b, 7); w_i32_store(b, 24);
                w_local_get(b, 0); w_i64_extend_i32_u(b); w_local_get(b, 2); w_call(b, rt.fn_literal_field); w_drop(b);
                w_return(b);
            w_end(b);
            w_local_get(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_expand_record);
        w_end(b);
    }
    w_local_get(b, 0); w_i32_load(b, 12); w_local_set(b, 5);
    w_local_get(b, 0); w_i32_load(b, 16); w_local_set(b, 6);
    w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 6); w_i32_eqz(b);
        // A builtin normally owns just length and name. Small records
        // also dominate ordinary object creation. Grow on demand.
        w_if(b, WT_I32);
            w_i32_const(b, 2); w_i32_const(b, 4);
            w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_eq(b); w_select(b);
        w_else(b);
            // Double power-of-two capacities. A strict function's three
            // inline slots grow to four before the table can be indexed.
            w_i32_const(b, 1); w_i32_const(b, 32); w_local_get(b, 6); w_i32_clz(b);
            w_i32_sub(b); w_i32_shl(b);
        w_end(b);
        w_local_set(b, 7);
        w_table_storage(b, rt, 7); w_local_set(b, 8);
        w_local_get(b, 0); w_i32_load(b, 8); w_local_tee(b, 9);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_local_get(b, 9);
            w_local_get(b, 5); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b);
            w_memory_copy(b);
            // The GC scans the whole object. Drop the obsolete inline
            // values so replaced properties cannot keep old objects alive.
            w_local_get(b, 9); w_local_get(b, 0); w_i32_sub(b);
            w_i32_const(b, 64); w_i32_const(b, 48);
            w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_eq(b); w_select(b); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i32_const(b, 0);
                w_local_get(b, 5); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_memory_fill(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 0); w_local_get(b, 8); w_i32_store(b, 8);
        w_local_get(b, 0); w_local_get(b, 7); w_i32_store(b, 16);
        w_local_get(b, 7); w_local_tee(b, 6); w_i32_const(b, PROP_INDEX_MIN); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            // The entries moved. Rebuild buckets using their new addresses.
            w_i32_const(b, 0); w_local_set(b, 9);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 8); w_local_get(b, 9); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b);
                w_local_tee(b, 4); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_DELETED); w_i32_and(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_index_entry(b, rt, 0, 4); w_end(b);
                w_local_get(b, 9); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 9); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 0); w_i32_load(b, 8);
    w_local_get(b, 5); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b);
    w_local_tee(b, 4);
    w_local_get(b, 1); w_i64_store(b, 0);
    w_local_get(b, 6); w_i32_const(b, PROP_INDEX_MIN); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_index_entry(b, rt, 0, 4); w_end(b);
    // Bit 31 marks a setter, whose property has no getter yet.
    w_local_get(b, 4); w_local_get(b, 3); w_i32_const(b, 0x7FFFFFFF); w_i32_and(b); w_i64_extend_i32_u(b); w_i64_store(b, PROP_FLAGS);
    w_local_get(b, 3); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_store(b, 8);
        w_store_setter(b, 4, 2);
    w_else(b); w_local_get(b, 4); w_local_get(b, 2); w_i64_store(b, 8);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 12);
    wm_set_func_body(wm, rt.fn_prop_append, 6, 0, 0, b[..]);
}

// CanonicalNumericIndexString distinguishes ordinary properties (-1)
// from numeric keys which can never be valid element indices (-2).
fn emit_rt_typed_index(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_has_tag_local(b, 0, TAG_SYM);
    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    emit_try_index(b, rt, 0, 3); w_local_tee(b, 1); w_i32_const(b, 0); w_i32_ge_s(b);
    w_if(b, WT_VOID); w_local_get(b, 1); w_return(b); w_end(b);
    w_is_num_local(b, 0);
    w_if(b, WT_VOID); w_i32_const(b, -2); w_return(b); w_end(b);
    w_property_key(b, rt, 0);
    w_has_tag_local(b, 0, TAG_SYM);
    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    // Avoid numeric parsing and reformatting for ordinary method names.
    w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load8_u(b, 8); w_local_tee(b, 1);
    w_i32_const(b, 48); w_i32_sub(b); w_i32_const(b, 9); w_i32_gt_u(b);
    w_local_get(b, 1); w_i32_const(b, 45); w_i32_ne(b); w_i32_and(b);
    w_local_get(b, 1); w_i32_const(b, 73); w_i32_ne(b); w_i32_and(b);
    w_local_get(b, 1); w_i32_const(b, 78); w_i32_ne(b); w_i32_and(b);
    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "-0"); w_call(b, rt.fn_seq);
    w_if(b, WT_VOID); w_i32_const(b, -2); w_return(b); w_end(b);
    w_local_get(b, 0); w_call(b, rt.fn_to_num); w_call(b, rt.fn_box_f64); w_local_tee(b, 2);
    w_call(b, rt.fn_to_str); w_local_get(b, 0); w_call(b, rt.fn_seq); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    emit_try_index(b, rt, 2, 3); w_local_tee(b, 1); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_I32); w_i32_const(b, -2); w_else(b); w_local_get(b, 1); w_end(b);
    wm_set_func_body(wm, rt.fn_typed_index, 1, 1, 1, b[..]);
}

fn w_typed_immutable(b: u8[>..]&, ptr: i64) {
    w_local_get(b, ptr); w_i32_load(b, 40); w_i32_load(b, 20);
    w_i32_const(b, OF_IMMUTABLE); w_i32_and(b);
}

// Reject canonical numeric keys before value conversion or index
// validation, including writes through an immutable prototype.
fn w_typed_check_write(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, ptr: i64) {
    w_typed_immutable(b, ptr);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Immutable ArrayBuffer"); w_end(b);
        w_local_get(b, 2); w_return(b);
    w_end(b);
}

fn w_valid_typed_index(b: u8[>..]&, rt: const RtPlan&, ptr: i64, idx: i64) {
    w_local_get(b, idx); w_i32_const(b, 0); w_i32_ge_s(b);
    w_local_get(b, idx); w_local_get(b, ptr); w_call(b, rt.fn_typed_length); w_i32_lt_s(b); w_i32_and(b);
}

// Helper: try parsing a numeric array index (>= 0) from key_val (number or string); leaves i32 (-1 if not index).
fn emit_try_index(b: u8[>..]&, rt: const RtPlan&, key_loc: i64, tmp_f: i64) {
    // Returns i32 on stack (-1 if not a valid non-negative integer index).
    w_is_num_local(b, key_loc);
    w_if(b, WT_I32);
        w_local_get(b, key_loc); w_f64_reinterpret_i64(b); w_local_tee(b, tmp_f);
        w_f64_const(b, 0.0); w_f64_ge(b);
        w_local_get(b, tmp_f); w_f64_const(b, 2147483647.0); w_f64_lt(b); w_i32_and(b);
        w_local_get(b, tmp_f); w_f64_floor(b); w_local_get(b, tmp_f); w_f64_eq(b); w_i32_and(b);
        w_if(b, WT_I32); w_local_get(b, tmp_f); w_i32_trunc_sat_f64_s(b);
        w_else(b); w_i32_const(b, -1);
        w_end(b);
    w_else(b);
        w_has_tag_local(b, key_loc, TAG_STR);
        w_if(b, WT_I32);
            w_local_get(b, key_loc); w_i32_wrap_i64(b); w_call(b, rt.fn_index_key);
        w_else(b); w_i32_const(b, -1);
        w_end(b);
    w_end(b);
}

// [[Get]], [[Set]], [[HasProperty]] and [[Delete]] must check the target
// after a successful trap. Use its internal methods even for nested proxies.
fn emit_rt_proxy_check(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 target, 1 key, 2 result/value, 3 operation, 4 sp, 5 descriptor, 6 field
    w_builtin_pair(b, rt, BI_OBJ_GET_OWN_DESC, 0, 1, 4); w_local_tee(b, 5);
    w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
    w_local_get(b, 5); w_push_static_str(b, wm, rt, m, "configurable"); w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_bool);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, PROXY_HIDE); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_builtin_one(b, rt, BI_OBJ_IS_EXTENSIBLE, 0, 4); w_i64_const(b, JS_FALSE); w_i64_eq(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot hide a property of a non-extensible target"); w_end(b);
        w_end(b);
        w_local_get(b, 2); w_return(b);
    w_end(b);
    w_local_get(b, 3); w_i32_const(b, PROXY_HIDE); w_i32_eq(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot hide a non-configurable property"); w_end(b);
    w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_local_get(b, 5); w_call(b, rt.fn_in);
    w_i64_const(b, JS_TRUE); w_i64_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_push_static_str(b, wm, rt, m, "writable"); w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_bool); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_call(b, rt.fn_prop_get); w_local_set(b, 6);
            w_builtin_pair(b, rt, BI_OBJ_IS, 2, 6, 4); w_i64_const(b, JS_FALSE); w_i64_eq(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Proxy violated a read-only property"); w_end(b);
        w_end(b);
    w_else(b);
        w_local_get(b, 5); w_local_get(b, 3); w_i32_const(b, PROXY_SET); w_i32_eq(b);
        w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "set"); w_else(b); w_push_static_str(b, wm, rt, m, "get"); w_end(b);
        w_call(b, rt.fn_prop_get); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 3); w_i32_const(b, PROXY_SET); w_i32_eq(b);
        w_local_get(b, 2); w_i64_const(b, JS_UNDEF); w_i64_ne(b); w_i32_or(b); w_i32_and(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Proxy violated a non-configurable accessor"); w_end(b);
    w_end(b);
    w_local_get(b, 2);
    wm_set_func_body(wm, rt.fn_proxy_check, 1, 2, 0, b[..]);
}

// [[Set]] needs the original receiver even when found on a prototype.
// Reflect.set returns the success bit. Assignment returns the assigned value.
fn w_store_with_receiver(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, ptr: i64, key: i64) {
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 10);
    w_local_get(b, ptr); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_i64_store(b, 0);
    w_local_get(b, 10); w_local_get(b, key); w_i64_store(b, 8);
    w_local_get(b, 10); w_local_get(b, 2); w_i64_store(b, 16);
    w_local_get(b, 10); w_local_get(b, 0); w_i64_store(b, 24);
    w_local_get(b, 10); w_i32_const(b, 32); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, BI_REFLECT_SET); w_i64_const(b, JS_UNDEF); w_local_get(b, 10); w_i32_const(b, 4); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call_builtin); w_i64_const(b, JS_FALSE); w_i64_eq(b);
    w_local_get(b, 10); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 3); w_i32_and(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Property assignment was rejected"); w_end(b);
    w_local_get(b, 2); w_return(b);
}

// Normalize observable object keys before the array, proxy and ordinary
// object paths diverge. Leave primitive numeric indices on the fast path.
fn w_object_key(b: u8[>..]&, rt: const RtPlan&, loc: i64) {
    w_is_objlike_local(b, loc);
    w_if(b, WT_VOID); w_local_get(b, loc); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, loc); w_end(b);
}

fn w_property_key(b: u8[>..]&, rt: const RtPlan&, loc: i64) {
    w_object_key(b, rt, loc);
    w_has_tag_local(b, loc, TAG_STR); w_has_tag_local(b, loc, TAG_SYM); w_i32_or(b); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, loc); w_call(b, rt.fn_to_str); w_local_set(b, loc); w_end(b);
}

// Dense elements and length are outside the ordinary property table.
// The initial lookup can use the numeric key directly. Prototypes see the normalized key.
// +24 bounds the initialized dense prefix, +36 records a sparse tail.
// The logical length is the larger of the two, including holes.
fn w_array_length(b: u8[>..]&, ptr: i64) {
    w_local_get(b, ptr); w_i32_load(b, 24); w_local_get(b, ptr); w_i32_load(b, 36);
    w_local_get(b, ptr); w_i32_load(b, 24); w_local_get(b, ptr); w_i32_load(b, 36); w_i32_gt_u(b); w_select(b);
}

fn w_length_locked(b: u8[>..]&, ptr: i64) {
    w_local_get(b, ptr); w_i32_load(b, 20); w_i32_const(b, OF_LENGTH_LOCKED | OF_FROZEN); w_i32_and(b);
    w_i32_eqz(b); w_i32_eqz(b);
}

// ArraySetLength for a validated uint32 length. If a non-configurable
// element blocks shrinking, only larger indices have been deleted.
fn emit_rt_arr_resize(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 ptr, 1 requested, 2 final, 3 cursor, 4 entry, 5 index, 6 flags.
    w_touch_intrinsic(b, rt, 0);
    w_local_get(b, 1); w_local_set(b, 2);
    w_local_get(b, 1); w_array_length(b, 0); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_SEALED); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_load(b, 24); w_local_set(b, 3);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 1); w_i32_le_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_i32_load(b, 32); w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b);
                w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0); w_i64_const(b, JS_HOLE); w_i64_ne(b);
                w_if(b, WT_VOID); w_local_get(b, 3); w_local_set(b, 2); w_br(b, 2); w_end(b);
                w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 3); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
        // Find the highest blocker first, then remove only entries above it.
        for pass in 2 {
            w_i32_const(b, 0); w_local_set(b, 3);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 0); w_i32_load(b, 12); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_i32_load(b, 8); w_local_get(b, 3); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b);
                w_local_tee(b, 4); w_i32_load(b, PROP_FLAGS); w_local_tee(b, 6); w_i32_const(b, PDF_DELETED); w_i32_and(b); w_i32_eqz(b);
                w_local_get(b, 4); w_i64_load(b, 0); w_i64_const(b, TAG_MASK); w_i64_and(b); w_i64_const(b, TAG_STR); w_i64_eq(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 4); w_i32_load(b, 0); w_call(b, rt.fn_index_key); w_local_tee(b, 5);
                    w_i32_const(b, -1); w_i32_ne(b);
                    w_local_get(b, 5); w_local_get(b, 2); w_i32_ge_u(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        if pass == 0 {
                            w_local_get(b, 6); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_eqz(b);
                            w_if(b, WT_VOID); w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 2); w_end(b);
                        } else {
                            w_local_get(b, 4); w_local_get(b, 6); w_i32_const(b, PDF_DELETED); w_i32_or(b); w_i32_store(b, PROP_FLAGS);
                        }
                    w_end(b);
                w_end(b);
                w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3); w_br(b, 0);
            w_end(b); w_end(b);
        }
        w_local_get(b, 2); w_local_get(b, 0); w_i32_load(b, 24); w_i32_lt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_local_get(b, 2); w_i32_store(b, 24); w_end(b);
    w_end(b);
    // Only a length past the dense elements is recorded.
    w_local_get(b, 0);
    w_i32_const(b, 0); w_local_get(b, 2); w_local_get(b, 2); w_local_get(b, 0); w_i32_load(b, 24); w_i32_eq(b); w_select(b);
    w_i32_store(b, 36);
    w_local_get(b, 2); w_local_get(b, 1); w_i32_eq(b);
    wm_set_func_body(wm, rt.fn_arr_resize, 5, 0, 0, b[..]);
}

fn w_array_lookup(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: i64) {
    emit_try_index(b, rt, key, 11);
    w_local_tee(b, 5); w_i32_const(b, 0); w_i32_ge_s(b);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 3); w_i32_load(b, 24); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_load(b, 32);
            w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
            w_i64_load(b, 0); w_local_tee(b, 10);
            w_i64_const(b, JS_HOLE); w_i64_ne(b);
            w_if(b, WT_VOID); w_local_get(b, 10); w_return(b); w_end(b);
        w_end(b);
        // Holes may have descriptors or inherited values.
    w_end(b);
    w_has_tag_local(b, key, TAG_STR);
    w_if(b, WT_VOID);
        w_local_get(b, key); w_i32_wrap_i64(b);
        w_i32_const(b, rt_static_str_atom(wm, rt, m, ATOM_LENGTH));
        w_call(b, rt.fn_str_eq);
        w_if(b, WT_VOID);
            w_array_length(b, 3);
            w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
    w_end(b);
}

fn w_private_key(b: u8[>..]&, key: i64) {
    w_local_get(b, key); w_i64_const(b, TAG_MASK | PRIVATE_KEY); w_i64_and(b);
    w_i64_const(b, TAG_SYM | PRIVATE_KEY); w_i64_eq(b);
}

// Decorators reach private names through the ordinary operators.
fn w_private_access(b: u8[>..]&, rt: const RtPlan&, write: bool) {
    if rt.fn_define_private < 0 { return; }
    w_private_key(b, 1);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 1); if write { w_local_get(b, 2); } w_i32_const(b, 0);
        w_return_call(b, if write { rt.fn_private_set } else { rt.fn_private_get });
    w_end(b);
}

// Local 3 is a typed view, local 4 is scratch. The receiver and the
// intermediate prototype must not shadow the shared typed array property.
fn w_u8_prototype_guard(b: u8[>..]&, rt: const RtPlan&, miss: i64) {
    w_local_get(b, 3); w_i32_load(b, 28); w_i32_const(b, TAK_U8); w_i32_ne(b); w_br_if(b, miss);
    w_local_get(b, 3); w_i32_load(b, 12); w_br_if(b, miss);
    w_local_get(b, 3); w_i32_load(b, 4); w_local_tee(b, 4);
    w_global_get(b, rt.g_tarr_first + TAK_U8 - 1); w_i32_ne(b); w_br_if(b, miss);
    w_local_get(b, 4); w_i32_load(b, 12); w_global_get(b, rt.g_u8_keys); w_i32_ne(b); w_br_if(b, miss);
    w_local_get(b, 4); w_i32_load(b, 4); w_global_get(b, rt.g_tarr_proto); w_i32_ne(b); w_br_if(b, miss);
}

// A named read can reuse a slot across records with the same key order.
// Check the current table, key and descriptor on every hit so growth,
// deletion, prototype changes, and GC never require invalidation.
fn emit_cached_get(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 receiver, 1 non-index name other than length, 2 cache address,
    // 3 property owner, 4 slot number, 5 candidate entry.
    let fast = rt.fn_shape_append >= 0;
    if fast { w_read_cache(b, rt, 3, 4, 5, 6, READ_GET); }
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_OBJ);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_local_tee(b, 4);
            w_local_get(b, 3); w_i32_load(b, 12); w_i32_eqz(b); w_i32_or(b);
            w_if(b, WT_VOID);
                if rt.u8_set_key != 0 {
                    w_local_get(b, 4); w_i32_const(b, OK_TARR); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 1); w_i64_const(b, TAG_STR | rt.u8_set_key); w_i64_ne(b); w_br_if(b, 3);
                        w_u8_prototype_guard(b, rt, 3);
                        // Probe the live descriptor below. Accessors still
                        // receive the view, and replacements remain visible.
                        w_global_get(b, rt.g_tarr_proto); w_local_set(b, 3); w_br(b, 1);
                    w_end(b);
                }
                // Only ordinary named property semantics. A zero descriptor
                // count proves there is no own property to shadow the read.
                let kinds = (1 << OK_ORD) | (1 << OK_MAP) | (1 << OK_SET) | (1 << OK_WEAK_MAP) | (1 << OK_WEAK_SET) |
                            (1 << OK_PROMISE) | (1 << OK_DATE) | (1 << OK_ARRAY_ITER) | (1 << OK_MAP_ITER) | (1 << OK_SET_ITER);
                w_local_get(b, 4); w_i32_const(b, 32); w_i32_ge_u(b); w_br_if(b, 2);
                w_i32_const(b, kinds); w_local_get(b, 4); w_i32_shr_u(b); w_i32_const(b, 1); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 2);
                w_local_get(b, 3); w_i32_load(b, 12); w_br_if(b, 2);
                w_local_get(b, 3); w_i32_load(b, 4); w_local_tee(b, 3); w_i32_eqz(b); w_br_if(b, 2);
                w_local_get(b, 3); w_i32_load(b, 0); w_br_if(b, 2);
            w_end(b);
        w_else(b);
            w_has_tag_local(b, 0, TAG_STR);
            w_if(b, WT_VOID); w_global_get(b, rt.g_str_proto); w_local_set(b, 3);
            w_else(b);
                w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 3);
                w_has_tag_local(b, 0, TAG_FN);
                w_if(b, WT_VOID);
                    // Functions normally have own name and length descriptors.
                    // Check for shadows before probing Function.prototype.
                    w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 3);
                    w_local_get(b, 3); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 5);
                    w_if(b, WT_VOID);
                        w_local_get(b, 5); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b); w_br_if(b, 4);
                        w_local_get(b, 5); w_i64_load(b, 8); w_return(b);
                    w_end(b);
                    w_local_get(b, 3); w_i32_load(b, 4); w_local_tee(b, 3); w_global_get(b, rt.g_fn_proto); w_i32_ne(b); w_br_if(b, 3);
                w_else(b);
                    w_has_tag_local(b, 0, TAG_ARR); w_i32_eqz(b); w_br_if(b, 3);
                    w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 3);
                    w_local_get(b, 3); w_i32_load(b, 12); w_br_if(b, 3);
                    w_local_get(b, 3); w_i32_load(b, 4); w_local_tee(b, 3); w_global_get(b, rt.g_arr_proto); w_i32_ne(b); w_br_if(b, 3);
                w_end(b);
            w_end(b);
        w_end(b);
        if rt.fn_record_slot >= 0 {
            w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
            w_if(b, WT_VOID);
                // Reuse the same field index for compact records. Check the
                // live snapshot and initialized prefix before reading a value.
                w_local_get(b, 2); w_i32_load(b, 0); w_local_tee(b, 4); w_local_get(b, 3); w_i32_load(b, 12); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 3); w_i32_load(b, 24); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_local_tee(b, 5);
                    w_i32_add(b); w_i64_load(b, 8); w_local_get(b, 1); w_i64_eq(b);
                    w_if(b, WT_VOID);
                        if rt.fn_text_slot >= 0 {
                            w_local_get(b, 3); w_local_get(b, 5); w_i32_add(b); w_i64_load(b, RECORD_VALUE_OFFSET); w_marked_text(b); w_i32_eqz(b);
                            w_if(b, WT_VOID);
                        }
                        w_local_get(b, 3); w_local_get(b, 5); w_i32_add(b); w_i64_load(b, RECORD_VALUE_OFFSET); w_return(b);
                        if rt.fn_text_slot >= 0 { w_end(b); }
                    w_end(b);
                w_end(b);
                w_local_get(b, 3); w_local_get(b, 1); w_call(b, rt.fn_record_slot); w_local_tee(b, 5); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 2); w_local_get(b, 5); w_local_get(b, 3); w_i32_sub(b); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_sub(b);
                w_i32_const(b, 3); w_i32_shr_u(b); w_i32_store(b, 0);
                w_local_get(b, 5); w_i64_load(b, 0); w_return(b);
            w_end(b);
        }
        w_local_get(b, 2); w_i32_load(b, 0); w_local_tee(b, 4); w_local_get(b, 3); w_i32_load(b, 12); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_load(b, 8); w_local_get(b, 4); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b);
            w_local_tee(b, 5); w_i64_load(b, 0); w_local_get(b, 1); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED | PDF_ARGUMENTS | PDF_CALLER | PDF_LAZY | PDF_MAPPED); w_i32_and(b); w_br_if(b, 2);
                w_local_get(b, 5); w_i64_load(b, 8); w_return(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 3); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 5); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 5); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b); w_br_if(b, 0);
        w_local_get(b, 2); w_local_get(b, 5); w_local_get(b, 3); w_i32_load(b, 8); w_i32_sub(b);
        w_i32_const(b, PROP_ENTRY_SIZE); w_i32_div_u(b); w_i32_store(b, 0);
        w_local_get(b, 5); w_i64_load(b, 8); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_return_call(b, rt.fn_prop_get);
    wm_set_func_body(wm, rt.fn_cached_get, 3, if fast { 1 } else { 0 }, 0, b[..]);

    if rt.fn_named_get >= 0 {
        // params: 0=receiver, 1=static name; locals as in w_read_cache
        b.clear();
        w_read_cache(b, rt, 2, 3, 4, 5, READ_GET);
        w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 0); w_return_call(b, rt.fn_get_receiver);
        wm_set_func_body(wm, rt.fn_named_get, 3, 1, 0, b[..]);
    }
    if rt.fn_ic_get >= 0 {
        // Monomorphic inline cache miss handler. Populates +0 (expected flags|shape)
        // and +8 (value byte offset) for exact OF_RECORD hits, else falls back to +12.
        b.clear();
        // params: 0=recv(i64), 1=key(i64), 2=ic_addr(i32); locals i32: 3=ptr, 4=val_addr, 5=shape
        if fast { w_read_cache(b, rt, 3, 4, 5, 6, READ_INLINE); } else if rt.fn_record_slot >= 0 {
            w_has_tag_local(b, 0, TAG_OBJ);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3);
                w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 3); w_local_get(b, 1); w_call(b, rt.fn_record_slot); w_local_tee(b, 4);
                    w_if(b, WT_VOID);
                        w_local_get(b, 3); w_i32_load(b, 24); w_local_tee(b, 5);
                        w_i32_load(b, 0); w_local_get(b, 3); w_i32_load(b, 12); w_i32_eq(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 2);
                            w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b);
                            w_i64_const(b, OF_RECORD); w_i64_or(b);
                            w_i64_store(b, 0);
                            w_local_get(b, 2); w_local_get(b, 4); w_local_get(b, 3); w_i32_sub(b); w_i32_store(b, 8);
                        w_end(b);
                        w_local_get(b, 4); w_i64_load(b, 0); w_return(b);
                    w_end(b);
                w_end(b);
            w_end(b);
        }
        w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 12); w_i32_add(b);
        w_return_call(b, rt.fn_cached_get);
        wm_set_func_body(wm, rt.fn_ic_get, 3, if fast { 1 } else { 0 }, 0, b[..]);
    }
}

// Only primitive strings and real arrays have intrinsic length semantics
// here. Proxies, boxed strings, typed views and user objects need Get.
fn emit_length_get(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // param 0: val(i64); locals i32: 1=ptr, 2=len
    w_has_tag_local(b, 0, TAG_ARR);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_array_length(b, 1); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
        w_end(b);
    w_end(b);
    w_has_tag_local(b, 0, TAG_STR);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_load(b, 0); w_local_tee(b, 2);
        w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        w_local_get(b, 2); w_i32_const(b, 16); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i32_const(b, 8); w_i32_le_u(b);
            w_if(b, WT_I32);
                w_local_get(b, 1); w_i64_load(b, 8);
                w_i32_const(b, 8); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
                w_i64_extend_i32_u(b); w_i64_shl(b);
                w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_eqz(b);
            w_else(b);
                w_local_get(b, 1); w_i64_load(b, 8);
                w_local_get(b, 1); w_local_get(b, 2); w_i32_add(b); w_i64_load(b, 0); w_i64_or(b);
                w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_eqz(b);
            w_end(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 1); w_i32_const(b, -1); w_call(b, rt.fn_utf16_at);
        w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
    w_end(b);
    w_has_tag_local(b, 0, TAG_OBJ);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_load(b, 0); w_local_tee(b, 2); w_i32_const(b, OK_ARGS); w_i32_eq(b);
        w_if(b, WT_VOID);
            // The entry after the elements.
            w_local_get(b, 1); w_i32_load(b, 8); w_local_get(b, 1); w_i32_load(b, 24); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b);
            w_local_tee(b, 1); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 1); w_i64_load(b, 8); w_return(b); w_end(b);
        w_end(b);
        if rt.fn_named_get >= 0 {
            w_local_get(b, 2); w_i32_const(b, OK_TARR); w_i32_eq(b);
            w_if(b, WT_VOID);
                if rt.g_intrinsic_dirty >= 0 {
                    w_block(b, WT_VOID);
                        // The getter of %TypedArray%.prototype on a view that
                        // neither hides it nor can change its length.
                        w_global_get(b, rt.g_intrinsic_dirty); w_local_get(b, 1); w_i32_load(b, 12); w_i32_or(b); w_br_if(b, 0);
                        w_local_get(b, 1); w_i32_load(b, 4); w_local_tee(b, 2); w_i32_eqz(b); w_br_if(b, 0);
                        w_local_get(b, 2); w_i32_load(b, 20); w_i32_const(b, OF_VIEW_PROTO); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
                        w_local_get(b, 1); w_i32_load(b, 40); w_i32_load(b, 20); w_i32_const(b, OF_DETACHED | OF_RESIZABLE | OF_SHARED); w_i32_and(b); w_br_if(b, 0);
                        w_local_get(b, 1); w_i32_load(b, 24); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
                    w_end(b);
                }
                w_local_get(b, 0); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_return_call(b, rt.fn_named_get);
            w_end(b);
        }
    w_end(b);
    w_local_get(b, 0); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_call(b, rt.fn_prop_get);
    wm_set_func_body(wm, rt.fn_length_get, 2, 0, 0, b[..]);
}

// Static byteLength sites share the ordinary cache on a miss. Only a
// Uint8Array with the original prototype chain can skip property dispatch.
fn emit_byte_length_get(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 receiver, 1 key, 2 cache address, 3 view, 4 prototype, 5 entry, 6 getter.
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0);
        w_i32_const(b, OK_TARR); w_i32_ne(b); w_br_if(b, 0);
        w_u8_prototype_guard(b, rt, 0);
        // Reload the descriptor after growth and reject deletions and replacements.
        w_global_get(b, rt.g_tarr_proto); w_i32_load(b, 8); w_global_get(b, rt.g_byte_length_offset); w_i32_add(b);
        w_local_tee(b, 5); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b);
        w_i32_const(b, PDF_ACCESSOR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 5); w_i64_load(b, 8); w_local_set(b, 6);
        w_intrinsic_guard(b, rt, 6, 4, BI_TARR_BYTES);
        // One byte per element. Detached and out-of-bounds views report zero.
        w_local_get(b, 3); w_call(b, rt.fn_typed_length); w_local_tee(b, 4); w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        w_local_get(b, 4); buffer_result(b, rt);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_call(b, rt.fn_cached_get);
    wm_set_func_body(wm, rt.fn_byte_length_get, 3, 1, 0, b[..]);
}

// Both property dispatch and the loop reader arrive with the validated
// index in local 5, element kind in 6 and offset-adjusted data in 8.
// Floating point results must pass through the NaN canonicalizer.
fn w_typed_number_load(b: u8[>..]&, rt: const RtPlan&) {
    // One arm per kind, entered through a table. Anything above is a float.
    let arms: i64[8] = [0, TAK_I8, TAK_U8, TAK_I16, TAK_U16, TAK_I32, TAK_U32, TAK_F32];
    let shifts: i64[8] = [3, 0, 0, 1, 1, 2, 2, 2];
    for i in arms.len { w_block(b, WT_VOID); }
    w_local_get(b, 6); b.push(0x0E); wb_u32(b, TAK_F32 + 1);
    for kind in TAK_F32 + 1 {
        var arm: i64 = 0;
        for i in arms.len { if arms[i] == (if kind == TAK_U8C { TAK_U8 } else { kind }) { arm = i; } }
        wb_u32(b, arms.len - 1 - arm);
    }
    wb_u32(b, arms.len - 1);
    var i = arms.len;
    while i > 0 {
        i -= 1;
        w_end(b);
        let kind = arms[i];
        w_local_get(b, 8); w_local_get(b, 5);
        if shifts[i] > 0 { w_i32_const(b, shifts[i]); w_i32_shl(b); }
        w_i32_add(b);
        if kind == TAK_I8 { w_i32_load8_s(b, 0); w_f64_convert_i32_s(b); }
        else if kind == TAK_U8 { w_i32_load8_u(b, 0); w_f64_convert_i32_u(b); }
        else if kind == TAK_I16 { w_i32_load16_s(b, 0); w_f64_convert_i32_s(b); }
        else if kind == TAK_U16 { w_i32_load16_u(b, 0); w_f64_convert_i32_u(b); }
        else if kind == TAK_I32 { w_i32_load(b, 0); w_f64_convert_i32_s(b); }
        else if kind == TAK_U32 { w_i32_load(b, 0); w_f64_convert_i32_u(b); }
        else {
            if kind == TAK_F32 { w_f32_load(b, 0); w_f64_promote_f32(b); } else { w_f64_load(b, 0); }
            w_i64_reinterpret_f64(b); w_local_set(b, 9);
            w_i64_const(b, CANON_NAN); w_local_get(b, 9);
            w_local_get(b, 9); w_f64_reinterpret_i64(b); w_local_get(b, 9); w_f64_reinterpret_i64(b); w_f64_ne(b); w_select(b);
            w_return(b); continue;
        }
        w_i64_reinterpret_f64(b); w_return(b);
    }
}

// The element tag check also rejects holes, including indexed accessors
// stored in the descriptor table instead of the dense backing store.
fn w_project_element(b: u8[>..]&, arr: i64, index: i64, mask: i64, tag: i64, ptr: i64, value: i64) {
    w_has_tag_local(b, arr, TAG_ARR); w_i32_eqz(b); w_br_if(b, 1);
    w_local_get(b, arr); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i32_load(b, 0);
    w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 1);
    w_local_get(b, ptr); w_i32_load(b, 24); w_i32_const(b, mask); w_i32_le_u(b); w_br_if(b, 1);
    w_local_get(b, index); w_i32_const(b, mask); w_i32_and(b); w_local_set(b, ptr);
    w_dense_item(b, arr, ptr); w_local_set(b, value);
    w_has_tag_local(b, value, tag); w_i32_eqz(b); w_br_if(b, 1);
}

// Probe rows[index & row_mask][keys[index & key_mask]] without calling JS
// or allocating. A miss exits the probe loop and its enclosing block.
fn w_project_read(b: u8[>..]&, rt: const RtPlan&, rows: i64, keys: i64, index: i64,
                  row_mask: i64, key_mask: i64, obj: i64, key: i64, slot: i64) {
    w_project_element(b, rows, index, row_mask, TAG_OBJ, slot, key);
    w_local_get(b, key); w_i32_wrap_i64(b); w_local_tee(b, obj); w_i32_load(b, 0);
    w_i32_const(b, OK_ORD); w_i32_ne(b); w_br_if(b, 1);
    w_project_element(b, keys, index, key_mask, TAG_STR, slot, key);

    // Use the raw table scan to avoid expanding a packed record or
    // refreshing a live binding. Only ordinary own data is eligible.
    w_local_get(b, obj); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
    w_if(b, WT_I32);
        if rt.fn_record_slot >= 0 {
            w_local_get(b, obj); w_local_get(b, key); w_call(b, rt.fn_record_slot);
        } else {
            w_i32_const(b, 0);
        }
    w_else(b);
        w_local_get(b, obj); w_local_get(b, key); w_call(b, rt.fn_prop_scan);
        w_local_tee(b, slot); w_i32_eqz(b); w_br_if(b, 2);
        w_local_get(b, slot); w_i32_load(b, PROP_FLAGS); w_i32_const(b, ~PDF_DEFAULT); w_i32_and(b); w_br_if(b, 2);
        w_local_get(b, slot); w_i32_const(b, 8); w_i32_add(b);
    w_end(b);
    w_local_tee(b, slot); w_i32_eqz(b); w_br_if(b, 1);
    w_local_get(b, slot); w_i64_load(b, 0); w_local_set(b, key);
    w_is_num_local(b, key); w_i32_eqz(b); w_br_if(b, 1);
    w_local_get(b, key);
}

// An exact uint32 round trip from key 1 to index 5 rejects NaN-boxed
// tags, fractions and negative keys while accepting numeric -0.
fn w_numeric_index_guard(b: u8[>..]&) {
    w_local_get(b, 1); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_u(b);
    w_local_tee(b, 5); w_f64_convert_i32_u(b);
    w_local_get(b, 1); w_f64_reinterpret_i64(b); w_f64_ne(b); w_br_if(b, 0);
}

// Overwrite an existing element of an ordinary array, or leave the
// enclosing block before any effect. A hole may have a setter behind it.
fn w_dense_store(b: u8[>..]&, obj: i64, key: i64, value: i64, ptr: i64, index: i64, number: i64) {
    w_has_tag_local(b, obj, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, key); w_f64_reinterpret_i64(b); w_local_tee(b, number);
    w_i32_trunc_sat_f64_u(b); w_local_tee(b, index); w_f64_convert_i32_u(b);
    w_local_get(b, number); w_f64_ne(b); w_br_if(b, 0);
    w_local_get(b, obj); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
    // Neither named properties nor any restriction or intrinsic mark.
    w_local_get(b, ptr); w_i32_load(b, 12); w_local_get(b, ptr); w_i32_load(b, 20); w_i32_or(b); w_br_if(b, 0);
    w_local_get(b, index); w_local_get(b, ptr); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 0);
    w_local_get(b, ptr); w_i32_load(b, 32); w_local_get(b, index); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
    w_local_tee(b, ptr); w_i64_load(b, 0); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
    w_local_get(b, ptr); w_local_get(b, value); w_i64_store(b, 0);
}

// (object, key, value, strict) -> value. The counterpart of the reader.
fn cg_index_writer(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_index_write >= 0 { return rt.fn_index_write; }
    rt.fn_index_write = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
    var b: u8[>..] = [];
    // 4 object, 5 index, 6 scratch, 8 kind, 9 data, 10 key as a number
    w_block(b, WT_VOID);
        w_dense_store(b, 0, 1, 2, 4, 5, 10);
        w_local_get(b, 2); w_return(b);
    w_end(b);
    w_block(b, WT_VOID);
        w_dense_push_guard(b, rt, 0, 4);
        w_local_get(b, 1); w_f64_reinterpret_i64(b); w_local_get(b, 4); w_i32_load(b, 24); w_local_tee(b, 5); w_f64_convert_i32_u(b); w_f64_ne(b); w_br_if(b, 0);
        w_local_get(b, 4); w_local_get(b, 5); w_local_get(b, 2); w_call(b, rt.fn_arr_set);
        w_local_get(b, 2); w_return(b);
    w_end(b);
    w_set_typed_element(b, rt);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 3); w_return_call(b, rt.fn_prop_set);
    wm_set_func_body(wm, rt.fn_index_write, 6, 0, 1, b[..]);
    return rt.fn_index_write;
}

// One shared reader per module with indexed reads in loops. Recheck
// bounds and buffer state on every access, including after callbacks.
fn cg_index_reader(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_index_read >= 0 { return rt.fn_index_read; }
    rt.fn_index_read = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    var b: u8[>..] = [];
    w_block(b, WT_VOID);
        w_numeric_index_guard(b);
        w_has_tag_local(b, 0, TAG_STR);
        w_if(b, WT_VOID);
            // A character of an ASCII text is one of the shared ones.
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3);
            w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 5); w_local_get(b, 3); w_i32_load(b, 0); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 3); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 5);
            w_char_str(b, rt, 5, 3); w_return(b);
        w_end(b);
        w_has_tag_local(b, 0, TAG_OBJ); w_has_tag_local(b, 0, TAG_ARR); w_i32_or(b); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_local_tee(b, 2);
        w_i32_const(b, OK_ARR); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 3); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 3); w_i32_load(b, 32);
            w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
            w_i64_load(b, 0); w_local_tee(b, 9); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 1);
            w_local_get(b, 9); w_return(b);
        w_end(b);
        w_local_get(b, 2); w_i32_const(b, OK_ARGS); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_block(b, WT_VOID); w_argument_read(b, 3, 5, 6, 8); w_return(b); w_end(b);
            w_br(b, 1);
        w_end(b);
        w_local_get(b, 2); w_i32_const(b, OK_TARR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 28); w_local_tee(b, 6); w_i32_const(b, TAK_F64); w_i32_gt_u(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 40); w_i32_load(b, 20);
        w_i32_const(b, OF_DETACHED | OF_RESIZABLE | OF_SHARED); w_i32_and(b); w_br_if(b, 0);
        w_local_get(b, 5); w_local_get(b, 3); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 32); w_local_set(b, 8);
        w_typed_number_load(b, rt);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_return_call(b, rt.fn_prop_get);
    wm_set_func_body(wm, rt.fn_index_read, 7, 1, 0, b[..]);
    return rt.fn_index_read;
}

// Direct numeric reads on Uint8Array and Uint8ClampedArray. A fixed
// buffer keeps the view's original bounds and offset until detachment.
fn w_get_byte_element(b: u8[>..]&) {
    w_block(b, WT_VOID);
        w_is_num_local(b, 1); w_i32_eqz(b); w_br_if(b, 0);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3);
        w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 28); w_i32_const(b, TAK_U8); w_i32_sub(b);
        w_i32_const(b, TAK_U8C - TAK_U8); w_i32_gt_u(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 40); w_i32_load(b, 20);
        w_i32_const(b, OF_DETACHED | OF_RESIZABLE); w_i32_and(b); w_br_if(b, 0);
        w_numeric_index_guard(b);
        w_local_get(b, 5); w_local_get(b, 3); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 32); w_local_get(b, 5); w_i32_add(b);
        w_i32_load8_u(b, 0); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
    w_end(b);
}

// Names that the program spells out can use the table of whole reads, also
// when they arrive as a value. Only ordinary objects have no index names.
fn emit_prop_get(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    if rt.fn_named_get >= 0 {
        w_block(b, WT_VOID);
            w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_const(b, rt.data_end); w_i32_ge_u(b); w_br_if(b, 0);
            w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 0); w_br_if(b, 0);
            w_local_get(b, 0); w_local_get(b, 1); w_return_call(b, rt.fn_named_get);
        w_end(b);
    }
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 0); w_return_call(b, rt.fn_get_receiver);
    wm_set_func_body(wm, rt.fn_prop_get, 0, 0, 0, b[..]);
}

fn emit_rt_prop_get(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // params: 0=target, 1=key, 2=receiver
    // locals i32: 3=cur_ptr, 4=entry, 5=idx, 6=tmp, 7=kind, 8=elem_ptr
    // locals i64: 9=norm_key, 10=getter. Local f64: 11=tmp_f
    w_get_byte_element(b);
    w_private_access(b, rt, false);
    // Throw TypeError on null / undefined property access!
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_local_get(b, 0); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 1);
        w_push_static_str(b, wm, rt, m, "Cannot read properties of null or undefined");
        w_call(b, rt.fn_throw_err);
    w_end(b);
    w_object_key(b, rt, 1);

    // String indexing & .length & String.prototype!
    w_local_get(b, 0); w_local_set(b, 10);
    w_has_tag_local(b, 0, TAG_STR); w_boxed_string(b, 0, 10); w_i32_or(b);
    w_if(b, WT_VOID);
        emit_try_index(b, rt, 1, 11);
        w_local_tee(b, 5); w_i32_const(b, 0); w_i32_ge_s(b);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_i32_wrap_i64(b); w_local_get(b, 5); w_call(b, rt.fn_utf16_at);
            w_local_tee(b, 5); w_i32_const(b, -1); w_i32_ne(b);
            w_if(b, WT_VOID); w_unit_string(b, rt, 5); w_return(b); w_end(b);
        w_end(b);
    w_end(b);
    w_has_tag_local(b, 0, TAG_STR);
    w_if(b, WT_VOID);
        w_has_tag_local(b, 1, TAG_STR);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_wrap_i64(b);
            w_i32_const(b, rt_static_str_atom(wm, rt, m, ATOM_LENGTH));
            w_call(b, rt.fn_str_eq);
            w_if(b, WT_VOID);
                w_string_length(b, rt, 0);
                w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_return(b);
            w_end(b);
        w_end(b);
        // Lookup on String.prototype.
        w_global_get(b, rt.g_str_proto); w_local_set(b, 3);
    w_else(b);
        w_is_num_local(b, 0);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_num_proto); w_local_set(b, 3);
        w_else(b);
            w_local_get(b, 0); w_i64_const(b, JS_TRUE); w_i64_eq(b);
            w_local_get(b, 0); w_i64_const(b, JS_FALSE); w_i64_eq(b); w_i32_or(b);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_bool_proto); w_local_set(b, 3);
            w_else(b);
                w_is_objlike_local(b, 0);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 3);
                    // Proxy `get` trap dispatch!
                    w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
                        w_if(b, WT_VOID);
                            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'get' on a proxy that has been revoked");
                            w_call(b, rt.fn_throw_err);
                        w_end(b);
                        w_has_tag_local(b, 1, TAG_STR); w_has_tag_local(b, 1, TAG_SYM); w_i32_or(b);
                        w_if(b, WT_I64); w_local_get(b, 1); w_else(b); w_local_get(b, 1); w_call(b, rt.fn_to_str); w_end(b);
                        w_local_set(b, 9);
                        w_local_get(b, 3); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "get");
                        w_call(b, rt.fn_prop_get); w_local_set(b, 10);
                        w_has_method(b, wm, rt, m, 10);
                        w_if(b, WT_VOID);
                            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 6);
                            w_local_get(b, 3); w_i64_load(b, 32); w_i64_store(b, 0);
                            w_local_get(b, 6); w_local_get(b, 9); w_i64_store(b, 8);
                            w_local_get(b, 6); w_local_get(b, 2); w_i64_store(b, 16);
                            w_local_get(b, 6); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                            w_local_get(b, 10); w_local_get(b, 3); w_i64_load(b, 40); w_local_get(b, 6); w_i32_const(b, 3); w_i64_const(b, JS_UNDEF);
                            w_call(b, rt.fn_call); w_local_set(b, 10);
                            w_local_get(b, 6); w_global_set(b, rt.g_arg_sp);
                            w_local_get(b, 3); w_i64_load(b, 32); w_local_get(b, 9); w_local_get(b, 10);
                            w_i32_const(b, PROXY_GET); w_call(b, rt.fn_proxy_check); w_return(b);
                        w_end(b);
                        w_local_get(b, 3); w_i64_load(b, 32); w_local_get(b, 9);
                        w_local_get(b, 2); w_call(b, rt.fn_get_receiver); w_return(b);
                    w_end(b);
                    // Array fast path: numeric index & `.length`!
                    w_has_tag_local(b, 0, TAG_ARR);
                    w_if(b, WT_VOID);
                        w_array_lookup(b, wm, rt, m, 1);
                    w_end(b);

                w_else(b);
                    w_has_tag_local(b, 0, TAG_BIG);
                    w_if(b, WT_VOID); w_global_get(b, rt.g_big_proto); w_local_set(b, 3);
                    w_else(b);
                        w_has_tag_local(b, 0, TAG_SYM);
                        w_if(b, WT_VOID); w_global_get(b, rt.g_sym_proto); w_local_set(b, 3);
                        w_else(b); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
                    w_end(b);
                w_end(b);
            w_end(b);
        w_end(b);
    w_end(b);

    // Numeric keys on integer-indexed exotics are already canonical.
    // Avoid allocating a decimal string and parsing it back for each
    // element. Proxies and ordinary objects still receive property keys.
    w_has_tag_local(b, 1, TAG_STR); w_has_tag_local(b, 1, TAG_SYM); w_i32_or(b);
    w_is_num_local(b, 1);
    w_if(b, WT_I32);
        w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
    w_else(b); w_i32_const(b, 0); w_end(b); w_i32_or(b);
    w_if(b, WT_I64); w_local_get(b, 1);
    w_else(b); w_local_get(b, 1); w_call(b, rt.fn_to_str);
    w_end(b);
    w_local_set(b, 9);

    // Walk prototype chain!
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
        w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
            w_local_get(b, 9); w_local_get(b, 2); w_call(b, rt.fn_get_receiver); w_return(b);
        w_end(b);
        w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_eq(b);
        w_if(b, WT_VOID); w_array_lookup(b, wm, rt, m, 9); w_end(b);
        w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_call(b, rt.fn_typed_index);
            w_local_tee(b, 5); w_i32_const(b, -1); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_valid_typed_index(b, rt, 3, 5); w_i32_eqz(b);
                w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
                w_local_get(b, 3); w_i32_load(b, 32); w_local_set(b, 8); // data_ptr
                w_local_get(b, 3); w_i32_load(b, 28); w_local_set(b, 6); // elem_kind
                w_local_get(b, 6); w_i32_const(b, TAK_F16); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 8); w_local_get(b, 5); w_i32_const(b, 1); w_i32_shl(b); w_i32_add(b);
                    w_unpack_half(b); w_call(b, rt.fn_box_f64); w_return(b);
                w_end(b);
                w_local_get(b, 6); w_i32_const(b, TAK_BIG_I64); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 8); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 8);
                    w_i32_const(b, 8); w_call(b, rt.fn_big_new); w_local_tee(b, 4);
                    w_local_get(b, 8); w_i64_load(b, 0); w_i64_store(b, 8);
                    w_local_get(b, 4); w_i32_const(b, 8);
                    w_i32_const(b, 255); w_i32_const(b, 0);
                    w_local_get(b, 6); w_i32_const(b, TAK_BIG_I64); w_i32_eq(b);
                    w_local_get(b, 8); w_i32_load8_s(b, 7); w_i32_const(b, 0); w_i32_lt_s(b); w_i32_and(b); w_select(b);
                    w_call(b, rt.fn_big_norm); w_big_tag(b); w_return(b);
                w_end(b);
                w_typed_number_load(b, rt);
            w_end(b);
        w_end(b);

        if rt.fn_record_slot >= 0 {
            w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
            w_if(b, WT_I32);
                w_local_get(b, 3); w_local_get(b, 9); w_call(b, rt.fn_record_slot); w_local_tee(b, 4);
                w_if(b, WT_VOID); w_local_get(b, 4); w_i64_load(b, 0); w_return(b); w_end(b);
                w_i32_const(b, 0);
            w_else(b);
        }
        w_local_get(b, 3); w_local_get(b, 9); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 4);
        if rt.fn_record_slot >= 0 { w_end(b); }
        w_if(b, WT_VOID);
            // Accessor getter?
            w_local_get(b, 4); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_i64_load(b, 8); w_local_set(b, 10);
                w_has_tag_local(b, 10, TAG_FN);
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_local_get(b, 2); w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF);
                    w_call(b, rt.fn_call); w_return(b);
                w_end(b);
                w_i64_const(b, JS_UNDEF); w_return(b);
            w_end(b);
            w_local_get(b, 4); w_i64_load(b, 8);
            if rt.fn_module_load >= 0 { w_call(b, rt.fn_check_tdz); }
            w_return(b);
        w_end(b);
        w_local_get(b, 3); w_i32_load(b, 4); w_local_tee(b, 3); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_eq(b);
        w_if(b, WT_VOID); w_array_lookup(b, wm, rt, m, 9); w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_i64_const(b, JS_UNDEF);
    wm_set_func_body(wm, rt.fn_get_receiver, 6, 2, 1, b[..]);
}

// Both paths have validated index 5, element kind 8 and view data 9.
// Direct stores use the guarded numeric RHS. Generic stores use the
// converted value in 13 after handling BigInt, Float16 and clamped views.
fn w_typed_number_store(b: u8[>..]&, rt: const RtPlan&, direct: bool) {
    let kinds: i64[5] = [TAK_I8, TAK_I16, TAK_I32, TAK_F32, TAK_F64];
    let shifts: i64[5] = [0, 1, 2, 2, 3];
    for i in kinds.len {
        w_local_get(b, 8); w_i32_const(b, kinds[i]);
        // Signed and unsigned integer kinds share a store width.
        if i < 3 { w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b); }
        else { w_i32_eq(b); }
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_local_get(b, 5);
            if shifts[i] > 0 { w_i32_const(b, shifts[i]); w_i32_shl(b); }
            w_i32_add(b);
            if direct {
                if i < 3 { w_bit_operand(b, 2); }
                else { w_local_get(b, 2); w_f64_reinterpret_i64(b); }
            } else {
                w_local_get(b, 13);
                if i < 3 { w_f64_to_i32_es(b, rt); }
            }
            if i == 0 { w_i32_store8(b, 0); }
            else if i == 1 { w_i32_store16(b, 0); }
            else if i == 2 { w_i32_store(b, 0); }
            else if i == 3 { w_f32_demote_f64(b); w_f32_store(b, 0); }
            else { w_f64_store(b, 0); }
            w_local_get(b, 2); w_return(b);
        w_end(b);
    }
}

// Fixed writable views can skip key formatting and value coercion.
// A miss falls through to ordinary property assignment before any write.
fn w_set_typed_element(b: u8[>..]&, rt: const RtPlan&) {
    w_block(b, WT_VOID);
        w_is_num_local(b, 1); w_i32_eqz(b); w_br_if(b, 0);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 4); w_i32_load(b, 0);
        w_i32_const(b, OK_TARR); w_i32_ne(b); w_br_if(b, 0);
        w_numeric_index_guard(b);
        w_local_get(b, 4); w_i32_load(b, 40); w_i32_load(b, 20);
        w_i32_const(b, OF_DETACHED | OF_RESIZABLE | OF_SHARED | OF_IMMUTABLE); w_i32_and(b); w_br_if(b, 0);
        w_local_get(b, 5); w_local_get(b, 4); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 0);
        // Reject tags and numbers outside the signed truncation range.
        w_bit_guard(b, 2); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 4); w_i32_load(b, 32); w_local_set(b, 9);
        w_local_get(b, 4); w_i32_load(b, 28); w_local_set(b, 8);
        w_typed_number_store(b, rt, true);
    w_end(b);
}

// rt_prop_set(obj_val: i64, key_val: i64, val: i64, strict: i32) -> i64 (returns val)
fn emit_rt_prop_set(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_private_access(b, rt, true);
    // params: 0=obj_val, 1=key_val, 2=val, 3=strict
    // locals i32: 4=ptr, 5=idx, 6=entry, 7=cur, 8=tmp, 9=data_ptr, 10=sp
    // locals i64: 11=norm_key, 12=setter
    // locals f64: 13=tmp_f
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_local_get(b, 0); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 1);
        w_push_static_str(b, wm, rt, m, "Cannot set properties of null or undefined");
        w_call(b, rt.fn_throw_err);
    w_end(b);
    w_object_key(b, rt, 1);
    w_is_objlike_local(b, 0); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_builtin_one(b, rt, BI_OBJ_CTOR, 0, 10); w_i32_wrap_i64(b); w_local_set(b, 4);
        w_store_with_receiver(b, wm, rt, m, 4, 1);
    w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 4);

    w_local_get(b, 4); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
    w_if(b, WT_VOID); w_store_with_receiver(b, wm, rt, m, 4, 1); w_end(b);

    if rt.fn_module_load >= 0 {
        w_local_get(b, 4); w_i32_load(b, 0); w_i32_const(b, OK_MODULE); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Read-only module namespace"); w_end(b);
            w_local_get(b, 2); w_return(b);
        w_end(b);
    }
    w_boxed_string(b, 0, 12);
    w_if(b, WT_VOID);
        w_property_key(b, rt, 1);
        emit_try_index(b, rt, 1, 13); w_string_length(b, rt, 12); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Read-only string index"); w_end(b);
            w_local_get(b, 2); w_return(b);
        w_end(b);
    w_end(b);
    // Array fast path: numeric index and length truncation.
    w_has_tag_local(b, 0, TAG_ARR);
    w_if(b, WT_I32);
        w_local_get(b, 4); w_i32_load(b, 12);
        w_if(b, WT_I32);
            w_has_tag_local(b, 1, TAG_SYM); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 1); w_call(b, rt.fn_to_str); w_local_set(b, 1); w_end(b);
            w_local_get(b, 4); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_i32_eqz(b);
        w_else(b); w_i32_const(b, 1); w_end(b);
    w_else(b); w_i32_const(b, 0); w_end(b);
    w_if(b, WT_VOID);
        // Frozen array blocks indexed writes & length writes.
        w_local_get(b, 4); w_i32_load(b, 20); w_i32_const(b, OF_FROZEN); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3);
            w_if(b, WT_VOID);
                w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot assign to read only property of frozen object");
                w_call(b, rt.fn_throw_err);
            w_end(b);
            w_local_get(b, 2); w_return(b);
        w_end(b);
        emit_try_index(b, rt, 1, 13);
        w_local_tee(b, 5); w_i32_const(b, 0); w_i32_ge_s(b);
        w_if(b, WT_VOID);
            // A hole must consult the full prototype chain, including
            // indexed accessors, before creating a new dense element.
            w_local_get(b, 5); w_local_get(b, 4); w_i32_load(b, 24); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_dense_item(b, 0, 5); w_i64_const(b, JS_HOLE); w_i64_ne(b);
                w_if(b, WT_VOID);
                    w_touch_intrinsic(b, rt, 4);
                    w_local_get(b, 4); w_local_get(b, 5); w_local_get(b, 2);
                    w_call(b, rt.fn_arr_set); w_local_get(b, 2); w_return(b);
                w_end(b);
            w_else(b);
                // Appending at the dense end has the same prototype and
                // writability requirements as a direct Array#push.
                w_block(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 4); w_i32_load(b, 24); w_i32_ne(b); w_br_if(b, 0);
                    w_dense_push_guard(b, rt, 0, 4);
                    w_local_get(b, 4); w_local_get(b, 5); w_local_get(b, 2);
                    w_call(b, rt.fn_arr_set); w_local_get(b, 2); w_return(b);
                w_end(b);
            w_end(b);
        w_end(b);
        w_has_tag_local(b, 1, TAG_STR);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_wrap_i64(b);
            w_i32_const(b, rt_static_str_atom(wm, rt, m, ATOM_LENGTH));
            w_call(b, rt.fn_str_eq);
            w_if(b, WT_VOID);
                w_length_locked(b, 4);
                w_if(b, WT_VOID);
                    w_local_get(b, 3); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Read-only array length"); w_end(b);
                    w_local_get(b, 2); w_return(b);
                w_end(b);
                w_local_get(b, 2); w_call(b, rt.fn_to_num); w_f64_to_i32_es(b, rt); w_local_tee(b, 5);
                w_f64_convert_i32_u(b); w_local_get(b, 2); w_call(b, rt.fn_to_num); w_f64_ne(b);
                w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid array length"); w_call(b, rt.fn_throw_err); w_end(b);
                // Coercing the RHS can make length non-writable.
                w_length_locked(b, 4);
                w_if(b, WT_I32); w_i32_const(b, 0);
                w_else(b); w_local_get(b, 4); w_local_get(b, 5); w_call(b, rt.fn_arr_resize); w_end(b);
                w_i32_eqz(b); w_local_get(b, 3); w_i32_and(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot shrink array"); w_end(b);
                w_local_get(b, 2); w_return(b);
            w_end(b);
        w_end(b);
    w_end(b);

    // Generic TypedArray indexed write, including observable conversions.
    w_local_get(b, 4); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_property_key(b, rt, 1);
        w_local_get(b, 1); w_call(b, rt.fn_typed_index);
        w_local_tee(b, 5); w_i32_const(b, -1); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_typed_check_write(b, wm, rt, m, 4);
            // Coercion can run JS and resize or detach the buffer.
            w_local_get(b, 4); w_i32_load(b, 28); w_i32_const(b, TAK_BIG_I64); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b);
            w_local_tee(b, 10);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_const(b, 0); w_call(b, rt.fn_big_convert); w_i32_wrap_i64(b); w_local_set(b, 6);
            w_else(b); w_local_get(b, 2); w_call(b, rt.fn_to_num); w_local_set(b, 13); w_end(b);
            w_valid_typed_index(b, rt, 4, 5);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_i32_load(b, 32); w_local_set(b, 9);
                w_local_get(b, 4); w_i32_load(b, 28); w_local_set(b, 8);
                w_local_get(b, 10);
                w_if(b, WT_VOID);
                    w_local_get(b, 9); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 9);
                    w_i32_const(b, 0); w_local_set(b, 7);
                    w_loop(b, WT_VOID);
                        w_local_get(b, 9); w_local_get(b, 7); w_i32_add(b); big_read(b, 6, 7); w_i32_store8(b, 0);
                        w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 7); w_i32_const(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
                    w_end(b);
                    w_local_get(b, 2); w_return(b);
                w_end(b);
                w_local_get(b, 8); w_i32_const(b, TAK_F16); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 9); w_local_get(b, 5); w_i32_const(b, 1); w_i32_shl(b); w_i32_add(b);
                    w_pack_half(b, 13, 14); w_i32_store16(b, 0); w_local_get(b, 2); w_return(b);
                w_end(b);
                w_local_get(b, 8); w_i32_const(b, TAK_U8C); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 13); w_f64_const(b, 0.0); w_f64_max(b); w_f64_const(b, 255.0); w_f64_min(b); w_f64_nearest(b); w_i32_trunc_sat_f64_u(b); w_local_set(b, 7);
                    w_local_get(b, 9); w_local_get(b, 5); w_i32_add(b); w_local_get(b, 7); w_i32_store8(b, 0); w_local_get(b, 2); w_return(b);
                w_end(b);
                w_typed_number_store(b, rt, false);
            w_end(b);
            w_local_get(b, 2); w_return(b);
        w_end(b);
    w_end(b);

    // Normalize key.
    w_has_tag_local(b, 1, TAG_STR); w_has_tag_local(b, 1, TAG_SYM); w_i32_or(b);
    w_if(b, WT_I64); w_local_get(b, 1);
    w_else(b); w_local_get(b, 1); w_call(b, rt.fn_to_str);
    w_end(b);
    w_local_set(b, 11);

    // Existing literal fields are writable until the record expands.
    // On a miss, still honor setters and restrictions on the prototype.
    w_local_get(b, 4); w_local_set(b, 7);
    if rt.fn_record_slot >= 0 {
        w_local_get(b, 4); w_i32_load(b, 20); w_i32_const(b, OF_RECORD | OF_FROZEN); w_i32_and(b);
        w_i32_const(b, OF_RECORD); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 11); w_call(b, rt.fn_record_slot); w_local_tee(b, 6);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_local_get(b, 2); w_i64_store(b, 0);
                w_local_get(b, 2); w_return(b);
            w_end(b);
            w_local_get(b, 4); w_i32_load(b, 4); w_local_set(b, 7);
        w_end(b);
    }
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
        w_local_get(b, 7); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 7); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
        w_if(b, WT_VOID); w_store_with_receiver(b, wm, rt, m, 7, 11); w_end(b);
        // A numeric key on a typed array prototype stops lookup. Only
        // valid elements permit creating a shadow on an ordinary receiver.
        w_local_get(b, 7); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 11); w_call(b, rt.fn_typed_index); w_local_tee(b, 5); w_i32_const(b, -1); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_typed_check_write(b, wm, rt, m, 7);
                w_valid_typed_index(b, rt, 7, 5); w_br_if(b, 3);
                w_local_get(b, 2); w_return(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 7); w_local_get(b, 11); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 6);
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b);
            w_if(b, WT_VOID);
                w_load_accessor(b, 6, 1); w_local_set(b, 12);
                w_has_tag_local(b, 12, TAG_FN);
                w_if(b, WT_VOID);
                    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 10);
                    w_local_get(b, 2); w_i64_store(b, 0);
                    w_local_get(b, 10); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, 12); w_local_get(b, 0); w_local_get(b, 10); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                    w_call(b, rt.fn_call); w_drop(b);
                    w_local_get(b, 10); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, 2); w_return(b);
                w_end(b);
                w_local_get(b, 3);
                w_if(b, WT_VOID);
                    w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot set property which has only a getter");
                    w_call(b, rt.fn_throw_err);
                w_end(b);
                w_local_get(b, 2); w_return(b);
            w_end(b);
            // Non-writable property check!
            w_local_get(b, 6); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_WRITABLE); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3);
                w_if(b, WT_VOID);
                    w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot assign to read only property");
                    w_call(b, rt.fn_throw_err);
                w_end(b);
                w_local_get(b, 2); w_return(b);
            w_end(b);
            // Own data property: update in place!
            w_local_get(b, 7); w_local_get(b, 4); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_touch_intrinsic_entry(b, rt, 4, 6);
                w_local_get(b, 6); w_local_get(b, 2); w_i64_store(b, 8);
                w_write_argument(b, 6, 2);
                w_local_get(b, 2); w_return(b);
            w_end(b);
            w_br(b, 2);
        w_end(b);
        w_local_get(b, 7); w_i32_load(b, 4); w_local_set(b, 7);
        w_br(b, 0);
    w_end(b); w_end(b);

    // Non-extensible object check before creating a new own property!
    w_local_get(b, 4); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot add property to non-extensible object");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_local_get(b, 2); w_return(b);
    w_end(b);
    w_has_tag_local(b, 0, TAG_ARR);
    w_if(b, WT_VOID);
        emit_try_index(b, rt, 11, 13);
        w_local_tee(b, 5); w_i32_const(b, -1); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_array_length(b, 4); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_length_locked(b, 4);
                w_if(b, WT_VOID);
                    w_local_get(b, 3); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Read-only array length"); w_end(b);
                    w_local_get(b, 2); w_return(b);
                w_end(b);
                w_local_get(b, 4); w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 36);
            w_end(b);
            // Large gaps stay in the ordered property table.
            w_local_get(b, 5); w_local_get(b, 4); w_i32_load(b, 24); w_i32_const(b, 4096); w_i32_add(b); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_touch_intrinsic(b, rt, 4);
                w_local_get(b, 4); w_local_get(b, 5); w_local_get(b, 2);
                w_call(b, rt.fn_arr_set); w_local_get(b, 2); w_return(b);
            w_end(b);
        w_end(b);
    w_end(b);
    // Define new own data property.
    w_local_get(b, 4); w_local_get(b, 11); w_local_get(b, 2); w_i32_const(b, PDF_DEFAULT);
    // A deferred namespace may run user code during prototype lookup.
    // Otherwise the walk already proved that the normalized key is absent.
    w_call(b, if rt.has_defer { rt.fn_prop_def_raw } else { rt.fn_prop_append });
    w_local_get(b, 2);
    wm_set_func_body(wm, rt.fn_prop_set, 7, 2, 2, b[..]);
}

// rt_prop_del(obj_val: i64, key_val: i64) -> i64 (JS_TRUE / JS_FALSE)
fn emit_rt_prop_del(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // params: 0=obj_val, 1=key_val; locals i32: 2=ptr, 3=entry, 4=idx, 5=tmp; locals i64: 6=trap; local f64: 7=tmp_f
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_local_get(b, 0); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot delete property on null or undefined"); w_end(b);
    w_property_key(b, rt, 1);
    w_local_get(b, 0); w_local_set(b, 6);
    w_has_tag_local(b, 0, TAG_STR); w_boxed_string(b, 0, 6); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_call(b, rt.fn_seq);
        emit_try_index(b, rt, 1, 7); w_string_length(b, rt, 6); w_i32_lt_u(b); w_i32_or(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    w_end(b);
    w_is_objlike_local(b, 0); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 2);
    w_local_get(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_property_key(b, rt, 1);
        w_local_get(b, 1); w_call(b, rt.fn_typed_index); w_local_tee(b, 3); w_i32_const(b, -1); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_valid_typed_index(b, rt, 2, 3);
            w_if(b, WT_I64); w_i64_const(b, JS_FALSE); w_else(b); w_i64_const(b, JS_TRUE); w_end(b); w_return(b);
        w_end(b);
    w_end(b);
    // Proxy `deleteProperty` trap dispatch!
    w_local_get(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'deleteProperty' on a proxy that has been revoked");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_has_tag_local(b, 1, TAG_STR); w_has_tag_local(b, 1, TAG_SYM); w_i32_or(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 1); w_call(b, rt.fn_to_str); w_local_set(b, 1); w_end(b);
        w_local_get(b, 2); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "deleteProperty");
        w_call(b, rt.fn_prop_get); w_local_set(b, 6);
        w_has_method(b, wm, rt, m, 6);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 5);
            w_local_get(b, 2); w_i64_load(b, 32); w_i64_store(b, 0);
            w_local_get(b, 5); w_local_get(b, 1); w_i64_store(b, 8);
            w_local_get(b, 5); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 6); w_local_get(b, 2); w_i64_load(b, 40); w_local_get(b, 5); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call); w_call(b, rt.fn_to_bool); w_local_set(b, 3);
            w_local_get(b, 5); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 3); w_if(b, WT_VOID);
                w_local_get(b, 2); w_i64_load(b, 32); w_local_get(b, 1); w_i64_const(b, JS_UNDEF);
                w_i32_const(b, PROXY_HIDE); w_call(b, rt.fn_proxy_check); w_drop(b);
            w_end(b);
            w_local_get(b, 3); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b);
            w_return(b);
        w_end(b);
        w_local_get(b, 2); w_i64_load(b, 32); w_local_get(b, 1);
        w_call(b, rt.fn_prop_del); w_return(b);
    w_end(b);
    w_has_tag_local(b, 0, TAG_ARR);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_call(b, rt.fn_seq);
        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    w_end(b);
    w_boxed_string(b, 0, 6);
    w_if(b, WT_VOID);
        emit_try_index(b, rt, 1, 7); w_string_length(b, rt, 6); w_i32_lt_u(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    w_end(b);
    w_has_tag_local(b, 0, TAG_ARR);
    w_if(b, WT_I32);
        w_local_get(b, 2); w_i32_load(b, 12);
        w_if(b, WT_I32);
            w_has_tag_local(b, 1, TAG_SYM); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 1); w_call(b, rt.fn_to_str); w_local_set(b, 1); w_end(b);
            w_local_get(b, 2); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_i32_eqz(b);
        w_else(b); w_i32_const(b, 1); w_end(b);
    w_else(b); w_i32_const(b, 0); w_end(b);
    w_if(b, WT_VOID);
        emit_try_index(b, rt, 1, 7);
        w_local_tee(b, 4); w_i32_const(b, 0); w_i32_ge_s(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 2); w_i32_load(b, 24); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_load(b, 32);
                w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 5);
                // Sealing prevents deletion only of present elements.
                w_local_get(b, 2); w_i32_load(b, 20); w_i32_const(b, OF_SEALED); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE);
                    w_local_get(b, 5); w_i64_load(b, 0); w_i64_const(b, JS_HOLE); w_i64_eq(b);
                    w_select(b); w_return(b);
                w_end(b);
                w_touch_intrinsic(b, rt, 2);
                w_local_get(b, 5); w_i64_const(b, JS_HOLE); w_i64_store(b, 0);
            w_end(b);
            w_i64_const(b, JS_TRUE); w_return(b);
        w_end(b);
    w_end(b);
    w_has_tag_local(b, 1, TAG_STR); w_has_tag_local(b, 1, TAG_SYM); w_i32_or(b); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 1); w_call(b, rt.fn_to_str); w_local_set(b, 1); w_end(b);
    w_local_get(b, 2); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 3);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i32_load(b, 20); w_i32_const(b, OF_SEALED); w_i32_and(b);
        w_local_get(b, 3); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_eqz(b);
        w_i32_or(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);

        w_touch_intrinsic_entry(b, rt, 2, 3);
        w_local_get(b, 3); w_local_get(b, 3); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_DELETED); w_i32_or(b); w_i32_store(b, PROP_FLAGS);
    w_end(b);
    w_i64_const(b, JS_TRUE);
    wm_set_func_body(wm, rt.fn_prop_del, 4, 1, 1, b[..]);
}

// ---------------------------------------------------------------------------
// Arrays & Iteration
// ---------------------------------------------------------------------------

// rt_new_arr(cap: i32) -> i64 (TAG_ARR)
fn emit_rt_new_arr(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // param 0: cap; locals i32: 1=ptr/hdr, 2=data, 3=total, 4=tmp1, 5=tmp2
    w_local_get(b, 0); w_i32_const(b, 4); w_i32_lt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 4); w_local_set(b, 0); w_end(b);
    // Coallocate small backing stores. Large buffers remain independent
    // so the collector can reclaim them after growth.
    w_local_get(b, 0); w_i32_const(b, 16); w_i32_le_u(b);
    w_if(b, WT_VOID);
        if rt.gc_idx > 0 {
            w_local_get(b, 0); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, 56); w_i32_add(b); w_local_set(b, 3);
            w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, 1); w_i32_sub(b);
            w_local_get(b, 3); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 3); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
                w_local_get(b, 1); w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                w_gc_idx_range(b, rt, 1, 3, 4, 5);
                w_local_get(b, 1); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 1);
                w_i32_const(b, 48); w_i32_add(b); w_local_set(b, 2);
                w_local_get(b, 1); w_global_get(b, rt.g_arr_proto); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b);
                w_i64_const(b, OK_ARR); w_i64_or(b); w_i64_store(b, 0);
                w_local_get(b, 1); w_i64_const(b, 0); w_i64_store(b, 8);
                w_local_get(b, 1); w_i64_const(b, 0); w_i64_store(b, 16);
                w_local_get(b, 1); w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_store(b, 24);
                w_local_get(b, 1); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_store(b, 32);
                w_local_get(b, 1); w_i64_const(b, 0); w_i64_store(b, 40);
                w_global_get(b, rt.g_run_dirty);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_i32_const(b, 3); w_i32_shl(b); w_local_set(b, 5);
                    w_i32_const(b, 0); w_local_set(b, 4);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, 4); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
                        w_local_get(b, 2); w_local_get(b, 4); w_i32_add(b); w_i64_const(b, 0); w_i64_store(b, 0);
                        w_local_get(b, 4); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 4);
                        w_br(b, 0);
                    w_end(b); w_end(b);
                w_end(b);
                w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b); w_return(b);
            w_end(b);
        }
        w_local_get(b, 0); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, 48); w_i32_add(b);
        w_call(b, rt.fn_alloc); w_local_tee(b, 1); w_i32_const(b, 48); w_i32_add(b); w_local_set(b, 2);
    w_else(b);
        w_i32_const(b, 48); w_call(b, rt.fn_alloc); w_local_set(b, 1);
        w_local_get(b, 0); w_i32_const(b, 3); w_i32_shl(b); w_call(b, rt.fn_alloc); w_local_set(b, 2);
    w_end(b);
    w_local_get(b, 1); w_i32_const(b, OK_ARR); w_i32_store(b, 0);
    w_local_get(b, 1); w_global_get(b, rt.g_arr_proto); w_i32_store(b, 4);
    w_local_get(b, 1); w_i32_const(b, 0); w_i32_store(b, 24);
    w_local_get(b, 1); w_local_get(b, 0); w_i32_store(b, 28);
    w_local_get(b, 1); w_local_get(b, 2); w_i32_store(b, 32);
    w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_new_arr, 5, 0, 0, b[..]);
}

// Make room for an element at idx. The elements up to there are not set.
fn emit_rt_arr_room(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // params: 0=ptr, 1=idx; locals i32: 2=cap, 3=new_cap, 4=new_data, 5=old_data
    w_local_get(b, 1); w_local_get(b, 0); w_i32_load(b, 28); w_local_tee(b, 2); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, 2); w_i32_mul(b); w_local_tee(b, 3);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_i32_lt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 1); w_i32_const(b, 4); w_i32_add(b); w_local_set(b, 3); w_end(b);
        w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_call(b, rt.fn_alloc); w_local_set(b, 4);
        w_local_get(b, 0); w_i32_load(b, 32); w_local_tee(b, 5);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 5);
            w_local_get(b, 0); w_i32_load(b, 24); w_i32_const(b, 3); w_i32_shl(b);
            w_memory_copy(b);
            // The GC scans the inline tail for as long as the array lives.
            w_local_get(b, 5); w_local_get(b, 0); w_i32_sub(b); w_i32_const(b, 48); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_i32_const(b, 0); w_local_get(b, 2); w_i32_const(b, 3); w_i32_shl(b); w_memory_fill(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 0); w_local_get(b, 4); w_i32_store(b, 32);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_store(b, 28);
    w_end(b);
    wm_set_func_body(wm, rt.fn_arr_room, 4, 0, 0, b[..]);
}

// The dense elements of array `ptr` now end at `end`. A length that
// reached further is only kept as long as it does.
fn w_dense_end(b: u8[>..]&, ptr: i64, end: i64) {
    w_local_get(b, ptr); w_local_get(b, end); w_i32_store(b, 24);
    w_local_get(b, ptr); w_i32_load(b, 36); w_local_get(b, end); w_i32_le_u(b);
    w_if(b, WT_VOID); w_local_get(b, ptr); w_i32_const(b, 0); w_i32_store(b, 36); w_end(b);
}

// rt_arr_set(arr_ptr: i32, idx: i32, val: i64) -> void (grows backing buffer & updates len if needed)
fn emit_rt_arr_set(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // params: 0=ptr, 1=idx, 2=val; locals i32: 3=len, 4=data
    w_local_get(b, 1); w_local_get(b, 0); w_i32_load(b, 28); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_arr_room); w_end(b);
    w_local_get(b, 0); w_i32_load(b, 32); w_local_set(b, 4);
    w_local_get(b, 1); w_local_get(b, 0); w_i32_load(b, 24); w_local_tee(b, 3); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        // Fill any sparse gap [len..idx) with JS_HOLE.
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 3); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 4); w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
            w_i64_const(b, JS_HOLE); w_i64_store(b, 0);
            big_step(b, 3, 1); w_br(b, 0);
        w_end(b); w_end(b);
        big_step(b, 3, 1);
        w_dense_end(b, 0, 3);
    w_end(b);
    w_local_get(b, 4); w_local_get(b, 1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
    w_local_get(b, 2); w_i64_store(b, 0);
    wm_set_func_body(wm, rt.fn_arr_set, 2, 0, 0, b[..]);
}

// rt_arr_push(arr_val: i64, val: i64) -> i64 (returns arr_val)
fn emit_rt_arr_push(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // params: 0=arr_val, 1=val; local i32: 2=ptr
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2);
    w_local_get(b, 2); w_i32_load(b, 24);
    w_local_get(b, 1);
    w_call(b, rt.fn_arr_set);
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_arr_push, 1, 0, 0, b[..]);
}

// rt_arr_slice(arr_val: i64, start: i32) -> i64 (new TAG_ARR from start..len)
fn emit_rt_arr_slice(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // params: 0=arr_val, 1=start; locals i32: 2=ptr, 3=len, 4=i; local i64: 5=out
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 24); w_local_set(b, 3);
    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 5);
    w_local_get(b, 1); w_local_set(b, 4);
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
        w_local_get(b, 4); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 5);
        w_local_get(b, 2); w_i32_load(b, 32); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
        w_i64_load(b, 0);
        w_call(b, rt.fn_arr_push); w_drop(b);
        w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 4);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 5);
    wm_set_func_body(wm, rt.fn_arr_slice, 3, 1, 0, b[..]);
}

// A guard miss must expose the same identities and the completed prefix,
// including when the current argument has already been evaluated. The
// sentinel becomes the array in place so live locals and iterators agree.
fn emit_batch_publish(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 value, 1 sentinel, 2 cursor, 3 output, 4 remaining, 5 record
    w_has_tag_local(b, 0, TAG_ARR); w_i32_eqz(b);
    w_if(b, WT_VOID); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1);
    w_i32_load(b, 0); w_i32_const(b, OK_BATCH); w_i32_ne(b);
    w_if(b, WT_VOID); w_return(b); w_end(b);
    w_cancel_batch(b, rt);
    w_local_get(b, 1); w_i32_const(b, OK_ARR); w_i32_store(b, 0);
    w_local_get(b, 1); w_local_get(b, 1); w_i32_load(b, 24); w_local_tee(b, 4); w_i32_store(b, 28);
    w_local_get(b, 1); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b);
    w_call(b, rt.fn_alloc); w_local_tee(b, 3); w_i32_store(b, 32);
    w_local_get(b, 1); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_load(b, BATCH_LINK); w_local_set(b, 5);
        w_local_get(b, 2); w_i32_const(b, 0); w_i32_store(b, BATCH_LINK);
        w_local_get(b, 4); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 3); w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_i64_store(b, 0);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 3);
        w_local_get(b, 5); w_local_set(b, 2);
        w_local_get(b, 4); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 4);
        w_br(b, 0);
    w_end(b); w_end(b);
    wm_set_func_body(wm, rt.fn_batch_publish, 5, 0, 0, b[..]);
}

// Iterating an array runs no JS while it has no own properties besides its
// elements and both methods of the protocol are the original ones.
fn emit_array_source(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 value, 1 array, 2 method entry, 3 function
    let slot = rt.read_cache + ARRAY_PROTOCOL;
    let cached = rt.fn_chain_lookup >= 0;
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_load(b, 12); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_load(b, 4); w_global_get(b, rt.g_arr_proto); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_load(b, 24); w_local_get(b, 1); w_i32_load(b, 36); w_i32_lt_u(b); w_br_if(b, 0);
        if cached {
            w_block(b, WT_VOID);
                w_i32_const(b, slot); w_i32_load(b, 8); w_i32_eqz(b); w_br_if(b, 0);
                w_i32_const(b, slot); w_i32_load(b, 0); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_ne(b); w_br_if(b, 0);
                for k in 2 {
                    w_i32_const(b, slot); w_i32_load(b, 4 + 4*k); w_local_tee(b, 2);
                    w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_br_if(b, 0);
                    w_local_get(b, 2); w_i64_load(b, 8); w_i32_const(b, slot); w_i64_load(b, 16 + 8*k); w_i64_ne(b); w_br_if(b, 0);
                }
                w_local_get(b, 1); w_return(b);
            w_end(b);
            w_i32_const(b, slot); w_i32_const(b, 0); w_i32_store(b, 8);
        }
        for k in 2 {
            w_global_get(b, if k == 0 { rt.g_arr_proto } else { rt.g_array_iter_proto });
            if k == 0 { w_i64_const(b, TAG_SYM | SYM_ITERATOR); }
            else { w_push_static_str_atom(b, wm, rt, m, ATOM_NEXT); }
            w_call(b, if cached { rt.fn_chain_lookup } else { rt.fn_prop_find_own }); w_local_tee(b, 2);
            w_i32_const(b, 1); w_i32_le_u(b); w_br_if(b, 0);
            w_local_get(b, 2); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_br_if(b, 0);
            w_local_get(b, 2); w_i64_load(b, 8); w_local_set(b, 3);
            if cached { w_i32_const(b, slot); w_local_get(b, 3); w_i64_store(b, 16 + 8*k); }
            if k == 0 && cached { w_i32_const(b, slot); w_local_get(b, 2); w_i32_store(b, 4); }
            else if cached { w_i32_const(b, slot); w_local_get(b, 2); w_i32_store(b, 12); }
            w_intrinsic_guard(b, rt, 3, 2, if k == 0 { BI_ARR_VALUES } else { BI_ARR_ITER_NEXT });
        }
        if cached {
            w_i32_const(b, slot); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_store(b, 0);
            w_i32_const(b, slot); w_i32_const(b, slot); w_i32_load(b, 12); w_i32_store(b, 8);
        }
        w_local_get(b, 1); w_return(b);
    w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_array_source, 2, 1, 0, b[..]);

    // A hole reads the prototype chain, so the caller has to take it in turn.
    // 0 source, 1 remaining, 2 cursor in the copy, 3 copy, 4 element
    b.clear();
    w_local_get(b, 0); w_i32_load(b, 24); w_local_tee(b, 1); w_call(b, rt.fn_new_arr); w_local_tee(b, 3);
    w_i32_wrap_i64(b); w_local_tee(b, 2); w_local_get(b, 1); w_i32_store(b, 24);
    w_local_get(b, 2); w_i32_load(b, 32); w_local_set(b, 2);
    w_local_get(b, 0); w_i32_load(b, 32); w_local_set(b, 0);
    w_dense_copy(b, 0, 2, 1, 4);
    w_if(b, WT_I64); w_i64_const(b, 0); w_else(b); w_local_get(b, 3); w_end(b);
    wm_set_func_body(wm, rt.fn_copy_dense, 2, 2, 0, b[..]);

    if rt.fn_rest_arr >= 0 {
        // 3 count, 4 cursor in the array, 5 array
        b.clear();
        w_local_get(b, 1); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_i32_gt_u(b); w_select(b);
        w_local_tee(b, 3); w_call(b, rt.fn_new_arr); w_local_tee(b, 5); w_i32_wrap_i64(b); w_local_tee(b, 4);
        w_local_get(b, 3); w_i32_store(b, 24);
        w_local_get(b, 4); w_i32_load(b, 32); w_local_set(b, 4);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 0);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 4); w_local_get(b, 0); w_i64_load(b, 0); w_i64_store(b, 0);
            big_step(b, 0, 8); big_step(b, 4, 8); big_step(b, 3, -1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 5);
        wm_set_func_body(wm, rt.fn_rest_arr, 2, 1, 0, b[..]);
    }

    // GetIterator for a synchronous consumer.
    // 0 iterable, 1 array or iterator, 2 method, 3 iterator
    b.clear();
    w_local_get(b, 0); w_call(b, rt.fn_array_source);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_array_iter_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 3); w_i32_wrap_i64(b); w_local_tee(b, 1);
        w_i32_const(b, OK_ARRAY_ITER); w_i32_store(b, 0);
        w_local_get(b, 1); w_i32_const(b, BI_ARR_VALUES); w_i32_store(b, 28);
        w_local_get(b, 1); w_local_get(b, 0); w_i64_store(b, 32);
        w_local_get(b, 3); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_call(b, rt.fn_prop_get); w_local_set(b, 2);
    w_has_method(b, wm, rt, m, 2); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Value is not iterable"); w_end(b);
    w_local_get(b, 2); w_local_get(b, 0); w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call); w_local_set(b, 3);
    w_is_objlike_local(b, 3); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Iterator must be an object"); w_end(b);
    w_local_get(b, 3);
    wm_set_func_body(wm, rt.fn_get_iterator, 1, 2, 0, b[..]);
}

// Copy `count` elements and push 0, or stop at a hole and push 1.
fn w_dense_copy(b: u8[>..]&, from: i64, to: i64, count: i64, item: i64) {
    w_block(b, WT_I32);
        w_loop(b, WT_VOID);
            w_i32_const(b, 0); w_local_get(b, count); w_i32_eqz(b); w_br_if(b, 1); w_drop(b);
            w_i32_const(b, 1); w_local_get(b, from); w_i64_load(b, 0); w_local_tee(b, item); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 1); w_drop(b);
            w_local_get(b, to); w_local_get(b, item); w_i64_store(b, 0);
            big_step(b, from, 8); big_step(b, to, 8); big_step(b, count, -1); w_br(b, 0);
        w_end(b);
        w_i32_const(b, 0);
    w_end(b);
}

fn w_new_pair(b: u8[>..]&, rt: const RtPlan&, first: i64, second: i64, ptr: i64) {
    w_i32_const(b, 2); w_call(b, rt.fn_new_arr); w_i32_wrap_i64(b); w_local_set(b, ptr);
    for i in 2 { w_local_get(b, ptr); w_i32_load(b, 32); w_local_get(b, if i == 0 { first } else { second }); w_i64_store(b, i * 8); }
    w_local_get(b, ptr); w_i32_const(b, 2); w_i32_store(b, 24);
    w_local_get(b, ptr); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
}

// Advance an intrinsic iterator: the next value, or JS_HOLE at the end.
fn emit_rt_iter_value(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 iterator, 1 kind, 2 source, 3 index, 4 length, 5 address, 6 scratch, 7 receiver, 8 value, 9 key
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 1);
    w_local_get(b, 0); w_i32_load(b, 24); w_local_set(b, 3);
    if rt.collections {
        w_local_get(b, 1); w_i32_const(b, OK_MAP_ITER); w_i32_eq(b);
        w_local_get(b, 1); w_i32_const(b, OK_SET_ITER); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_call(b, rt.fn_collection_seek); w_local_tee(b, 5); w_i32_eqz(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_HOLE); w_return(b); w_end(b);
            w_local_get(b, 5); w_i64_load(b, 0); w_local_set(b, 9);
            w_local_get(b, 5); w_i64_load(b, 8); w_local_set(b, 8);
            w_local_get(b, 0); w_i32_load(b, 28); w_local_tee(b, 6); w_i32_const(b, BI_MAP_ENTRIES); w_i32_eq(b);
            w_local_get(b, 6); w_i32_const(b, BI_SET_ENTRIES); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_new_pair(b, rt, 9, 8, 5); w_return(b); w_end(b);
            w_local_get(b, 8); w_local_get(b, 9); w_local_get(b, 6); w_i32_const(b, BI_MAP_VALUES); w_i32_eq(b); w_select(b); w_return(b);
        w_end(b);
    }
    w_local_get(b, 1); w_i32_const(b, OK_STRING_ITER); w_i32_eq(b);
    w_if(b, WT_VOID);
        // One scalar or lone surrogate in canonical WTF-8.
        w_local_get(b, 0); w_i32_load(b, 32); w_local_tee(b, 2); w_i32_load(b, 0); w_local_set(b, 4);
        w_local_get(b, 3); w_local_get(b, 4); w_i32_ge_u(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_HOLE); w_return(b); w_end(b);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 5); w_i32_load8_u(b, 0); w_local_set(b, 6);
        w_i32_const(b, 1);
        var limits: i64[3] = [192, 224, 240];
        for limit in limits { w_local_get(b, 6); w_i32_const(b, limit); w_i32_ge_u(b); w_i32_add(b); }
        w_local_tee(b, 6); w_local_get(b, 4); w_local_get(b, 3); w_i32_sub(b); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 6); w_end(b);
        w_local_get(b, 0); w_local_get(b, 3); w_local_get(b, 6); w_i32_add(b); w_i32_store(b, 24);
        w_local_get(b, 5); w_local_get(b, 6); w_return_call(b, rt.fn_str_alloc);
    w_end(b);
    // Arrays, typed arrays and array-likes: the length is read every time.
    w_local_get(b, 0); w_i64_load(b, 32); w_local_tee(b, 7); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_HOLE); w_return(b); w_end(b);
    w_i32_const(b, 0); w_local_set(b, 2);
    w_block(b, WT_VOID); w_block(b, WT_VOID);
        w_has_tag_local(b, 7, TAG_OBJ); w_has_tag_local(b, 7, TAG_ARR); w_i32_or(b); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 7); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0); w_local_tee(b, 6); w_i32_const(b, OK_ARR); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_local_set(b, 2); w_array_length(b, 5); w_local_set(b, 4); w_br(b, 2);
        w_end(b);
        w_local_get(b, 6); w_i32_const(b, OK_TARR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 5); w_call(b, rt.fn_typed_length); w_local_tee(b, 4); w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid typed array"); w_end(b);
        w_br(b, 1);
    w_end(b);
        w_arraylike_length(b, wm, rt, m, 7); w_local_set(b, 4);
    w_end(b);
    w_local_get(b, 3); w_local_get(b, 4); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_store(b, 32);
        w_i64_const(b, JS_HOLE); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 24);
    w_local_get(b, 3); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, 9);
    w_local_get(b, 0); w_i32_load(b, 28); w_local_tee(b, 6); w_i32_const(b, BI_ARR_KEYS); w_i32_eq(b);
    w_if(b, WT_VOID); w_local_get(b, 9); w_return(b); w_end(b);
    w_block(b, WT_VOID);
        w_block(b, WT_VOID);
            w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 0);
            w_dense_item(b, 7, 3); w_local_tee(b, 8); w_i64_const(b, JS_HOLE); w_i64_ne(b); w_br_if(b, 1);
        w_end(b);
        w_local_get(b, 7); w_local_get(b, 9); w_call(b, if rt.fn_index_read >= 0 { rt.fn_index_read } else { rt.fn_prop_get }); w_local_set(b, 8);
    w_end(b);
    w_local_get(b, 6); w_i32_const(b, BI_ARR_ENTRIES); w_i32_eq(b);
    w_if(b, WT_VOID); w_new_pair(b, rt, 9, 8, 5); w_return(b); w_end(b);
    w_local_get(b, 8);
    wm_set_func_body(wm, rt.fn_iter_value, 6, 3, 0, b[..]);
}

// The value of an iterator result, or JS_HOLE once it says that it is done.
// Ordinary results are compact objects with these two fields.
fn w_result_value(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, result: i64, ptr: i64, names: i64) {
    w_block(b, WT_I64); w_block(b, WT_VOID);
        w_has_tag_local(b, result, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, result); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i32_load(b, 0); w_br_if(b, 0);
        w_local_get(b, ptr); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, ptr); w_i32_load(b, 12); w_i32_const(b, 2); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, ptr); w_i32_load(b, 24); w_local_set(b, names);
        for swapped in 2 {
            w_local_get(b, names); w_i64_load(b, 8 + swapped * 8); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_i64_eq(b);
            w_local_get(b, names); w_i64_load(b, 16 - swapped * 8); w_push_static_str_atom(b, wm, rt, m, ATOM_DONE); w_i64_eq(b); w_i32_and(b);
            w_if(b, WT_VOID);

                w_i64_const(b, JS_HOLE); w_local_get(b, ptr); w_i64_load(b, RECORD_VALUE_OFFSET + swapped * 8);
                w_local_get(b, ptr); w_i64_load(b, RECORD_VALUE_OFFSET + 8 - swapped * 8); w_call(b, rt.fn_to_bool); w_select(b); w_br(b, 2);
            w_end(b);
        }
    w_end(b);
    w_local_get(b, result); w_push_static_str_atom(b, wm, rt, m, ATOM_DONE); w_call(b, rt.fn_prop_get);
    w_call(b, rt.fn_to_bool);
    w_if(b, WT_VOID); w_i64_const(b, JS_HOLE); w_return(b); w_end(b);
    w_local_get(b, result); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_call(b, rt.fn_prop_get);
    w_end(b);
}

// next() without the result object, for a loop that is the only one to see it.
fn emit_gen_step(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    if rt.fn_gen_step < 0 { return; }
    var b: u8[>..] = [];
    // 0 generator, 1 state or function, 2 frame, 3 argument stack, 4 value
    w_local_get(b, 0); w_i32_load(b, 24); w_local_tee(b, 1); w_i32_const(b, GEN_EXECUTING); w_i32_eq(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Generator is already running"); w_end(b);
    w_local_get(b, 1); w_i32_const(b, GEN_COMPLETED); w_i32_eq(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_HOLE); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, GEN_EXECUTING); w_i32_store(b, 24);
    w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 32);
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_store(b, 40);
    w_local_get(b, 0); w_i32_load(b, 28); w_local_tee(b, 2); w_i32_load(b, 4); w_local_set(b, 1);
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 3);
    w_block(b, WT_VOID); w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        w_local_get(b, 1); w_i32_load(b, 28);
        w_local_get(b, 2); w_i64_load(b, 8); w_local_get(b, 2); w_i32_load(b, 20); w_local_get(b, 2); w_i32_load(b, 16);
        w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
        w_local_get(b, 1); w_i32_load(b, 24);
        w_call_indirect(b, rt.ty_js_fn, 0); w_local_set(b, 4);
    w_end(b); w_br(b, 1); w_end(b);
        w_local_get(b, 3); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 0); w_i32_const(b, GEN_COMPLETED); w_i32_store(b, 24);
        w_throw(b, rt.tag_js_exn);
    w_end(b);
    w_local_get(b, 0); w_i32_load(b, 24); w_local_tee(b, 1); w_i32_const(b, GEN_SUSPENDED); w_i32_eq(b);
    w_if(b, WT_VOID); w_local_get(b, 4); w_return(b); w_end(b);
    // yield* hands on the results of the inner iterator.
    w_local_get(b, 1); w_i32_const(b, GEN_FORWARD); w_i32_eq(b);
    w_if(b, WT_VOID); w_result_value(b, wm, rt, m, 4, 1, 2); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, GEN_COMPLETED); w_i32_store(b, 24);
    w_i64_const(b, JS_HOLE);
    wm_set_func_body(wm, rt.fn_gen_step, 3, 1, 0, b[..]);
}

// A synchronous for-of consumes the result without exposing it. Only
// scalar-replace next() for an intrinsic values iterator over an ordinary
// dense element. Recheck the live length and storage on every iteration.
fn emit_rt_iter_step(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // The consumer prefix has no observable operations up to GetIterator.
    // Test live descriptors without invoking getters or repeating effects.
    if rt.fn_batch_iterator >= 0 {
        emit_batch_publish(wm, rt);
        w_block(b, WT_VOID);
            for k in 2 {
                w_global_get(b, if k == 0 { rt.g_arr_proto } else { rt.g_array_iter_proto });
                if k == 0 { w_i64_const(b, TAG_SYM | SYM_ITERATOR); }
                else { w_push_static_str_atom(b, wm, rt, m, ATOM_NEXT); }
                w_call(b, rt.fn_prop_find_own); w_local_tee(b, 1); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 1); w_replacement_guard(b, rt, if k == 0 { BI_ARR_VALUES } else { BI_ARR_ITER_NEXT });
                w_local_get(b, 1); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b); w_br_if(b, 0);
            }
            w_i32_const(b, 1); w_return(b);
        w_end(b);
        w_i32_const(b, 0);
        wm_set_func_body(wm, rt.fn_batch_iterator, 1, 0, 0, b[..]);
        b.clear();
    }
    // The iterator brand, kind and cached method are stable. The
    // iterable can be exhausted by another alias between two steps.
    w_block(b, WT_VOID);
        w_intrinsic_guard(b, rt, 0, 2, BI_ARR_ITER_NEXT);
        w_has_tag_local(b, 1, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 2);
        w_i32_load(b, 0); w_i32_const(b, OK_ARRAY_ITER); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 2); w_i32_load(b, 28); w_i32_const(b, BI_ARR_VALUES); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 2); w_i64_load(b, 32); w_local_set(b, 0);
        w_has_tag_local(b, 0, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2);
        if rt.fn_batch_publish >= 0 {
            w_i32_load(b, 0); w_i32_const(b, OK_BATCH); w_i32_eq(b);
            w_if(b, WT_VOID);
                // The only consumer has one iterator. Start at the sentinel.
                w_local_get(b, 2); w_local_get(b, 2); w_i32_store(b, 28);
                w_local_get(b, 2); w_return(b);
            w_end(b);
            w_local_get(b, 2);
        }
        w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 2); w_return(b);
    w_end(b);
    // Any other intrinsic iterator with its own next() is its own guard.
    w_block(b, WT_VOID);
        w_plain_callee(b, rt, 0, 2);
        w_has_tag_local(b, 1, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 2); w_i32_load(b, 36);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_local_set(b, 3);
        let nexts: i64[5] = [BI_ARR_ITER_NEXT, BI_MAP_ITER_NEXT, BI_SET_ITER_NEXT, BI_STR_ITER_NEXT, BI_GEN_NEXT];
        let kinds: i64[5] = [OK_ARRAY_ITER, OK_MAP_ITER, OK_SET_ITER, OK_STRING_ITER, OK_GENERATOR];
        let count = if rt.fn_gen_step >= 0 { 5 } else { 4 };
        for k in count { w_i32_const(b, nexts[k]); }
        w_i32_const(b, -1);
        for k in count { w_local_get(b, 3); w_i32_const(b, kinds[count-1-k]); w_i32_eq(b); w_select(b); }
        w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 2); w_return(b);
    w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_iter_guard, 2, 0, 0, b[..]);
    emit_rt_iter_value(wm, rt, m);
    emit_gen_step(wm, rt, m);

    b.clear();
    // 0 cached next, 1 iterator, 2 guard/array, 3 cursor, 4 index, 5 value
    w_block(b, WT_VOID);
        w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 3);
        w_i32_load(b, 32); w_local_get(b, 2); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 3); w_i32_ne(b); w_br_if(b, 1);
            if rt.fn_gen_step >= 0 {
                w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_GENERATOR); w_i32_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 3); w_return_call(b, rt.fn_gen_step); w_end(b);
            }
            w_local_get(b, 3); w_return_call(b, rt.fn_iter_value);
        w_end(b);
        w_local_get(b, 2); w_i32_load(b, 12); w_br_if(b, 0);
        // If sparse tail (+36) exceeds dense prefix (+24), fall back to full ArrayIterator.prototype.next.
        w_local_get(b, 2); w_i32_load(b, 24); w_local_get(b, 2); w_i32_load(b, 36); w_i32_lt_u(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 24); w_local_tee(b, 4);
        w_local_get(b, 2); w_i32_load(b, 24); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i64_const(b, JS_UNDEF); w_i64_store(b, 32);
            w_i64_const(b, JS_HOLE); w_return(b);
        w_end(b);
        w_local_get(b, 4); w_local_get(b, 2); w_i32_load(b, 28); w_i32_ge_u(b); w_br_if(b, 0);
        w_local_get(b, 2); w_i32_load(b, 32); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b);
        w_i32_add(b); w_i64_load(b, 0); w_local_tee(b, 5); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
        w_local_get(b, 3); w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 24);
        w_local_get(b, 5); w_return(b);
    w_end(b);

    // IteratorStepValue for all observable calls. The cursor is still
    // untouched here, including when a hole requires a prototype lookup.
    w_local_get(b, 0); w_local_get(b, 1); w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call); w_local_set(b, 5);
    w_is_objlike_local(b, 5); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Iterator result must be an object"); w_end(b);
    w_result_value(b, wm, rt, m, 5, 2, 4);
    wm_set_func_body(wm, rt.fn_iter_step, 2, 1, 0, b[..]);
}

// rt_iter_to_arr(iterable: i64) -> i64 (TAG_ARR): handles Array, String, Set, Map, TypedArray, and custom [Symbol.iterator]!
fn emit_rt_iter_to_arr(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_call(b, rt.fn_array_source); w_local_tee(b, 1);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_call(b, rt.fn_copy_dense); w_local_tee(b, 2); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 0); w_i64_const(b, TAG_SYM | SYM_ITERATOR);
    w_call(b, rt.fn_prop_get); w_call(b, rt.fn_collect_iter);
    wm_set_func_body(wm, rt.fn_iter_to_arr, 1, 1, 0, b[..]);

    // The caller has already looked up Symbol.iterator. Reading it twice
    // would repeat any getter side effects on the iterable.
    b.clear();
    if rt.fn_chain_lookup >= 0 {
        w_local_get(b, 0); w_call(b, rt.fn_array_source);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_const(b, rt.read_cache + ARRAY_PROTOCOL); w_i64_load(b, 16); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_i32_wrap_i64(b); w_call(b, rt.fn_copy_dense); w_local_tee(b, 2); w_i64_eqz(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
            w_end(b);
        w_end(b);
    }
    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 2);
    w_local_get(b, 1); w_local_get(b, 0); w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call); w_local_set(b, 3);
    w_is_objlike_local(b, 3); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Iterator must be an object"); w_end(b);
    w_local_get(b, 3); w_push_static_str_atom(b, wm, rt, m, ATOM_NEXT);
    w_call(b, rt.fn_prop_get); w_local_set(b, 4);
    w_local_get(b, 4); w_local_get(b, 3); w_call(b, rt.fn_iter_guard); w_i64_extend_i32_u(b); w_local_set(b, 6);
    w_local_get(b, 6); w_local_get(b, 3); w_i64_const(b, 0xFFFFFFFF); w_i64_and(b); w_i64_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_STRING_ITER); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_wrap_i64(b); w_i32_load(b, 32); w_local_get(b, 3); w_i32_wrap_i64(b); w_i32_load(b, 24); w_call(b, rt.fn_ascii_chars); w_local_tee(b, 5);
            w_i64_eqz(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_wrap_i64(b); w_local_get(b, 3); w_i32_wrap_i64(b); w_i32_load(b, 32); w_i32_load(b, 0); w_i32_store(b, 24);
                w_local_get(b, 5); w_return(b);
            w_end(b);
        w_end(b);
    w_end(b);
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
        w_local_get(b, 4); w_local_get(b, 3); w_local_get(b, 6); w_i32_wrap_i64(b); w_call(b, rt.fn_iter_step); w_local_tee(b, 5);
        w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 1);
        w_local_get(b, 2); w_local_get(b, 5);
        w_call(b, rt.fn_arr_push); w_drop(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 2);
    wm_set_func_body(wm, rt.fn_collect_iter, 0, 5, 0, b[..]);
}

// rt_arr_spread(dst_arr: i64, iterable: i64) -> i64 (dst_arr)
fn emit_rt_arr_spread(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 target, 1 source, 2 dense array, 3 length, 4 target address, 5 element
    w_local_get(b, 1); w_call(b, rt.fn_array_source); w_local_set(b, 2);
    w_loop(b, WT_VOID);
        w_local_get(b, 2);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i32_load(b, 24); w_local_tee(b, 3); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
            // Writing behind the end makes room for everything in between.
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 4);
            w_local_get(b, 4); w_i32_load(b, 24); w_local_get(b, 3); w_i32_add(b); w_i32_const(b, 1); w_i32_sub(b);
            w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_arr_set);
            w_local_get(b, 4); w_i32_load(b, 32); w_local_get(b, 4); w_i32_load(b, 24); w_local_get(b, 3); w_i32_sub(b);
            w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 4);
            w_local_get(b, 2); w_i32_load(b, 32); w_local_set(b, 2);
            w_dense_copy(b, 2, 4, 3, 5); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 4);
            w_local_get(b, 4); w_i32_load(b, 24); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i32_sub(b); w_i32_store(b, 24);
        w_end(b);
        // The collected values have no holes.
        w_local_get(b, 1); w_call(b, rt.fn_iter_to_arr); w_local_tee(b, 1); w_i32_wrap_i64(b); w_local_set(b, 2); w_br(b, 0);
    w_end(b);
    w_unreachable(b);
    wm_set_func_body(wm, rt.fn_arr_spread, 3, 1, 0, b[..]);
}

// [[GetOwnProperty]] when only presence and enumerability are observable.
// A zero result means absent, 1 means non-enumerable and 1|PDF_ENUM
// means enumerable. The caller has already performed ToPropertyKey.
fn emit_own_attributes(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 object, 1 key, 2 pointer / argument stack, 3 descriptor
    w_has_tag_local(b, 0, TAG_OBJ);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_i32_eqz(b);
        w_if(b, WT_VOID);
            if rt.fn_record_slot >= 0 {
                w_local_get(b, 2); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 1 | PDF_ENUM); w_i32_const(b, 0);
                    w_local_get(b, 2); w_local_get(b, 1); w_call(b, rt.fn_record_slot); w_select(b); w_return(b);
                w_end(b);
            }
            w_local_get(b, 2); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 2);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ENUM); w_i32_and(b);
                w_i32_const(b, 1); w_i32_or(b); w_return(b);
            w_end(b);
            w_i32_const(b, 0); w_return(b);
        w_end(b);
    w_end(b);
    // Dense indices, strings, namespaces and proxies have their own
    // descriptor rules. Keep the trap and its errors at the point of use.
    w_builtin_pair(b, rt, BI_OBJ_GET_OWN_DESC, 0, 1, 2); w_local_tee(b, 3);
    w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 3); w_push_static_str(b, wm, rt, m, "enumerable"); w_call(b, rt.fn_prop_get);
    w_call(b, rt.fn_to_bool); w_i32_const(b, PDF_ENUM); w_i32_mul(b); w_i32_const(b, 1); w_i32_or(b);
    wm_set_func_body(wm, rt.fn_own_attributes, 1, 1, 0, b[..]);
}

// for-in keeps the current object, its own keys, a cursor and a private
// set of visited strings. Advance only after the previous body completed.
// A non-enumerable own property still shadows the same inherited key.
fn emit_rt_enumeration(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_own_attributes(wm, rt, m);
    {
        var b: u8[>..] = [];
        w_local_get(b, 0); w_i64_const(b, JS_NULL); w_i64_eq(b);
        w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        w_i32_const(b, 40); w_call(b, rt.fn_alloc); w_local_set(b, 1);
        w_local_get(b, 1); w_is_objlike_local(b, 0);
        w_if(b, WT_I64); w_local_get(b, 0);
        w_else(b); w_builtin_one(b, rt, BI_OBJ_CTOR, 0, 2); w_end(b);
        w_i64_store(b, 0);
        w_local_get(b, 1); w_i64_extend_i32_u(b);
        wm_set_func_body(wm, rt.fn_enum_begin, 2, 0, 0, b[..]);
    }
    {
        var b: u8[>..] = [];
        // State contains object (+0), keys (+8), cursor (+16), visited
        // table (+20), first key list until a second level (+24) and the
        // layout of a compact object whose keys these are (+32).
        // 1 state, 2 visited, 3 cursor, 4 argument stack,
        // 5 current object, 6 keys, 7 key
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        w_local_get(b, 1); w_i32_load(b, 20); w_local_set(b, 2);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 1); w_i64_load(b, 0); w_local_tee(b, 5); w_i64_const(b, JS_NULL); w_i64_eq(b); w_br_if(b, 1);
            w_local_get(b, 1); w_i64_load(b, 8); w_local_tee(b, 6); w_i64_eqz(b);
            w_if(b, WT_VOID);
                // At the end of the chain, non-enumerable properties
                // cannot shadow anything. An ordinary terminal object
                // with none to yield needs no keys or visited entries.
                // Recheck on arrival, after any mutations in the loop.
                w_block(b, WT_VOID);
                    w_local_get(b, 5); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_br_if(b, 0);
                    w_local_get(b, 3); w_i32_load(b, 4); w_br_if(b, 0);
                    if rt.g_intrinsic_dirty >= 0 {
                        w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b); w_local_get(b, 3); w_global_get(b, rt.g_obj_proto); w_i32_eq(b); w_i32_and(b);
                        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
                    }
                    w_expand_record(b, rt, 3);
                    w_local_get(b, 3); w_i32_load(b, 12); w_local_set(b, 4);
                    w_local_get(b, 3); w_i32_load(b, 8); w_local_set(b, 3);
                    w_loop(b, WT_VOID);
                        w_local_get(b, 4); w_i32_eqz(b);
                        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
                        w_local_get(b, 3); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ENUM); w_i32_and(b); w_br_if(b, 1);
                        w_local_get(b, 3); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_add(b); w_local_set(b, 3);
                        w_local_get(b, 4); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 4);
                        w_br(b, 0);
                    w_end(b);
                w_end(b);
                // The first key list is already unique. Materialize a
                // visited set only if we actually enumerate a prototype.
                // Keep non-enumerable keys, but ignore entries that were
                // missing when their descriptor was checked.
                w_local_get(b, 1); w_i64_load(b, 24); w_local_tee(b, 6); w_i32_wrap_i64(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 1); w_i32_const(b, 0); w_call(b, rt.fn_new_obj);
                    w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_store(b, 20);
                    w_local_get(b, 6); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 4);
                    w_i32_const(b, 0); w_local_set(b, 3);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, 3); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
                        w_dense_item(b, 6, 3); w_local_set(b, 7);
                        w_has_tag_local(b, 7, TAG_STR);
                        w_if(b, WT_VOID);
                            w_local_get(b, 2); w_local_get(b, 7); w_i64_const(b, JS_TRUE); w_i32_const(b, 0);
                            w_call(b, rt.fn_prop_def_raw);
                        w_end(b);
                        w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3); w_br(b, 0);
                    w_end(b); w_end(b);
                    w_local_get(b, 1); w_i64_const(b, 0); w_i64_store(b, 24);
                w_end(b);
                w_local_get(b, 1); w_builtin_one(b, rt, BI_OBJ_GET_OWN_NAMES, 5, 4); w_local_tee(b, 6); w_i64_store(b, 8);
                w_local_get(b, 1); w_i32_const(b, 0); w_i32_store(b, 16);
                w_local_get(b, 1); w_i64_const(b, 0); w_i64_store(b, 32);
                w_local_get(b, 5); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_i32_eqz(b);
                w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_eq(b); w_i32_and(b);
                w_if(b, WT_VOID); w_local_get(b, 1); w_local_get(b, 3); w_i64_load(b, 20); w_i64_store(b, 32); w_end(b);
            w_end(b);
            w_local_get(b, 1); w_i32_load(b, 16); w_local_tee(b, 3);
            w_local_get(b, 6); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1);
                w_local_get(b, 5); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0);
                w_i32_const(b, OK_PROXY); w_i32_eq(b);
                w_if(b, WT_I64); w_builtin_one(b, rt, BI_REFLECT_GET_PROTO, 5, 4);
                w_else(b);
                    w_local_get(b, 3); w_i32_load(b, 4); w_local_set(b, 3); w_prototype_value(b, 3);
                w_end(b);
                w_i64_store(b, 0);
                w_local_get(b, 2); w_i32_eqz(b);
                w_if(b, WT_VOID); w_local_get(b, 1); w_local_get(b, 6); w_i64_store(b, 24); w_end(b);
                w_local_get(b, 1); w_i64_const(b, 0); w_i64_store(b, 8); w_br(b, 1);
            w_end(b);
            w_dense_item(b, 6, 3); w_local_set(b, 7);
            w_local_get(b, 1); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 16);
            w_local_get(b, 2);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 7); w_call(b, rt.fn_prop_find_own); w_br_if(b, 1);
                w_local_get(b, 5); w_local_get(b, 7); w_call(b, rt.fn_own_attributes); w_local_tee(b, 3);
                w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 2); w_local_get(b, 7); w_i64_const(b, JS_TRUE); w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
            w_else(b);
                // All fields of a compact object are enumerable.
                w_local_get(b, 1); w_i64_load(b, 32); w_i64_eqz(b); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 5); w_i32_wrap_i64(b); w_i64_load(b, 20); w_local_get(b, 1); w_i64_load(b, 32); w_i64_eq(b);
                    w_if(b, WT_VOID); w_local_get(b, 7); w_return(b); w_end(b);
                w_end(b);
                w_local_get(b, 5); w_local_get(b, 7); w_call(b, rt.fn_own_attributes); w_local_tee(b, 4); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 6); w_i32_wrap_i64(b); w_i32_load(b, 32);
                    w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                    w_i64_const(b, JS_UNDEF); w_i64_store(b, 0); w_br(b, 2);
                w_end(b);
                w_local_get(b, 4); w_local_set(b, 3);
            w_end(b);
            w_local_get(b, 3); w_i32_const(b, PDF_ENUM); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 7); w_return(b);
        w_end(b); w_end(b); w_i64_const(b, JS_UNDEF);
        wm_set_func_body(wm, rt.fn_enum_next, 4, 3, 0, b[..]);
    }
}

// Copy a compact object into a literal under construction, which no other
// code has seen. Reading its fields runs no JS. Return the literal, which may
// be a new object, or 0 when the source needs the ordinary steps.
fn emit_copy_record(wm: WasmModule&, rt: const RtPlan&) {
    if rt.fn_copy_record < 0 { return; }
    var b: u8[>..] = [];
    // 0 target, 1 source, 2 excluded names or undefined, 3 count, 4 shape,
    // 5 name or value cursor, 6 capacity, 7 object, 8 exclusion, 9 value, 10 name
    w_local_get(b, 1); w_i32_load(b, 0);
    w_local_get(b, 1); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b); w_i32_eqz(b); w_i32_or(b);
    w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 1); w_i32_load(b, 12); w_local_tee(b, 3); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    // Names that are numbers come first, in another order.
    w_local_get(b, 1); w_i32_load(b, 24); w_local_tee(b, 4); w_local_set(b, 5);
    w_local_get(b, 3); w_local_set(b, 6);
    w_loop(b, WT_VOID);
        if rt.fn_define_private >= 0 {
            w_local_get(b, 5); w_i32_load(b, 12); w_i32_const(b, TAG_STR >> 32); w_i32_ne(b);
            w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        }
        w_local_get(b, 5); w_i32_load(b, 8); w_i32_load8_u(b, 8); w_i32_const(b, 48); w_i32_sub(b); w_i32_const(b, 10); w_i32_lt_u(b);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        big_step(b, 5, 8);
        w_local_get(b, 6); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 6); w_br_if(b, 0);
    w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 7);
    w_block(b, WT_VOID);
        // An empty target takes over a shared shape with all values at once.
        w_local_get(b, 2); w_i64_const(b, JS_UNDEF); w_i64_ne(b); w_br_if(b, 0);
        w_local_get(b, 4); w_i32_const(b, rt.data_end); w_i32_ge_u(b); w_br_if(b, 0);
        w_local_get(b, 4); w_i32_load(b, 0); w_local_get(b, 3); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 7); w_i32_load(b, 12); w_br_if(b, 0);
        w_local_get(b, 7); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 7); w_i32_load(b, 4); w_global_get(b, rt.g_obj_proto); w_i32_ne(b); w_br_if(b, 0);
        // More fields usually follow. Learn how many, as in shape_append.
        w_local_get(b, 3); w_i32_const(b, 4); w_i32_add(b); w_local_set(b, 6);
        w_local_get(b, 4); w_i32_const(b, rt.shape_arena); w_i32_sub(b); w_i32_const(b, SHAPE_ARENA_BYTES); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i32_const(b, 4); w_i32_sub(b); w_i32_load(b, 0); w_local_tee(b, 5);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_i32_const(b, 4); w_i32_sub(b); w_i32_load(b, 0); w_local_tee(b, 5); w_local_get(b, 6); w_i32_gt_u(b);
                w_if(b, WT_VOID); w_local_get(b, 5); w_local_set(b, 6); w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 6); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b); w_call(b, rt.fn_alloc); w_local_tee(b, 7);
        w_global_get(b, rt.g_obj_proto); w_i32_store(b, 4);
        w_local_get(b, 7); w_local_get(b, 3); w_i32_store(b, 12);
        w_local_get(b, 7); w_local_get(b, 6); w_i32_store(b, 16);
        w_local_get(b, 7); w_i32_const(b, OF_RECORD); w_i32_store(b, 20);
        w_local_get(b, 7); w_local_get(b, 4); w_i32_store(b, 24);
        w_local_get(b, 7); w_local_set(b, 5);
        w_loop(b, WT_VOID);
            w_local_get(b, 5); w_record_value(b, rt, 1, 9); w_i64_store(b, RECORD_VALUE_OFFSET);
            big_step(b, 1, 8); big_step(b, 5, 8);
            w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 3); w_br_if(b, 0);
        w_end(b);
        w_local_get(b, 7); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_return(b);
    w_end(b);
    w_loop(b, WT_VOID);
        w_block(b, WT_VOID);
            w_local_get(b, 4); w_i64_load(b, 8); w_local_set(b, 10);
            w_local_get(b, 2); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 24); w_local_set(b, 8);
                w_local_get(b, 5); w_i32_load(b, 32); w_local_set(b, 5);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 8); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 5); w_i64_load(b, 0); w_local_tee(b, 9); w_local_get(b, 10); w_i64_eq(b); w_br_if(b, 3);
                    // Two static names are the same only at one address.
                    w_local_get(b, 9); w_i32_wrap_i64(b); w_i32_const(b, rt.data_end); w_i32_ge_u(b);
                    w_local_get(b, 10); w_i32_wrap_i64(b); w_i32_const(b, rt.data_end); w_i32_ge_u(b); w_i32_or(b);
                    w_if(b, WT_VOID); w_local_get(b, 9); w_local_get(b, 10); w_call(b, rt.fn_seq); w_br_if(b, 4); w_end(b);
                    big_step(b, 5, 8); big_step(b, 8, -1); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
            w_local_get(b, 7); w_local_get(b, 10); w_record_value(b, rt, 1, 9); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_end(b);
        big_step(b, 4, 8); big_step(b, 1, 8);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 3); w_br_if(b, 0);
    w_end(b);
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_copy_record, 6, 2, 0, b[..]);
}

// (target, source address, unused) -> target, or 0 before any effect. Assign
// the fields of one compact object to another. A name that Object.prototype
// doesn't have can't meet a setter or a read-only property, and that holds
// for a whole shape until the prototype grows, so remember the last one.
fn emit_assign_record(wm: WasmModule&, rt: const RtPlan&) {
    if rt.fn_assign_record < 0 { return; }
    var b: u8[>..] = [];
    // 3 count, 4 shape, 5 name or value cursor, 6 remaining, 7 target address, 8 value
    w_block(b, WT_VOID);
        w_local_get(b, 1); w_i32_load(b, 0); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 7); w_i32_load(b, 0); w_br_if(b, 0);
        w_local_get(b, 7); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 7); w_i32_load(b, 4); w_global_get(b, rt.g_obj_proto); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_load(b, 12); w_local_tee(b, 3); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
        w_local_get(b, 1); w_i32_load(b, 24); w_local_tee(b, 4); w_i32_const(b, rt.data_end); w_i32_ge_u(b); w_br_if(b, 0);
        w_local_get(b, 4); w_i32_load(b, 0); w_local_get(b, 3); w_i32_ne(b); w_br_if(b, 0);
        w_i32_const(b, rt.read_cache + ASSIGN_CACHE); w_i64_load(b, 0);
        w_local_get(b, 4); w_i64_extend_i32_u(b); w_global_get(b, rt.g_obj_proto); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_or(b); w_i64_ne(b);
        w_i32_const(b, rt.read_cache + ASSIGN_CACHE); w_i32_load(b, 8); w_global_get(b, rt.g_obj_proto); w_i32_load(b, 12); w_i32_ne(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_set(b, 5); w_local_get(b, 3); w_local_set(b, 6);
            w_loop(b, WT_VOID);
                w_local_get(b, 5); w_i32_load(b, 12); w_i32_const(b, TAG_STR >> 32); w_i32_ne(b); w_br_if(b, 2);
                w_local_get(b, 5); w_i32_load(b, 8); w_i32_load8_u(b, 8); w_i32_const(b, '0'); w_i32_sub(b); w_i32_const(b, 10); w_i32_lt_u(b); w_br_if(b, 2);
                w_global_get(b, rt.g_obj_proto); w_local_get(b, 5); w_i64_load(b, 8); w_call(b, rt.fn_prop_find_own); w_br_if(b, 2);
                big_step(b, 5, 8); w_local_get(b, 6); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 6); w_br_if(b, 0);
            w_end(b);
            w_i32_const(b, rt.read_cache + ASSIGN_CACHE); w_local_get(b, 4); w_i32_store(b, 0);
            w_i32_const(b, rt.read_cache + ASSIGN_CACHE); w_global_get(b, rt.g_obj_proto); w_i32_store(b, 4);
            w_i32_const(b, rt.read_cache + ASSIGN_CACHE); w_global_get(b, rt.g_obj_proto); w_i32_load(b, 12); w_i32_store(b, 8);
        w_end(b);
        w_local_get(b, 7); w_i32_load(b, 12); w_i32_eqz(b); w_local_get(b, 7); w_i32_load(b, 16); w_local_get(b, 3); w_i32_ge_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            // An empty target with enough room takes over the shape.
            w_local_get(b, 7); w_local_get(b, 3); w_i32_store(b, 12);
            w_local_get(b, 7); w_local_get(b, 4); w_i32_store(b, 24);
            w_loop(b, WT_VOID);
                w_local_get(b, 7); w_record_value(b, rt, 1, 8); w_i64_store(b, RECORD_VALUE_OFFSET);
                big_step(b, 1, 8); big_step(b, 7, 8);
                w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 3); w_br_if(b, 0);
            w_end(b);
            w_local_get(b, 0); w_return(b);
        w_end(b);
        w_loop(b, WT_VOID);
            w_local_get(b, 7); w_local_get(b, 4); w_i64_load(b, 8); w_record_value(b, rt, 1, 8); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            big_step(b, 1, 8); big_step(b, 4, 8);
            w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 3); w_br_if(b, 0);
        w_end(b);
        w_local_get(b, 0); w_return(b);
    w_end(b);
    w_i64_const(b, 0);
    wm_set_func_body(wm, rt.fn_assign_record, 5, 1, 0, b[..]);
}

// Push the value of the field at `ptr`. Its text has two holders from now on.
fn w_record_value(b: u8[>..]&, rt: const RtPlan&, ptr: i64, tmp: i64) {
    w_local_get(b, ptr); w_i64_load(b, RECORD_VALUE_OFFSET);
    if rt.fn_text_slot < 0 { return; }
    w_local_tee(b, tmp); w_marked_text(b);
    w_if(b, WT_VOID);
        w_local_get(b, ptr); w_local_get(b, tmp); w_i64_const(b, ~(STR_OWNED | STR_LENT)); w_i64_and(b); w_local_tee(b, tmp);
        w_i64_store(b, RECORD_VALUE_OFFSET);
    w_end(b);
    w_local_get(b, tmp);
}

// CopyDataProperties(dst, src, excluded, assign). Read the key list once,
// then check each descriptor immediately before Get. Earlier getters can
// delete later properties or change their enumerability.
fn emit_rt_copy_properties(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // i32: 4=sp, 5=index, 6=key count, 7=exclusion index, 8=exclusion count
    // i64: 9=keys, 10=key, 11=value
    w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b);
    w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    if rt.fn_new_shaped >= 0 {
        w_has_tag_local(b, 1, TAG_OBJ);
        w_if(b, WT_VOID);
            w_local_get(b, 3);
            w_if(b, WT_I64); w_local_get(b, 0); w_local_get(b, 1); w_i32_wrap_i64(b); w_local_get(b, 2); w_call(b, rt.fn_assign_record);
            w_else(b); w_local_get(b, 0); w_local_get(b, 1); w_i32_wrap_i64(b); w_local_get(b, 2); w_call(b, rt.fn_copy_record); w_end(b);
            w_local_tee(b, 9);
            w_i64_eqz(b); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 9); w_return(b); w_end(b);
        w_end(b);
    }
    w_builtin_one(b, rt, BI_OBJ_CTOR, 1, 4); w_local_set(b, 1);
    w_builtin_one(b, rt, BI_REFLECT_OWN_KEYS, 1, 4); w_local_tee(b, 9);
    w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 6);
    w_has_tag_local(b, 2, TAG_ARR);
    w_if(b, WT_VOID); w_local_get(b, 2); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 8); w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 1);
        w_dense_item(b, 9, 5); w_local_set(b, 10);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
        w_i32_const(b, 0); w_local_set(b, 7);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 7); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_dense_item(b, 2, 7); w_local_get(b, 10); w_call(b, rt.fn_seq); w_br_if(b, 2);
            w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 1); w_local_get(b, 10); w_call(b, rt.fn_own_attributes);
        w_i32_const(b, PDF_ENUM); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 1); w_local_get(b, 10); w_call(b, rt.fn_prop_get); w_local_set(b, 11);
        w_local_get(b, 3);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 10); w_local_get(b, 11);
            w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
        w_else(b);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_get(b, 10); w_local_get(b, 11);
            w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_copy_properties, 5, 3, 0, b[..]);
}

// rt_in(key: i64, obj: i64) -> i64 (JS_TRUE / JS_FALSE)
fn emit_rt_in(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // params: 0=key, 1=obj; locals i32: 2=cur, 3=idx, 4=tmp; local i64: 5=norm_key; local f64: 6=tmp_f
    w_is_objlike_local(b, 1); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot use 'in' operator to search in non-object");
        w_call(b, rt.fn_throw_err);
    w_end(b);
    if rt.fn_has_cached >= 0 {
        w_local_get(b, 1); w_local_get(b, 0); w_call(b, rt.fn_has_cached); w_local_tee(b, 5); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID); w_local_get(b, 5); w_return(b); w_end(b);
    }
    w_object_key(b, rt, 0);
    w_private_key(b, 0);
    w_if(b, WT_VOID);
        w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_get(b, 0);
        if rt.fn_define_private >= 0 { w_i32_const(b, 0); w_call(b, rt.fn_private_slot); } else { w_call(b, rt.fn_prop_find_own); }
        w_select(b); w_return(b);
    w_end(b);
    // Proxy `has` trap dispatch!
    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'has' on a proxy that has been revoked");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_has_tag_local(b, 0, TAG_STR); w_has_tag_local(b, 0, TAG_SYM); w_i32_or(b);
        w_if(b, WT_I64); w_local_get(b, 0); w_else(b); w_local_get(b, 0); w_call(b, rt.fn_to_str); w_end(b);
        w_local_set(b, 5);
        w_local_get(b, 2); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "has");
        w_call(b, rt.fn_prop_get); w_local_set(b, 6);
        w_has_method(b, wm, rt, m, 6);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 4);
            w_local_get(b, 2); w_i64_load(b, 32); w_i64_store(b, 0);
            w_local_get(b, 4); w_local_get(b, 5); w_i64_store(b, 8);
            w_local_get(b, 4); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 6); w_local_get(b, 2); w_i64_load(b, 40); w_local_get(b, 4); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call); w_call(b, rt.fn_to_bool); w_local_set(b, 3);
            w_local_get(b, 4); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 3); w_i32_eqz(b); w_if(b, WT_VOID);
                w_local_get(b, 2); w_i64_load(b, 32); w_local_get(b, 5); w_i64_const(b, JS_UNDEF);
                w_i32_const(b, PROXY_HIDE); w_call(b, rt.fn_proxy_check); w_drop(b);
            w_end(b);
            w_local_get(b, 3); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b);
            w_return(b);
        w_end(b);
        w_local_get(b, 5); w_local_get(b, 2); w_i64_load(b, 32);
        w_call(b, rt.fn_in); w_return(b);
    w_end(b);
    w_boxed_string(b, 1, 6);
    w_if(b, WT_VOID);
        emit_try_index(b, rt, 0, 7); w_local_tee(b, 3);
        w_string_length(b, rt, 6); w_i32_lt_u(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
    w_end(b);
    w_has_tag_local(b, 1, TAG_ARR);
    w_if(b, WT_VOID);
        emit_try_index(b, rt, 0, 7);
        w_local_tee(b, 3); w_i32_const(b, 0); w_i32_ge_s(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 2);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_load(b, 24); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_load(b, 32); w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                w_i64_load(b, 0); w_i64_const(b, JS_HOLE); w_i64_ne(b);
                w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
            w_end(b);

        w_end(b);
    w_end(b);
    w_has_tag_local(b, 0, TAG_STR); w_has_tag_local(b, 0, TAG_SYM); w_i32_or(b);
    w_if(b, WT_I64); w_local_get(b, 0);
    w_else(b); w_local_get(b, 0); w_call(b, rt.fn_to_str);
    w_end(b);
    w_local_set(b, 5);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 2);
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
            w_call(b, rt.fn_in); w_return(b);
        w_end(b);
        w_local_get(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_call(b, rt.fn_typed_index); w_local_tee(b, 3); w_i32_const(b, -1); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_valid_typed_index(b, rt, 2, 3);
                w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_eq(b);
        w_if(b, WT_VOID);
            emit_try_index(b, rt, 5, 7); w_local_tee(b, 3); w_local_get(b, 2); w_i32_load(b, 24); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_load(b, 32); w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                w_i64_load(b, 0); w_i64_const(b, JS_HOLE); w_i64_ne(b);
                w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
            w_end(b);
            w_local_get(b, 5); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_call(b, rt.fn_seq);
            w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
        w_end(b);
        w_local_get(b, 2); w_local_get(b, 5); w_call(b, rt.fn_prop_find_own);
        w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
        w_local_get(b, 2); w_i32_load(b, 4); w_local_set(b, 2);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_i64_const(b, JS_FALSE);
    wm_set_func_body(wm, rt.fn_in, 3, 2, 1, b[..]);
}

// rt_instanceof(obj: i64, ctor: i64) -> i64 (JS_TRUE / JS_FALSE)
fn emit_rt_instanceof(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // InstanceofOperator observes @@hasInstance even on a non-callable
    // object and before the ordinary prototype lookup.
    w_is_objlike_local(b, 1); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected an object after instanceof"); w_end(b);
    // Function.prototype owns a non-writable, non-configurable
    // @@hasInstance. Check the intervening functions for shadows, including
    // the shared %TypedArray% constructor. A symbol needs only identity.
    w_block(b, WT_I64); w_block(b, WT_VOID);
        w_has_tag_local(b, 1, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 2);
        w_loop(b, WT_VOID);
            w_local_get(b, 2); w_global_get(b, rt.g_fn_proto); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_ordinary_instanceof); w_return(b);
            w_end(b);
            w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 1);
            w_local_get(b, 2); w_i32_load(b, 12); w_local_tee(b, 3); w_i32_const(b, 12); w_i32_gt_u(b); w_br_if(b, 1);
            w_local_get(b, 2); w_i32_load(b, 8); w_local_set(b, 4);
            w_block(b, WT_VOID);
                w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 0);
                w_loop(b, WT_VOID);
                    w_local_get(b, 4); w_i64_load(b, 0); w_i64_const(b, TAG_SYM | SYM_HAS_INSTANCE); w_i64_eq(b);
                    w_if(b, WT_VOID);
                        // A shadowing data method is already resolved. Only
                        // accessors and tombstones need the full getter.
                        w_local_get(b, 4); w_i32_load(b, PROP_FLAGS);
                        w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_br_if(b, 4);
                        w_local_get(b, 4); w_i64_load(b, 8); w_br(b, 5);
                    w_end(b);
                    w_local_get(b, 4); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_add(b); w_local_set(b, 4);
                    w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 3); w_br_if(b, 0);
                w_end(b);
            w_end(b);
            w_local_get(b, 2); w_i32_load(b, 4); w_local_set(b, 2); w_br(b, 0);
        w_end(b);
    w_end(b);
        w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_HAS_INSTANCE); w_call(b, rt.fn_prop_get);
    w_end(b); w_local_set(b, 5);
    w_has_method(b, wm, rt, m, 5); w_if(b, WT_VOID);
        // A replaced method, bound function, foreign realm or callable
        // proxy still goes through Call. Only bypass our own intrinsic.
        w_local_get(b, 5); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0);
        w_i32_const(b, OK_FN); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i32_load(b, 36); w_i32_const(b, BI_HAS_INSTANCE); w_i32_eq(b);
            w_local_get(b, 2); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
            w_local_get(b, 2); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_eq(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_ordinary_instanceof); w_return(b);
            w_end(b);
        w_end(b);
        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 2); w_local_get(b, 0); w_i64_store(b, 0);
        w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 5); w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
        w_call(b, rt.fn_call); w_local_get(b, 2); w_global_set(b, rt.g_arg_sp);
        w_call(b, rt.fn_to_bool);
        w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
    w_end(b);
    w_has_tag_local(b, 1, TAG_FN); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Right-hand side of instanceof is not callable"); w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_ordinary_instanceof);
    wm_set_func_body(wm, rt.fn_instanceof, 3, 1, 0, b[..]);

    b.clear();
    w_has_tag_local(b, 1, TAG_FN); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_load(b, 28); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
        w_call(b, rt.fn_instanceof); w_return(b);
    w_end(b);
    w_is_objlike_local(b, 0); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    // Constructors commonly install length, name, prototype in order.
    // Read the live data descriptor, including a reassigned prototype.
    w_block(b, WT_I64); w_block(b, WT_VOID);
        w_local_get(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 2); w_i32_load(b, 12); w_i32_const(b, 3); w_i32_lt_u(b); w_br_if(b, 0);
        w_local_get(b, 2); w_i32_load(b, 8); w_local_tee(b, 3); w_i64_load(b, 2 * PROP_ENTRY_SIZE);
        w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_i64_ne(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 2 * PROP_ENTRY_SIZE + PROP_FLAGS);
        w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i64_load(b, 2 * PROP_ENTRY_SIZE + 8); w_br(b, 1);
    w_end(b);
        w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get);
    w_end(b); w_local_set(b, 4);
    w_is_objlike_local(b, 4); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Constructor prototype is not an object"); w_end(b);
    // Walk object identities directly. Only proxies have an observable
    // [[GetPrototypeOf]] here, including when encountered mid-chain.
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 2);
    w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
        w_if(b, WT_I32);
            w_prototype_value(b, 2); w_local_set(b, 0);
            w_builtin_one(b, rt, BI_OBJ_GET_PROTO, 0, 3); w_local_tee(b, 0);
            w_i64_const(b, JS_NULL); w_i64_eq(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
            w_local_get(b, 0); w_i32_wrap_i64(b);
        w_else(b); w_local_get(b, 2); w_i32_load(b, 4); w_end(b);
        w_local_tee(b, 2); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
        w_local_get(b, 2); w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_ne(b); w_br_if(b, 0);
    w_end(b);
    w_i64_const(b, JS_TRUE);
    wm_set_func_body(wm, rt.fn_ordinary_instanceof, 2, 1, 0, b[..]);
}

// ---------------------------------------------------------------------------
// Functions, Closures, Calls, `new`, Classes, Globals
// ---------------------------------------------------------------------------

// [[Call]] and [[Construct]] prepend the same bound arguments. Reuse
// the incoming vector when bind only supplied a receiver.
fn w_bound_forward(b: u8[>..]&, rt: const RtPlan&, construct: bool) {
    w_local_get(b, 5); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b);
    w_if(b, WT_VOID);
        if construct {
            w_local_get(b, 0); w_local_get(b, 4); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_i32_load(b, 28); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_local_set(b, 4);
            w_end(b);
            w_i64_const(b, JS_UNDEF); w_local_set(b, 1);
        } else {
            w_local_get(b, 5); w_i64_load(b, 40); w_local_set(b, 1);
        }
        w_local_get(b, 5); w_i32_load(b, 28); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_local_set(b, 0);
        w_local_get(b, 5); w_i32_load(b, 48); w_local_tee(b, 5); w_i32_load(b, 24);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_i32_load(b, 24); w_local_get(b, 3); w_i32_add(b); w_i32_const(b, 3); w_i32_shl(b);
            w_call(b, rt.fn_alloc); w_local_set(b, 6);
            w_local_get(b, 6); w_local_get(b, 5); w_i32_load(b, 32);
            w_local_get(b, 5); w_i32_load(b, 24); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
            w_local_get(b, 6); w_local_get(b, 5); w_i32_load(b, 24); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
            w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
            w_local_get(b, 6); w_local_set(b, 2);
            w_local_get(b, 5); w_i32_load(b, 24); w_local_get(b, 3); w_i32_add(b); w_local_set(b, 3);
        w_end(b);
        for k in 5 { w_local_get(b, k); }
        w_call(b, if construct { rt.fn_new } else { rt.fn_call }); w_return(b);
    w_end(b);
}

// A failed check exits the enclosing block before the first write.
fn w_dense_push_guard(b: u8[>..]&, rt: const RtPlan&, receiver: i64, ptr: i64) {
    w_has_tag_local(b, receiver, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, receiver); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i32_load(b, 0);
    w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
    for offset in [12, 20, 36] {
        w_local_get(b, ptr); w_i32_load(b, offset); w_br_if(b, 0);
    }
    w_local_get(b, ptr); w_i32_load(b, 4); w_global_get(b, rt.g_arr_proto); w_i32_ne(b); w_br_if(b, 0);
    w_push_prototype_guard(b, rt);
}

fn w_push_prototype_guard(b: u8[>..]&, rt: const RtPlan&) {
    w_global_get(b, rt.g_arr_proto); w_i32_load(b, 4); w_global_get(b, rt.g_obj_proto); w_i32_ne(b); w_br_if(b, 0);
    w_global_get(b, rt.g_obj_proto); w_i32_load(b, 4); w_br_if(b, 0);
    w_global_get(b, rt.g_arr_proto); w_i32_load(b, 24); w_br_if(b, 0);
    w_global_get(b, rt.g_arr_proto); w_i32_load(b, 12); w_global_get(b, rt.g_array_keys); w_i32_ne(b); w_br_if(b, 0);
    w_global_get(b, rt.g_obj_proto); w_i32_load(b, 12); w_global_get(b, rt.g_object_keys); w_i32_ne(b); w_br_if(b, 0);
}

// Accept only an unbound intrinsic of the active realm. Never dispatch
// based on the spelling of a property alone.
fn w_intrinsic_guard(b: u8[>..]&, rt: const RtPlan&, callee: i64, ptr: i64, builtin: i64) {
    w_has_tag_local(b, callee, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, callee); w_i32_wrap_i64(b); w_local_tee(b, ptr);
    w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
    w_local_get(b, ptr); w_i32_load(b, 36); w_i32_const(b, builtin); w_i32_ne(b); w_br_if(b, 0);
    w_local_get(b, ptr); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b); w_br_if(b, 0);
    w_local_get(b, ptr); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b); w_br_if(b, 0);
}

// What a call has to know about a builtin before it can go straight to its
// body. fn_call treats some of them itself (a shortcut, or a callback that
// takes its record in place of `this`), and the call adapters have inline
// bodies for some, depending on the number of arguments. A new special case
// in either place needs an entry here.
const BIC_CALL: u8 = 1;
const BIC_ARGS: u8 = 2; // shifted by the number of arguments, at most 2
const BIC_COUNT: i64 = BI_SHADOW_WRAP + 32;
// Functions of the host come after all others. They share the entries of low
// numbers, which costs some of them a detour through fn_call and nothing else.
const BIC_MASK: i64 = BI_HOST - 1;

fn w_builtin_class(b: u8[>..]&, rt: const RtPlan&, bi: i64) {
    w_local_get(b, bi); w_i32_const(b, BIC_MASK); w_i32_and(b); w_i32_load8_u(b, rt.bi_class);
}

fn bic_mark(out: u8[>..]&, first: i64, last: i64, bit: u8) {
    for i in last - first + 1 { out[first + i] = out[first + i] | bit; }
}

fn builtin_classes(out: u8[>..]&) {
    out.resize(BIC_COUNT, 0);
    let call: i64[17] = [BI_STR_INDEX_OF, BI_STR_STARTS_WITH, BI_STR_ENDS_WITH, BI_STR_SLICE, BI_DECODE_URI_COMP, BI_MAP_GET,
        BI_ARR_PUSH, BI_FN_CALL, BI_TARR_LENGTH, BI_TARR_BYTES, BI_SHADOW_WRAP, BI_SHADOW_EXPORT, BI_DTF_BOUND, BI_NF_BOUND,
        BI_COLLATOR_BOUND, BI_MODULE_JOB, BI_MODULE_JOB + 1];
    for bi in call { bic_mark(out, bi, bi, BIC_CALL); }
    bic_mark(out, BI_PROMISE_RESOLVE_CB, BI_PROMISE_RESOLVE_CB + 1, BIC_CALL);
    bic_mark(out, BI_CAPABILITY_EXECUTOR, BI_FINALLY_THROW, BIC_CALL);
    bic_mark(out, BI_ADD_INITIALIZER, BI_ACCESS_SET, BIC_CALL);
    bic_mark(out, BI_FROM_NEXT, BI_FROM_CLOSED, BIC_CALL);
    bic_mark(out, BI_DISPOSE_RESUME, BI_DISPOSE_RESUME + 1, BIC_CALL);
    let none: i64[3] = [BI_STR_TRIM, BI_STR_TO_LOWER, BI_STR_TO_UPPER];
    for bi in none { bic_mark(out, bi, bi, BIC_ARGS); }
    let one: i64[10] = [BI_STR_CTOR, BI_STR_INDEX_OF, BI_STR_SLICE, BI_STR_STARTS_WITH, BI_STR_ENDS_WITH, BI_DECODE_URI_COMP,
        BI_ARR_IS_ARRAY, BI_NUM_CTOR, BI_MATH_FLOOR, BI_MATH_ABS];
    for bi in one { bic_mark(out, bi, bi, BIC_ARGS << 1); }
    bic_mark(out, BI_MAP_GET, BI_MAP_DELETE, BIC_ARGS << 1);
    bic_mark(out, BI_SET_ADD, BI_SET_DELETE, BIC_ARGS << 1);
    bic_mark(out, BI_MAP_SET, BI_MAP_SET, BIC_ARGS << 2);
    bic_mark(out, BI_JSON_PARSE, BI_JSON_PARSE, BIC_ARGS << 1);
    bic_mark(out, BI_NUM_IS_NAN, BI_NUM_IS_INTEGER, BIC_ARGS << 1);
    let two: i64[4] = [BI_OBJ_HAS_OWN, BI_STR_SLICE, BI_MATH_MIN, BI_MATH_MAX];
    for bi in two { bic_mark(out, bi, bi, BIC_ARGS << 2); }
}

// Leave the block unless `callee` is a function of this realm that is neither
// a proxy nor bound. Its record is then at `ptr`.
fn w_plain_callee(b: u8[>..]&, rt: const RtPlan&, callee: i64, ptr: i64) {
    w_has_tag_local(b, callee, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, callee); w_i32_wrap_i64(b); w_local_tee(b, ptr);
    w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
    w_local_get(b, ptr); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b); w_br_if(b, 0);
    if rt.g_realm >= 0 {
        w_local_get(b, ptr); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b); w_br_if(b, 0);
    }
}

// rt_call(callee: i64, this_val: i64, argv: i32, argc: i32, new_target: i64) -> i64
fn emit_rt_call(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // Load the current data property before evaluating the argument.
    // The slot stays relative to the live prototype table across growth.
    if rt.fn_get_push >= 0 {
        w_block(b, WT_VOID);
            w_has_tag_local(b, 0, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1);
            w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 1); w_i32_load(b, 12); w_br_if(b, 0);
            w_local_get(b, 1); w_i32_load(b, 4); w_global_get(b, rt.g_arr_proto); w_i32_ne(b); w_br_if(b, 0);
            w_global_get(b, rt.g_arr_proto); w_i32_load(b, 8); w_global_get(b, rt.g_push_offset); w_i32_add(b);
            w_local_tee(b, 1); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_br_if(b, 0);
            w_local_get(b, 1); w_i64_load(b, 8); w_return(b);
        w_end(b);
        // An accessor can retain the array before the argument exists.
        if rt.fn_batch_publish >= 0 { w_local_get(b, 0); w_call(b, rt.fn_batch_publish); }
        w_cancel_batch(b, rt);
        w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "push");
        w_return_call(b, if rt.fn_named_get >= 0 { rt.fn_named_get } else { rt.fn_prop_get });
        wm_set_func_body(wm, rt.fn_get_push, 1, 0, 0, b[..]);
        b.clear();
    }
    // params: 0=callee, 1=this_val, 2=argv, 3=argc, 4=new_target
    // locals i32: 5=ptr, 6=bi, 7=bargs, 8=blen, 9=new_argv, 10=i, 11=saved_sp
    // locals i64: 12=target_fn, 13=res
    // Never allow dead-catch `g_catch_silent = 1` to leak into any JS call, getter, Proxy trap,
    // or runtime `w_try_table_catch` (e.g. `new Promise`, `async`, `DisposableStack`).
    if rt.g_catch_silent >= 0 {
        w_global_get(b, rt.g_catch_silent);
        w_if(b, WT_VOID);
            w_i32_const(b, 0); w_global_set(b, rt.g_catch_silent);
            w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 4);
            w_call(b, rt.fn_call); w_local_set(b, 13);
            if rt.g_intrinsic_dirty >= 0 {
                w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b);
            } else {
                w_i32_const(b, 1);
            }
            w_global_set(b, rt.g_catch_silent);
            w_local_get(b, 13); w_return(b);
        w_end(b);
    }
    w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Value is not a function");
        w_call(b, rt.fn_throw_err);
    w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 5);
    // Proxy `apply` trap dispatch!
    w_local_get(b, 5); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'apply' on a proxy that has been revoked");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_local_get(b, 5); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "apply");
        w_call(b, rt.fn_prop_get); w_local_set(b, 12);
        w_has_method(b, wm, rt, m, 12);
        w_if(b, WT_VOID);
            // Build args array from (argv, argc)
            w_local_get(b, 3); w_call(b, rt.fn_new_arr); w_local_set(b, 13);
            w_i32_const(b, 0); w_local_set(b, 10);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 10); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 13); w_local_get(b, 2); w_local_get(b, 10); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
                w_call(b, rt.fn_arr_push); w_drop(b);
                w_local_get(b, 10); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 10); w_br(b, 0);
            w_end(b); w_end(b);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
            w_local_get(b, 5); w_i64_load(b, 32); w_i64_store(b, 0);
            w_local_get(b, 11); w_local_get(b, 1); w_i64_store(b, 8);
            w_local_get(b, 11); w_local_get(b, 13); w_i64_store(b, 16);
            w_local_get(b, 11); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 12); w_local_get(b, 5); w_i64_load(b, 40); w_local_get(b, 11); w_i32_const(b, 3); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call); w_local_set(b, 13);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 13); w_return(b);
        w_end(b);
        w_local_get(b, 5); w_i64_load(b, 32); w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 4);
        w_call(b, rt.fn_call); w_return(b);
    w_end(b);
    w_bound_forward(b, rt, false);

    if rt.g_realm >= 0 {
        // Bound functions and proxies have already forwarded to the target.
        // Re-enter through the same ABI. Restore the caller on both exits,
        // including a JS throw from a callback in a different realm.
        w_local_get(b, 5); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_realm); w_local_set(b, 7);
            w_local_get(b, 5); w_i32_load(b, 52); w_call(b, rt.fn_enter_realm);
            w_block(b, WT_I64);
            w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                for i in 5 { w_local_get(b, i); }
                w_call(b, rt.fn_call);
                w_local_get(b, 7); w_call(b, rt.fn_enter_realm); w_return(b);
            w_end(b);
            w_unreachable(b); w_end(b);
            w_local_get(b, 7); w_call(b, rt.fn_enter_realm); w_throw(b, rt.tag_js_exn);
        w_end(b);
    }

    // Builtin dispatch?
    w_local_get(b, 5); w_i32_load(b, 36); w_local_tee(b, 6);
    w_if(b, WT_VOID);
        if rt.fn_call_builtin >= 0 {
            // Fast paths only after builtin identity, proxy and realm dispatch.
            // No arguments need coercion here. Byte offsets are UTF-16 indices
            // on an ASCII receiver, even when the needle contains non-ASCII.
            w_local_get(b, 6); w_i32_const(b, BI_STR_INDEX_OF); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_const(b, 1); w_i32_ne(b); w_br_if(b, 0);
                w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 2); w_i64_load(b, 0); w_local_set(b, 12);
                w_has_tag_local(b, 12, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 7);
                w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 7); w_local_get(b, 12); w_i32_wrap_i64(b);
                w_i32_const(b, 0); w_call(b, rt.fn_str_index_of);
                w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b); w_return(b);
            w_end(b);
            // Default startsWith/endsWith need no UTF-16 buffers. An ASCII
            // needle cannot match part of a multibyte character, even on a
            // receiver containing surrogate pairs or lone surrogates.
            rx_between(b, 6, BI_STR_STARTS_WITH, BI_STR_ENDS_WITH);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_const(b, 1); w_i32_ne(b); w_br_if(b, 0);
                w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 2); w_i64_load(b, 0); w_local_set(b, 12);
                w_has_tag_local(b, 12, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 12); w_i32_wrap_i64(b); w_local_tee(b, 8);
                w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 8); w_i32_load(b, 0); w_local_tee(b, 9);
                w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 7); w_i32_load(b, 0); w_local_tee(b, 10);
                w_i32_gt_u(b); w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
                w_local_get(b, 6); w_i32_const(b, BI_STR_ENDS_WITH); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 7); w_local_get(b, 10); w_local_get(b, 9); w_i32_sub(b); w_i32_add(b); w_local_set(b, 7);
                w_end(b);
                w_loop(b, WT_VOID);
                    w_local_get(b, 9); w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
                    w_local_get(b, 7); w_i32_load8_u(b, 8); w_local_get(b, 8); w_i32_load8_u(b, 8); w_i32_ne(b);
                    w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
                    big_step(b, 7, 1); big_step(b, 8, 1); big_step(b, 9, -1); w_br(b, 0);
                w_end(b);
            w_end(b);
            w_local_get(b, 6); w_i32_const(b, BI_STR_SLICE); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 2); w_i64_load(b, 0); w_local_set(b, 12);
                w_is_num_local(b, 12); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 7);
                w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 7); w_i32_load(b, 0); w_local_set(b, 8);
                w_local_get(b, 3); w_i32_const(b, 1); w_i32_gt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 2); w_i64_load(b, 8); w_local_set(b, 13);
                    w_is_num_local(b, 13); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 13); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b); w_local_set(b, 8);
                w_end(b);
                w_local_get(b, 7); w_local_get(b, 12); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
                w_local_get(b, 8); w_call(b, rt.fn_str_slice); w_return(b);
            w_end(b);
            w_local_get(b, 6); w_i32_const(b, BI_DECODE_URI_COMP); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 2); w_i64_load(b, 0); w_local_set(b, 12);
                w_has_tag_local(b, 12, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 12); w_i32_wrap_i64(b); w_local_get(b, 6);
                w_call(b, rt.fn_uri); w_return(b);
            w_end(b);
            if rt.collections {
                w_local_get(b, 6); w_i32_const(b, BI_MAP_GET); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_has_tag_local(b, 1, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 7); w_i32_load(b, 0);
                    w_i32_const(b, OK_MAP); w_i32_ne(b); w_br_if(b, 0);
                    w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, 6); w_local_get(b, 7); w_local_get(b, 2); w_i64_load(b, 0); w_i64_const(b, JS_UNDEF);
                    w_return_call(b, rt.fn_collection_call);
                w_end(b);
            }
            // Direct append for ordinary extensible arrays with the original
            // prototype chain. Reject sparse lengths, locked arrays, indexed
            // descriptors and inherited setters before writing anything.
            w_local_get(b, 6); w_i32_const(b, BI_ARR_PUSH); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_dense_push_guard(b, rt, 1, 7);
                w_local_get(b, 7); w_i32_load(b, 24); w_local_tee(b, 8);
                w_local_get(b, 3); w_i32_add(b); w_local_tee(b, 9);
                w_local_get(b, 8); w_i32_ge_u(b);
                w_local_get(b, 9); w_i32_const(b, 268435455); w_i32_le_u(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 9); w_local_get(b, 7); w_i32_load(b, 28); w_i32_le_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 3);
                        w_if(b, WT_VOID);
                            w_local_get(b, 7); w_i32_load(b, 32); w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                            w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
                            w_local_get(b, 7); w_local_get(b, 9); w_i32_store(b, 24);
                        w_end(b);
                        w_local_get(b, 9); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
                    w_else(b);
                        // Grow once via the final element, then bulk-copy the prefix.
                        w_local_get(b, 7); w_local_get(b, 9); w_i32_const(b, 1); w_i32_sub(b);
                        w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
                        w_call(b, rt.fn_arr_set);
                        w_local_get(b, 3); w_i32_const(b, 1); w_i32_gt_u(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 7); w_i32_load(b, 32); w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                            w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
                        w_end(b);
                        w_local_get(b, 9); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
                    w_end(b);
                w_end(b);
                w_i32_const(b, 0); w_local_set(b, 10);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 10); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 7); w_local_get(b, 7); w_i32_load(b, 24);
                    w_local_get(b, 2); w_local_get(b, 10); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
                    w_call(b, rt.fn_arr_set);
                    w_local_get(b, 10); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 10); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 7); w_i32_load(b, 24); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_return(b);
            w_end(b);
            w_local_get(b, 6); w_i32_const(b, BI_SHADOW_WRAP); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_i64_load(b, 40);
                for i in 4 { w_local_get(b, i+1); }
                w_call(b, rt.fn_shadow_call); w_return(b);
            w_end(b);
            // Internal callbacks retain their record independently of this.
            w_local_get(b, 6); w_i32_const(b, BI_PROMISE_RESOLVE_CB); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b);
            w_local_get(b, 6); w_i32_const(b, BI_CAPABILITY_EXECUTOR); w_i32_sub(b);
            w_i32_const(b, BI_FINALLY_THROW - BI_CAPABILITY_EXECUTOR); w_i32_le_u(b); w_i32_or(b);
            if rt.decorators {
                w_local_get(b, 6); w_i32_const(b, BI_ADD_INITIALIZER); w_i32_sub(b);
                w_i32_const(b, BI_ACCESS_SET - BI_ADD_INITIALIZER); w_i32_le_u(b); w_i32_or(b);
            }
            w_local_get(b, 6); w_i32_const(b, BI_SHADOW_EXPORT); w_i32_eq(b); w_i32_or(b);
            w_local_get(b, 6); w_i32_const(b, BI_DTF_BOUND); w_i32_eq(b); w_i32_or(b);
            w_local_get(b, 6); w_i32_const(b, BI_NF_BOUND); w_i32_eq(b); w_i32_or(b);
            w_local_get(b, 6); w_i32_const(b, BI_COLLATOR_BOUND); w_i32_eq(b); w_i32_or(b);
            if rt.fn_module_load >= 0 {
                w_local_get(b, 6); w_i32_const(b, BI_MODULE_JOB); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b); w_i32_or(b);
            }
            w_local_get(b, 6); w_i32_const(b, BI_FROM_NEXT); w_i32_sub(b); w_i32_const(b, BI_FROM_CLOSED - BI_FROM_NEXT); w_i32_le_u(b); w_i32_or(b);
            w_local_get(b, 6); w_i32_const(b, BI_DISPOSE_RESUME); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b); w_i32_or(b);
            w_if(b, WT_VOID); w_local_get(b, 5); w_i64_load(b, 40); w_local_set(b, 1); w_end(b);
            w_local_get(b, 6); w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 4);
            w_call(b, rt.fn_call_builtin); w_return(b);
        }
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);

    w_record_call(b, rt, 5, 7, -1, 0);
    // Compiled JS function direct table dispatch (`call_indirect`)!
    w_local_get(b, 5); w_i32_load(b, 28); // env_ptr
    w_local_get(b, 1); // this_val
    w_local_get(b, 2); // argv
    w_local_get(b, 3); // argc
    // Generator functions cannot be constructed, so their fifth parameter
    // carries the function on creation and the iterator on resumption.
    w_local_get(b, 0); w_local_get(b, 4);
    w_local_get(b, 5); w_i32_load(b, 20); w_i32_const(b, OF_GENERATOR); w_i32_and(b); w_select(b);
    w_local_get(b, 5); w_i32_load(b, 24); // table_idx
    w_return_call_indirect(b, rt.ty_js_fn, 0);
    wm_set_func_body(wm, if rt.fn_call_slow >= 0 { rt.fn_call_slow } else { rt.fn_call }, 7, 2, 0, b[..]);
    if rt.fn_call_slow >= 0 {
        // Ordinary functions of this realm need none of the checks above.
        b.clear();
        w_block(b, WT_VOID);
            if rt.g_catch_silent >= 0 { w_global_get(b, rt.g_catch_silent); w_br_if(b, 0); }
            w_plain_callee(b, rt, 0, 5);
            w_local_get(b, 5); w_i32_load(b, 36); w_local_set(b, 6);
            w_local_get(b, 6); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_record_call(b, rt, 5, 7, -1, 0);
                w_local_get(b, 5); w_i32_load(b, 28);
                for i in 3 { w_local_get(b, i + 1); }
                w_local_get(b, 0); w_local_get(b, 4);
                w_local_get(b, 5); w_i32_load(b, 20); w_i32_const(b, OF_GENERATOR); w_i32_and(b); w_select(b);
                w_local_get(b, 5); w_i32_load(b, 24); w_return_call_indirect(b, rt.ty_js_fn, 0);
            w_end(b);
            // f.call(receiver, ...) is a call of f.
            w_local_get(b, 6); w_i32_const(b, BI_FN_CALL); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_local_get(b, 2); w_i32_const(b, 0);
                    w_i64_const(b, JS_UNDEF); w_return_call(b, rt.fn_call);
                w_end(b);
                w_local_get(b, 1); w_local_get(b, 2); w_i64_load(b, 0);
                w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b);
                w_i64_const(b, JS_UNDEF); w_return_call(b, rt.fn_call);
            w_end(b);
            w_builtin_class(b, rt, 6); w_i32_const(b, BIC_CALL); w_i32_and(b); w_br_if(b, 0);
            w_local_get(b, 6); for i in 4 { w_local_get(b, i + 1); }
            w_return_call(b, rt.fn_call_builtin);
        w_end(b);
        for i in 5 { w_local_get(b, i); }
        w_return_call(b, rt.fn_call_slow);
        wm_set_func_body(wm, rt.fn_call, 3, 0, 0, b[..]);
    }
}

// rt_call_spread(callee: i64, this_val: i64, args_arr: i64, new_target: i64) -> i64
fn emit_rt_call_spread(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // The lowering and CreateListFromArrayLike both provide a private
    // dense snapshot. Its storage is already a contiguous argv vector.
    w_local_get(b, 0); w_local_get(b, 1);
    w_local_get(b, 2); w_i32_wrap_i64(b); w_i32_load(b, 32);
    w_local_get(b, 2); w_i32_wrap_i64(b); w_i32_load(b, 24);
    w_local_get(b, 3); w_call(b, rt.fn_call);
    wm_set_func_body(wm, rt.fn_call_spread, 0, 0, 0, b[..]);
}

// GetFunctionRealm runs after a prototype getter has returned a
// primitive. The getter may have revoked any proxy in the target chain.
fn emit_rt_function_realm(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Revoked proxy has no function realm"); w_end(b);
            w_local_get(b, 0); w_i32_load(b, 32); w_local_set(b, 0); w_br(b, 1);
        w_end(b);
        w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 0); w_i32_load(b, 28); w_local_set(b, 0); w_br(b, 0);
    w_end(b); w_end(b);
    if rt.g_realm >= 0 { w_local_get(b, 0); w_i32_load(b, 52); }
    else { w_i32_const(b, 0); }
    wm_set_func_body(wm, rt.fn_function_realm, 0, 0, 0, b[..]);
}

fn w_default_prototype(b: u8[>..]&, rt: const RtPlan&, target: i64, fallback: i64) {
    w_local_get(b, target); w_i32_wrap_i64(b); w_call(b, rt.fn_function_realm);
    if rt.g_realm >= 0 { w_i32_load(b, (fallback - rt.g_global_obj) * 4); }
    else { w_drop(b); w_global_get(b, fallback); }
}

// GetPrototypeFromConstructor performs a single observable Get.
// Only a primitive result needs GetFunctionRealm (including checks
// for revoked proxies). Leave the unboxed prototype on the stack.
fn w_constructor_proto(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, target: i64, scratch: i64, fallback: i64) {
    w_local_get(b, target); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, scratch);
    w_is_objlike_local(b, scratch); w_if(b, WT_I32);
        w_local_get(b, scratch); w_i32_wrap_i64(b);
    w_else(b); w_default_prototype(b, rt, target, fallback); w_end(b);
}

// rt_new(ctor: i64, unused_this: i64, argv: i32, argc: i32, new_target: i64) -> i64
fn emit_rt_new(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // params: 0=ctor, 1=unused, 2=argv, 3=argc, 4=new_target
    // locals i32: 5=proto_ptr, 6=bi; locals i64: 7=proto_val, 8=inst, 9=res
    w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Value is not a constructor");
        w_call(b, rt.fn_throw_err);
    w_end(b);
    // Non-constructible builtins (methods, Math.*, Array.isArray, etc.) throw TypeError on `new`!
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 20); w_i32_const(b, OF_NO_CTOR); w_i32_and(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Value is not a constructor");
        w_call(b, rt.fn_throw_err);
    w_end(b);
    // Also validate `newTarget` (param 4) is a constructor when provided!
    w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_has_tag_local(b, 4, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "newTarget is not a constructor");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_load(b, 20); w_i32_const(b, OF_NO_CTOR); w_i32_and(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "newTarget is not a constructor");
            w_call(b, rt.fn_throw_err);
        w_end(b);
    w_end(b);
    w_bound_forward(b, rt, true);
    // Proxy `construct` trap dispatch!
    w_local_get(b, 5); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_i32_load(b, 20); w_i32_const(b, OF_PROXY_REVOKED); w_i32_and(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot perform 'construct' on a proxy that has been revoked");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_local_get(b, 5); w_i64_load(b, 40); w_push_static_str(b, wm, rt, m, "construct");
        w_call(b, rt.fn_prop_get); w_local_set(b, 7);
        w_has_method(b, wm, rt, m, 7);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_call(b, rt.fn_new_arr); w_local_set(b, 8);
            w_i32_const(b, 0); w_local_set(b, 6);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 6); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 8); w_local_get(b, 2); w_local_get(b, 6); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
                w_call(b, rt.fn_arr_push); w_drop(b);
                w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6); w_br(b, 0);
            w_end(b); w_end(b);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 6);
            w_local_get(b, 5); w_i64_load(b, 32); w_i64_store(b, 0);
            w_local_get(b, 6); w_local_get(b, 8); w_i64_store(b, 8);
            w_local_get(b, 6); w_local_get(b, 4); w_i64_store(b, 16);
            w_local_get(b, 6); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 7); w_local_get(b, 5); w_i64_load(b, 40); w_local_get(b, 6); w_i32_const(b, 3); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call); w_local_set(b, 9);
            w_local_get(b, 6); w_global_set(b, rt.g_arg_sp);
            w_is_objlike_local(b, 9); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "'construct' on proxy: trap returned non-object");
                w_call(b, rt.fn_throw_err);
            w_end(b);
            w_local_get(b, 9); w_return(b);
        w_end(b);
        w_local_get(b, 5); w_i64_load(b, 32); w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 4);
        w_call(b, rt.fn_new); w_return(b);
    w_end(b);
    // Builtin constructors construct and return their specialized object directly.
    w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 36); w_local_tee(b, 6);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 4);
        w_call(b, rt.fn_call); w_return(b);
    w_end(b);
    // Derived constructors allocate through super, which is also the first
    // point at which the new target's prototype may be observed.
    w_local_get(b, 5); w_i32_load(b, 20); w_i32_const(b, OF_DERIVED); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i64_const(b, JS_TDZ); w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 4);
        w_call(b, rt.fn_call); w_call(b, rt.fn_check_tdz); w_local_set(b, 9);
        w_is_objlike_local(b, 9); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid derived constructor return"); w_end(b);
        w_local_get(b, 9); w_return(b);
    w_end(b);
    // Determine the prototype in the new target’s realm. An ordinary
    // function starts with length, name and prototype, in this order.
    w_block(b, WT_VOID);
        if rt.fn_new_shaped >= 0 {
            w_block(b, WT_VOID);
                w_has_tag_local(b, 4, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 4); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
                w_local_get(b, 5); w_i32_load(b, 12); w_i32_const(b, 3); w_i32_lt_u(b); w_br_if(b, 0);
                w_local_get(b, 5); w_i32_load(b, 8); w_local_tee(b, 6); w_i64_load(b, 2 * PROP_ENTRY_SIZE);
                w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_i64_ne(b); w_br_if(b, 0);
                w_local_get(b, 6); w_i32_load(b, 2 * PROP_ENTRY_SIZE + PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_br_if(b, 0);
                w_local_get(b, 6); w_i64_load(b, 2 * PROP_ENTRY_SIZE + 8); w_local_set(b, 7); w_br(b, 1);
            w_end(b);
        }
        w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE);
        w_call(b, rt.fn_prop_get); w_local_set(b, 7);
    w_end(b);
    w_is_objlike_local(b, 7);
    w_if(b, WT_I32); w_local_get(b, 7); w_i32_wrap_i64(b);
    w_else(b); w_default_prototype(b, rt, 4, rt.g_obj_proto);
    w_end(b);
    w_local_set(b, 5);
    w_block(b, WT_VOID);
        if rt.shape_root_count > 0 {
            w_block(b, WT_VOID);
                w_has_tag_local(b, 4, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 4); w_i32_wrap_i64(b); w_local_tee(b, 6); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b);
                w_local_get(b, 6); w_i32_load(b, 36); w_i32_or(b); w_br_if(b, 0);
                w_local_get(b, 6); w_i32_load(b, 24); w_i32_const(b, rt.shape_root_slot); w_i32_sub(b); w_local_tee(b, 6);
                w_i32_const(b, rt.shape_root_count); w_i32_ge_u(b); w_br_if(b, 0);
                w_local_get(b, 5); w_local_get(b, 6); w_i32_const(b, SHAPE_ROOT_BYTES); w_i32_mul(b);
                w_i32_const(b, rt.shape_roots); w_i32_add(b); w_call(b, rt.fn_new_shaped); w_local_set(b, 8); w_br(b, 1);
            w_end(b);
        }
        w_local_get(b, 5); w_call(b, rt.fn_new_obj); w_local_set(b, 8);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 8); w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 4);
    w_call(b, rt.fn_call); w_local_set(b, 9);
    w_is_objlike_local(b, 9);
    w_if(b, WT_I64); w_local_get(b, 9);
    w_else(b); w_local_get(b, 8);
    w_end(b);
    wm_set_func_body(wm, rt.fn_new, 2, 3, 0, b[..]);
}

// rt_new_spread(ctor: i64, unused: i64, args_arr: i64, new_target: i64) -> i64
fn emit_rt_new_spread(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // The lowering and CreateListFromArrayLike both provide a private
    // dense snapshot. Its storage is already a contiguous argv vector.
    w_local_get(b, 0); w_local_get(b, 1);
    w_local_get(b, 2); w_i32_wrap_i64(b); w_i32_load(b, 32);
    w_local_get(b, 2); w_i32_wrap_i64(b); w_i32_load(b, 24);
    w_local_get(b, 3); w_call(b, rt.fn_new);
    wm_set_func_body(wm, rt.fn_new_spread, 0, 0, 0, b[..]);
}

// rt_class_init(ctor_val: i64, super_val: i64) -> i64 (ctor_val)
fn emit_rt_class_init(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // params: 0=ctor, 1=super; locals i64: 2=cproto, 3=sproto
    w_local_get(b, 0); w_i32_wrap_i64(b); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE);
    w_call(b, rt.fn_prop_find_own); w_i32_const(b, 0); w_i32_store(b, PROP_FLAGS);
    w_local_get(b, 1); w_i64_const(b, JS_TDZ); w_i64_eq(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_const(b, OF_DERIVED); w_i32_store(b, 20);
    w_local_get(b, 0); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, 2);
    w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_NULL); w_local_set(b, 3);
    w_else(b);
        w_has_tag_local(b, 1, TAG_FN);
        w_if(b, WT_I32); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 20); w_i32_const(b, OF_NO_CTOR); w_i32_and(b);
        w_else(b); w_i32_const(b, 1); w_end(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Class extends a non-constructor"); w_end(b);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_store(b, 4);
        w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, 3);
        w_is_objlike_local(b, 3); w_i32_eqz(b); w_local_get(b, 3); w_i64_const(b, JS_NULL); w_i64_ne(b); w_i32_and(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid superclass prototype"); w_end(b);
    w_end(b);
    w_local_get(b, 2); w_i32_wrap_i64(b); w_local_get(b, 3); w_i32_wrap_i64(b);
    w_i32_const(b, 0); w_is_objlike_local(b, 3); w_select(b); w_i32_store(b, 4);
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_class_init, 0, 2, 0, b[..]);
}

// Globals: rt_global_get / rt_global_set / rt_global_decl / rt_global_typeof
// Object environment records resolve inherited bindings as well as own
// properties. A declaration still checks only the global object's own keys.
fn w_has_global_binding(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 0); w_global_get(b, rt.g_global_obj); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    w_call(b, rt.fn_in); w_i64_const(b, JS_TRUE); w_i64_eq(b);
}

fn emit_rt_globals(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // rt_global_get(key_val: i64) -> i64
    {
        var b: u8[>..] = [];
        // param 0: key
        if rt.g_script_scope >= 0 {
            w_global_get(b, rt.g_script_scope); w_local_get(b, 0); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 1);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_i64_load(b, 8); w_call(b, rt.fn_check_tdz); w_return(b);
            w_end(b);
        }
        w_has_global_binding(b, rt);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_global_obj); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
            w_local_get(b, 0); w_call(b, rt.fn_prop_get); w_return(b);
        w_end(b);
        w_i32_const(b, 2); // ReferenceError
        w_local_get(b, 0); w_push_static_str(b, wm, rt, m, " is not defined"); w_call(b, rt.fn_str_concat);
        w_call(b, rt.fn_throw_err);
        w_i64_const(b, JS_UNDEF);
        wm_set_func_body(wm, rt.fn_global_get, 1, 0, 0, b[..]);
    }
    // rt_global_set(key_val: i64, val: i64, strict: i32) -> void
    {
        var b: u8[>..] = [];
        // params: 0=key, 1=val, 2=write mode (sloppy, strict, initialize)
        if rt.g_script_scope >= 0 {
            w_global_get(b, rt.g_script_scope); w_local_get(b, 0); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 3);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_const(b, 2); w_i32_ne(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 3); w_i64_load(b, 8); w_call(b, rt.fn_check_tdz); w_drop(b);
                    w_local_get(b, 3); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_WRITABLE); w_i32_and(b); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Assignment to constant variable"); w_end(b);
                w_end(b);
                w_local_get(b, 3); w_local_get(b, 1); w_i64_store(b, 8); w_return(b);
            w_end(b);
        }
        w_has_global_binding(b, rt);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_global_obj); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
            w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_call(b, rt.fn_prop_set); w_drop(b);
            w_return(b);
        w_end(b);
        w_local_get(b, 2);
        w_if(b, WT_VOID);
            w_i32_const(b, 2);
            w_push_static_str(b, wm, rt, m, "Assignment to undeclared variable in strict mode");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_global_get(b, rt.g_global_obj); w_local_get(b, 0); w_local_get(b, 1); w_i32_const(b, PDF_DEFAULT);
        w_call(b, rt.fn_prop_def_raw);
        wm_set_func_body(wm, rt.fn_global_set, 1, 0, 0, b[..]);
    }
    // rt_global_decl(key_val: i64) -> void (declares undefined if absent)
    {
        var b: u8[>..] = [];
        w_global_get(b, rt.g_global_obj); w_local_get(b, 0); w_call(b, rt.fn_prop_find_own); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_global_obj); w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i32_const(b, PDF_WRITABLE | PDF_ENUM);
            w_call(b, rt.fn_prop_def_raw);
        w_end(b);
        wm_set_func_body(wm, rt.fn_global_decl, 0, 0, 0, b[..]);
    }
    // rt_global_typeof(key_val: i64) -> i64
    {
        var b: u8[>..] = [];
        // param 0: key
        w_has_global_binding(b, rt);
        if rt.g_script_scope >= 0 {
            w_global_get(b, rt.g_script_scope); w_local_get(b, 0); w_call(b, rt.fn_prop_find_own); w_i32_or(b);
        }
        w_if(b, WT_I64);
            w_local_get(b, 0); w_call(b, rt.fn_global_get); w_call(b, rt.fn_typeof);
        w_else(b);
            w_push_static_str(b, wm, rt, m, "undefined");
        w_end(b);
        wm_set_func_body(wm, rt.fn_global_typeof, 0, 0, 0, b[..]);
    }
}

// Canonical array-index strings are decimal, with no leading zeroes, and
// exclude 2^32-1. The sentinel sorts other strings after every array index.
fn emit_rt_index_key(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 string ptr, 1 length, 2 index, 3 digit, 4 accumulator
    w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 1);
    w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 9); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    w_local_get(b, 1); w_i32_const(b, 1); w_i32_gt_u(b);
    w_local_get(b, 0); w_i32_load8_u(b, 8); w_i32_const(b, 48); w_i32_eq(b); w_i32_and(b);
    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    w_loop(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8);
        w_i32_const(b, 48); w_i32_sub(b); w_local_tee(b, 3); w_i32_const(b, 9); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
        w_local_get(b, 4); w_i64_const(b, 10); w_i64_mul(b);
        w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, 4);
        w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 2);
        w_local_get(b, 1); w_i32_lt_u(b); w_br_if(b, 0);
    w_end(b);
    w_i32_const(b, -1); w_local_get(b, 4); w_i32_wrap_i64(b);
    w_local_get(b, 4); w_i64_const(b, 4294967295); w_i64_ge_u(b); w_select(b);
    wm_set_func_body(wm, rt.fn_index_key, 3, 1, 0, b[..]);
}

// Stable insertion of numeric keys into an ordinary object's key snapshot.
// Already sorted dense indices and non-index keys require a single pass.
fn emit_rt_order_keys(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 keys, 1 start, 2 end, 3 current, 4 insert, 5 index, 6 value
    w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 32); w_local_tee(b, 1); w_local_tee(b, 3);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 3); w_i64_load(b, 0); w_local_tee(b, 6); w_i32_wrap_i64(b); w_call(b, rt.fn_index_key);
        w_local_tee(b, 5); w_i32_const(b, -1); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_local_set(b, 4);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 4); w_local_get(b, 1); w_i32_eq(b); w_br_if(b, 1);
                w_local_get(b, 4); w_i32_const(b, 8); w_i32_sub(b); w_i32_load(b, 0); w_call(b, rt.fn_index_key);
                w_local_get(b, 5); w_i32_le_u(b); w_br_if(b, 1);
                w_local_get(b, 4); w_local_get(b, 4); w_i32_const(b, 8); w_i32_sub(b); w_local_tee(b, 4);
                w_i64_load(b, 0); w_i64_store(b, 0); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 4); w_local_get(b, 6); w_i64_store(b, 0);
        w_end(b);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 3); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_order_keys, 5, 1, 0, b[..]);
}

// Call fn 17 with receiver 16, item 20, index 5 (typed) or 23 and object 1.
// Reductions (13) prepend accumulator 18. Return value in 15.
fn w_indexed_callback(b: u8[>..]&, rt: const RtPlan&, typed: bool, direct: bool) {
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_set(b, 14);
    w_local_get(b, 13); w_if(b, WT_VOID);
        w_local_get(b, 11); w_local_get(b, 18); w_i64_store(b, 0);
        w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 14);
    w_end(b);
    w_local_get(b, 14); w_local_get(b, 20); w_i64_store(b, 0);
    w_local_get(b, 14);
    if typed { w_local_get(b, 5); w_f64_convert_i32_u(b); } else { w_local_get(b, 23); }
    w_i64_reinterpret_f64(b); w_i64_store(b, 8);
    w_local_get(b, 14); w_local_get(b, 1); w_i64_store(b, 16);
    w_local_get(b, 14); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    if direct {
        w_local_get(b, 4); w_i64_eqz(b); w_if(b, WT_I64);
    }
    w_local_get(b, 17); w_local_get(b, 16); w_local_get(b, 11); w_local_get(b, 13); w_i32_const(b, 3); w_i32_add(b);
    w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call);
    if direct {
        w_else(b);
            w_local_get(b, 17); w_i32_wrap_i64(b); w_local_get(b, 16); w_local_get(b, 11);
            w_local_get(b, 13); w_i32_const(b, 3); w_i32_add(b); w_i64_const(b, JS_UNDEF);
            w_local_get(b, 4); w_i32_wrap_i64(b); w_call_indirect(b, rt.ty_js_fn, 0);
        w_end(b);
    }
    w_local_set(b, 15);
    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
}
