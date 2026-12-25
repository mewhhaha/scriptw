// CanonicalizeLocaleList and Unicode locale identifiers. Only ASCII
// subtags are legal. Keep parsed tokens private to avoid user callbacks.
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_bigint;
import rt_obj;
import rt_collection;
import locale_data;

fn loc_bad(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid language tag"); w_end(b);
}

fn loc_step(b: u8[>..]&, k: i64, n: i64) {
    w_local_get(b, k); w_i32_const(b, n); w_i32_add(b); w_local_set(b, k);
}

// Expand each group once, on its first lookup. A static record holds its
// cache pointer, segment offset and compressed size. The generated header
// reserves a word followed by the uncompressed length. The
// generator guarantees non-overlapping copies, including repeated runs.
fn loc_expand(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 2); w_i32_load(b, 0); w_local_tee(b, 8); w_i32_eqz(b);
    w_if(b, WT_VOID);
        // The compressed bytes are garbage after this call.
        w_local_get(b, 2); w_local_set(b, 7);
        w_local_get(b, 2); w_i32_load(b, 8); w_call(b, rt.fn_alloc); w_local_tee(b, 6);
        w_local_get(b, 2); w_i32_load(b, 4); w_local_get(b, 2); w_i32_load(b, 8); w_memory_init(b);
        w_local_get(b, 6); w_local_set(b, 2);
        w_local_get(b, 2); w_i32_load(b, 4); w_local_tee(b, 3); w_call(b, rt.fn_alloc);
        w_local_tee(b, 8); w_local_tee(b, 4); w_local_get(b, 3); w_i32_add(b); w_local_set(b, 3);
        w_gc_kind(b, 8, GC_CACHED);
        if rt.g_gc_idx_dirty >= 0 { w_i32_const(b, 1); w_global_set(b, rt.g_gc_idx_dirty); }
        w_local_get(b, 7); w_local_get(b, 8); w_i32_store(b, 0); loc_step(b, 2, 8);
        w_loop(b, WT_VOID);
            w_local_get(b, 2); w_i32_load8_u(b, 0); w_local_set(b, 5); loc_step(b, 2, 1);
            w_local_get(b, 5); w_i32_const(b, 128); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_local_get(b, 4); w_local_get(b, 2); w_i32_load16_u(b, 0); w_i32_sub(b);
                loc_step(b, 5, -124); w_local_get(b, 5); w_memory_copy(b); loc_step(b, 2, 2);
            w_else(b);
                loc_step(b, 5, 1);
                w_local_get(b, 4); w_local_get(b, 2); w_local_get(b, 5); w_memory_copy(b);
                w_local_get(b, 2); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 2);
            w_end(b);
            w_local_get(b, 4); w_local_get(b, 5); w_i32_add(b); w_local_tee(b, 4); w_local_get(b, 3); w_i32_lt_u(b); w_br_if(b, 0);
        w_end(b);
    w_end(b);
    w_local_get(b, 8); w_local_set(b, 2);
}

// Each bucket contains length-prefixed ASCII keys and binary or UTF-8 values.
fn emit_loc_alias(wm: WasmModule&, rt: RtPlan&) {
    var b: u8[>..] = [];
    var bytes: u8[>..] = [];
    let index: i64[LOCALE_GROUPS] = [LOCALE_GROUP_0, LOCALE_GROUP_1, LOCALE_GROUP_2, LOCALE_GROUP_3, LOCALE_GROUP_4,
        LOCALE_GROUP_5, LOCALE_GROUP_6, LOCALE_GROUP_7, LOCALE_GROUP_8, LOCALE_GROUP_9, LOCALE_GROUP_10,
        LOCALE_GROUP_11, LOCALE_GROUP_12, LOCALE_GROUP_13, LOCALE_GROUP_14, LOCALE_GROUP_15, LOCALE_GROUP_16, LOCALE_GROUP_17, LOCALE_GROUP_18,
        LOCALE_GROUP_19, LOCALE_GROUP_20, LOCALE_GROUP_21, LOCALE_GROUP_22, LOCALE_GROUP_23, LOCALE_GROUP_24, LOCALE_GROUP_25, LOCALE_GROUP_26, LOCALE_GROUP_27, LOCALE_GROUP_28, LOCALE_GROUP_29, LOCALE_GROUP_30, LOCALE_GROUP_31];
    let start = rt_align8(rt.data_end);
    var records: u8[>..] = [];
    locale_data_bytes(bytes);
    // Groups are independently compressed and all record offsets are
    // group-relative. Primitive methods need language aliases (0..2),
    // collation (9), number formatting (10..18) and plural rules (26).
    for k in LOCALE_GROUPS {
        let kept = rt.intl_globals || k <= 2 || (k >= 9 && k <= 18) || k == 26;
        let end = if k + 1 < LOCALE_GROUPS { index[k + 1] } else { bytes.len };
        for v in [0, wm.passive_bytes.len, if kept { end - index[k] } else { 0 }] {
            for i in 4 { records.push(((v >> (8 * i)) & 255) as! u8); }
        }
        if kept { wm.passive_bytes.append(bytes[index[k]..end]); }
    }
    wm_add_data(wm, start, records[..]);
    rt.data_end = rt_align8(start + records.len);
    w_local_get(b, 1); w_i32_const(b, 12); w_i32_mul(b); w_i32_const(b, start); w_i32_add(b); w_local_set(b, 2);
    loc_expand(b, rt);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 4); w_i32_load(b, 0); w_local_set(b, 5);
    w_local_get(b, 2); w_local_get(b, 4); w_i32_load8_u(b, 8); w_i32_const(b, 31); w_i32_mul(b);
    w_local_get(b, 4); w_i32_load8_u(b, 9); w_i32_add(b); w_i32_const(b, 255); w_i32_and(b);
    w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b); w_local_set(b, 2);
    w_local_get(b, 2); w_i32_load(b, 4); w_local_get(b, 8); w_i32_add(b); w_local_set(b, 3);
    w_local_get(b, 2); w_i32_load(b, 0); w_local_get(b, 8); w_i32_add(b); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 2); w_i32_load8_u(b, 0); w_local_tee(b, 6); w_local_get(b, 5); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 0); w_local_set(b, 7);
            w_loop(b, WT_VOID);
                w_local_get(b, 4); w_local_get(b, 7); w_i32_add(b); w_i32_load8_u(b, 8);
                w_local_get(b, 2); w_local_get(b, 7); w_i32_add(b); w_i32_load8_u(b, 3);
                w_i32_ne(b); w_br_if(b, 1);
                loc_step(b, 7, 1); w_local_get(b, 7); w_local_get(b, 5); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b);
            w_local_get(b, 2); w_local_get(b, 6); w_i32_add(b); w_i32_const(b, 3); w_i32_add(b);
            w_local_get(b, 2); w_i32_load16_u(b, 1); w_call(b, rt.fn_str_alloc); w_return(b);
        w_end(b);
        w_local_get(b, 2); w_local_get(b, 6); w_i32_add(b); w_local_get(b, 2); w_i32_load16_u(b, 1); w_i32_add(b);
        w_i32_const(b, 3); w_i32_add(b); w_local_set(b, 2); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, 0); w_local_get(b, 1); w_i32_const(b, 3); w_i32_lt_u(b); w_select(b);
    wm_set_func_body(wm, rt.fn_loc_alias, 7, 0, 0, b[..]);
}

fn emit_loc_lists(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var join: u8[>..] = [];
    for k in 2 {
        w_local_get(join, k); w_i64_eqz(join); w_if(join, WT_VOID); w_local_get(join, 1 - k); w_return(join); w_end(join);
    }
    w_local_get(join, 0); w_push_static_str(join, wm, rt, m, "-"); w_call(join, rt.fn_str_concat);
    w_local_get(join, 1); w_call(join, rt.fn_str_concat);
    wm_set_func_body(wm, rt.fn_loc_join, 0, 0, 0, join[..]);

    // Sorted lists of attributes, variants or extension keys. Preserve
    // the first occurrence of a key and tell the caller about duplicates.
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 3);
    w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 4); w_local_get(b, 3); w_i32_add(b); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 4); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 4); w_i32_load(b, 0); w_local_get(b, 1); w_i32_wrap_i64(b); w_call(b, rt.fn_str_cmp); w_local_tee(b, 6);
        w_i32_eqz(b); w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
        w_local_get(b, 6); w_i32_const(b, 0); w_i32_gt_s(b); w_br_if(b, 1);
        loc_step(b, 4, 16); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 4); w_i32_const(b, 16); w_i32_add(b); w_local_get(b, 4); w_local_get(b, 5); w_local_get(b, 4); w_i32_sub(b); w_memory_copy(b);
    w_local_get(b, 4); w_local_get(b, 1); w_i64_store(b, 0);
    w_local_get(b, 4); w_local_get(b, 2); w_i64_store(b, 8);
    w_local_get(b, 0); w_local_get(b, 3); w_i32_const(b, 16); w_i32_add(b); w_i32_store(b, 0);
    w_i32_const(b, 1); wm_set_func_body(wm, rt.fn_loc_insert, 4, 0, 0, b[..]);

    var f: u8[>..] = [];
    w_block(f, WT_VOID); w_loop(f, WT_VOID);
        w_local_get(f, 2); w_local_get(f, 1); w_i32_load(f, 0); w_i32_ge_u(f); w_br_if(f, 1);
        w_local_get(f, 0); w_local_get(f, 1); w_local_get(f, 2); w_i32_add(f); w_i64_load(f, 16);
        w_call(f, rt.fn_loc_join); w_local_set(f, 0); loc_step(f, 2, 16); w_br(f, 0);
    w_end(f); w_end(f);
    w_local_get(f, 0); wm_set_func_body(wm, rt.fn_loc_finish, 1, 0, 0, f[..]);
}

// Each token holds a string pointer, length and a character class mask
// (1 alphabetic, 2 numeric, 3 mixed). A zero length terminates the list.
fn loc_len(b: u8[>..]&, cur: i64) { w_local_get(b, cur); w_i32_load(b, 4); }
fn loc_class(b: u8[>..]&, cur: i64, mask: i64) {
    w_local_get(b, cur); w_i32_load(b, 8); w_i32_const(b, mask); w_i32_eq(b);
}
fn loc_char(b: u8[>..]&, cur: i64, offset: i64) {
    w_local_get(b, cur); w_i32_load(b, 0); w_i32_load8_u(b, 8 + offset);
}
fn loc_value(b: u8[>..]&, cur: i64) {
    w_local_get(b, cur); w_i32_load(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
}
fn loc_take(b: u8[>..]&, cur: i64, dest: i64) {
    loc_value(b, cur); w_local_set(b, dest); loc_step(b, cur, 12);
}
fn loc_alias(b: u8[>..]&, rt: const RtPlan&, group: i64) {
    w_i32_const(b, group); w_call(b, rt.fn_loc_alias);
}
fn loc_list_alloc(b: u8[>..]&, rt: const RtPlan&, size: i64, loc: i64) {
    w_local_get(b, size); w_i32_const(b, 4); w_i32_shl(b); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc);
    w_local_tee(b, loc); w_i32_const(b, 0); w_i32_store(b, 0);
}

// A language, optional script and region, then unique variants. Lowercase
// internally, including the tlang in a transformed extension.
fn emit_loc_base(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 2);
    loc_len(b, 2); w_i32_const(b, 2); w_i32_lt_u(b);
    loc_len(b, 2); w_i32_const(b, 4); w_i32_eq(b); w_i32_or(b);
    loc_class(b, 2, 1); w_i32_eqz(b); w_i32_or(b); loc_bad(b, wm, rt, m);
    loc_take(b, 2, 8);
    loc_len(b, 2); w_i32_const(b, 4); w_i32_eq(b); loc_class(b, 2, 1); w_i32_and(b);
    w_if(b, WT_VOID); loc_take(b, 2, 9); w_end(b);
    loc_len(b, 2); w_i32_const(b, 2); w_i32_eq(b); loc_class(b, 2, 1); w_i32_and(b);
    loc_len(b, 2); w_i32_const(b, 3); w_i32_eq(b); loc_class(b, 2, 2); w_i32_and(b); w_i32_or(b);
    w_if(b, WT_VOID); loc_take(b, 2, 10); w_end(b);
    loc_list_alloc(b, rt, 1, 3);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        loc_len(b, 2); w_i32_const(b, 4); w_i32_lt_u(b); w_br_if(b, 1);
        loc_len(b, 2); w_i32_const(b, 4); w_i32_eq(b); loc_char(b, 2, 0); w_i32_const(b, 57); w_i32_gt_u(b);
        w_i32_and(b); loc_bad(b, wm, rt, m);
        w_local_get(b, 3); loc_value(b, 2); loc_value(b, 2); w_call(b, rt.fn_loc_insert); w_i32_eqz(b); loc_bad(b, wm, rt, m);
        loc_step(b, 2, 12); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 0); w_local_get(b, 2); w_i32_store(b, 0);
    // Whole-tag mappings precede replacement of the individual subtags.
    w_local_get(b, 8); w_local_get(b, 9); w_call(b, rt.fn_loc_join);
    w_local_get(b, 10); w_call(b, rt.fn_loc_join); w_local_get(b, 3); w_call(b, rt.fn_loc_finish);
    w_local_tee(b, 11); loc_alias(b, rt, 0); w_local_tee(b, 12); w_local_get(b, 11); w_i64_ne(b);
    w_if(b, WT_VOID); w_local_get(b, 12); w_return(b); w_end(b);
    // A language alias can consume a single variant even when unrelated
    // variants sort before it. Wait until duplicate validation is complete.
    w_i32_const(b, 0); w_local_set(b, 6);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 6); w_local_get(b, 3); w_i32_load(b, 0); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 3); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 4);
        w_local_get(b, 8); w_local_get(b, 4); w_i64_load(b, 16); w_call(b, rt.fn_loc_join); w_local_tee(b, 11);
        loc_alias(b, rt, 0); w_local_tee(b, 12); w_local_get(b, 11); w_i64_ne(b);
        w_local_get(b, 12); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, 3); w_i32_le_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 12); w_local_set(b, 8);
            w_local_get(b, 4); w_i64_const(b, 0); w_i64_store(b, 16);
        w_end(b);
        loc_step(b, 6, 16); w_br(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 0); w_local_set(b, 6);
    w_local_get(b, 8); loc_alias(b, rt, 0); w_local_set(b, 8);
    // Language aliases can supply a default script or region. Explicit
    // subtags win if a caller already supplied that part.
    w_local_get(b, 8); w_i32_wrap_i64(b); w_local_tee(b, 4); w_i32_load(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 6); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 4); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 45); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 6); w_call(b, rt.fn_str_alloc); w_local_set(b, 8);
            loc_step(b, 6, 1);
            w_local_get(b, 4); w_local_get(b, 6); w_i32_add(b); w_i32_const(b, 8); w_i32_add(b);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_sub(b); w_local_tee(b, 7); w_call(b, rt.fn_str_alloc); w_local_set(b, 11);
            w_local_get(b, 7); w_i32_const(b, 4); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 9); w_i64_eqz(b); w_if(b, WT_VOID); w_local_get(b, 11); w_local_set(b, 9); w_end(b);
            w_else(b); w_local_get(b, 10); w_i64_eqz(b); w_if(b, WT_VOID); w_local_get(b, 11); w_local_set(b, 10); w_end(b); w_end(b);
            w_br(b, 2);
        w_end(b);
        loc_step(b, 6, 1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 10); w_i64_eqz(b); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 10); loc_alias(b, rt, 1); w_local_set(b, 10); w_end(b);
    w_local_get(b, 9); w_push_static_str(b, wm, rt, m, "qaai"); w_call(b, rt.fn_seq);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "zinh"); w_local_set(b, 9); w_end(b);
    w_local_get(b, 8); w_local_get(b, 9); w_call(b, rt.fn_loc_join); w_local_get(b, 10); w_call(b, rt.fn_loc_join);
    w_local_get(b, 3); w_i32_load(b, 0);
    w_if(b, WT_I64);
        w_push_static_str(b, wm, rt, m, "und"); w_local_get(b, 3); w_call(b, rt.fn_loc_finish); loc_alias(b, rt, 0);
        w_i32_wrap_i64(b); w_local_tee(b, 4); w_i32_load(b, 0); w_i32_const(b, 4); w_i32_gt_u(b);
        w_if(b, WT_I64);
            w_local_get(b, 4); w_i32_const(b, 12); w_i32_add(b); w_local_get(b, 4); w_i32_load(b, 0); w_i32_const(b, 4); w_i32_sub(b);
            w_call(b, rt.fn_str_alloc);
        w_else(b); w_i64_const(b, 0); w_end(b);
    w_else(b); w_i64_const(b, 0); w_end(b);
    w_call(b, rt.fn_loc_join);
    wm_set_func_body(wm, rt.fn_loc_base, 6, 5, 0, b[..]);
}

// Split on hyphens while rejecting empty, non-ASCII and overlong subtags.
// 1 is the state pointer, 2 the token cursor, 3 the token count.
fn loc_scan(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, preserve: bool) {
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 4); w_i32_load(b, 0); w_local_set(b, 5);
    w_local_get(b, 5); w_i32_const(b, 6); w_i32_mul(b); w_i32_const(b, 32); w_i32_add(b); w_call(b, rt.fn_alloc);
    w_local_tee(b, 1); w_local_tee(b, 2); w_local_get(b, 2); w_i32_const(b, 4); w_i32_add(b); w_i32_store(b, 0);
    loc_step(b, 2, 4);
    w_local_get(b, 5); w_call(b, rt.fn_alloc); w_local_set(b, 6);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 7); w_local_get(b, 5); w_i32_eq(b);
        w_if(b, WT_I32); w_i32_const(b, 45);
        w_else(b); w_local_get(b, 4); w_local_get(b, 7); w_i32_add(b); w_i32_load8_u(b, 8); w_end(b);
        w_local_tee(b, 8); w_i32_const(b, 45); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_eqz(b); loc_bad(b, wm, rt, m);
            w_local_get(b, 2); w_local_get(b, 6); w_local_get(b, 9); w_call(b, rt.fn_str_alloc); w_i32_wrap_i64(b); w_i32_store(b, 0);
            w_local_get(b, 2); w_local_get(b, 9); w_i32_store(b, 4);
            w_local_get(b, 2); w_local_get(b, 10); w_i32_store(b, 8);
            loc_step(b, 2, 12); loc_step(b, 3, 1);
            w_i32_const(b, 0); w_local_set(b, 9); w_i32_const(b, 0); w_local_set(b, 10);
            w_local_get(b, 7); w_local_get(b, 5); w_i32_eq(b); w_br_if(b, 2);
        w_else(b);
            w_local_get(b, 8); w_i32_const(b, 48); w_i32_sub(b); w_i32_const(b, 10); w_i32_lt_u(b);
            w_if(b, WT_VOID); w_local_get(b, 10); w_i32_const(b, 2); w_i32_or(b); w_local_set(b, 10);
            w_else(b);
                w_local_get(b, 8); w_i32_const(b, 32); w_i32_or(b); w_local_tee(b, 8);
                w_i32_const(b, 97); w_i32_sub(b); w_i32_const(b, 26); w_i32_ge_u(b); loc_bad(b, wm, rt, m);
                w_local_get(b, 10); w_i32_const(b, 1); w_i32_or(b); w_local_set(b, 10);
            w_end(b);
            w_local_get(b, 9); w_i32_const(b, 8); w_i32_ge_u(b); loc_bad(b, wm, rt, m);
            w_local_get(b, 6); w_local_get(b, 9); w_i32_add(b);
            if preserve { w_local_get(b, 4); w_local_get(b, 7); w_i32_add(b); w_i32_load8_u(b, 8); }
            else { w_local_get(b, 8); }
            w_i32_store8(b, 0); loc_step(b, 9, 1);
        w_end(b);
        loc_step(b, 7, 1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 2); w_i64_const(b, 0); w_i64_store(b, 0);
    w_local_get(b, 2); w_i32_const(b, 0); w_i32_store(b, 8);
}

fn loc_parse_base(b: u8[>..]&, rt: const RtPlan&, result: i64) {
    w_local_get(b, 1); w_local_get(b, 3); w_call(b, rt.fn_loc_base); w_local_set(b, result);
    w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 2);
}

// Title-case the script and uppercase the region on the fresh base
// string. The transformed language extension stays in lowercase.
fn loc_case_base(b: u8[>..]&) {
    w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 4); w_i32_load(b, 0); w_local_set(b, 5);
    w_i32_const(b, 0); w_local_set(b, 6);
    w_i32_const(b, 0); w_local_set(b, 7);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 6); w_local_get(b, 5); w_i32_eq(b);
        w_if(b, WT_I32); w_i32_const(b, 1);
        w_else(b); w_local_get(b, 4); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 45); w_i32_eq(b); w_end(b);
        w_if(b, WT_VOID);
            w_local_get(b, 7);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_local_get(b, 7); w_i32_sub(b); w_local_set(b, 8);
                w_local_get(b, 4); w_local_get(b, 7); w_i32_add(b); w_local_tee(b, 9);
                w_i32_load8_u(b, 8); w_i32_const(b, 97); w_i32_lt_u(b); w_br_if(b, 3);
                w_local_get(b, 8); w_i32_const(b, 2); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 9); w_local_get(b, 9); w_i32_load8_u(b, 9); w_i32_const(b, 32); w_i32_sub(b); w_i32_store8(b, 9);
                w_else(b); w_local_get(b, 8); w_i32_const(b, 4); w_i32_ne(b); w_br_if(b, 4); w_end(b);
                w_local_get(b, 9); w_local_get(b, 9); w_i32_load8_u(b, 8); w_i32_const(b, 32); w_i32_sub(b); w_i32_store8(b, 8);
            w_end(b);
            w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
        w_end(b);
        loc_step(b, 6, 1); w_local_get(b, 6); w_local_get(b, 5); w_i32_le_u(b); w_br_if(b, 0);
    w_end(b); w_end(b);
}

fn loc_match(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, val: i64, key: const u8[:]) {
    w_local_get(b, val); w_push_static_str(b, wm, rt, m, key); w_call(b, rt.fn_seq);
}

fn loc_sequence(b: u8[>..]&, rt: const RtPlan&, min_len: i64, result: i64) {
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        loc_len(b, 2); w_i32_const(b, min_len); w_i32_lt_u(b); w_br_if(b, 1);
        w_local_get(b, result); loc_value(b, 2); w_call(b, rt.fn_loc_join); w_local_set(b, result);
        loc_step(b, 2, 12); w_br(b, 0);
    w_end(b); w_end(b);
}

fn loc_keyed_extension(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    loc_list_alloc(b, rt, 3, 12);
    w_local_get(b, 11);
    w_if(b, WT_VOID);
        // tlang is optional, but a transformed field cannot be empty.
        loc_len(b, 2); w_i32_const(b, 2); w_i32_ne(b); loc_class(b, 2, 1); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_store(b, 0); loc_parse_base(b, rt, 18);
            w_local_get(b, 17); w_local_get(b, 18); w_call(b, rt.fn_loc_join); w_local_set(b, 17);
        w_end(b);
    w_else(b);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            loc_len(b, 2); w_i32_const(b, 3); w_i32_lt_u(b); w_br_if(b, 1);
            w_local_get(b, 12); loc_value(b, 2); loc_value(b, 2); w_call(b, rt.fn_loc_insert); w_drop(b);
            loc_step(b, 2, 12); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 17); w_local_get(b, 12); w_call(b, rt.fn_loc_finish); w_local_set(b, 17);
        w_local_get(b, 12); w_i32_const(b, 0); w_i32_store(b, 0);
    w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        loc_len(b, 2); w_i32_const(b, 2); w_i32_lt_u(b); w_br_if(b, 1);
        loc_len(b, 2); w_i32_const(b, 2); w_i32_ne(b); loc_bad(b, wm, rt, m);
        loc_char(b, 2, 1); w_i32_const(b, 57); w_i32_le_u(b); w_local_get(b, 11); w_i32_ne(b); loc_bad(b, wm, rt, m);
        loc_char(b, 2, 0); w_i32_const(b, 57); w_i32_le_u(b); w_local_get(b, 11); w_i32_and(b); loc_bad(b, wm, rt, m);
        loc_take(b, 2, 18);
        w_local_get(b, 11); loc_len(b, 2); w_i32_const(b, 3); w_i32_lt_u(b); w_i32_and(b); loc_bad(b, wm, rt, m);
        w_i64_const(b, 0); w_local_set(b, 19); loc_sequence(b, rt, 3, 19);
        w_local_get(b, 18); w_local_get(b, 19); w_call(b, rt.fn_loc_join); loc_alias(b, rt, 2); w_local_set(b, 20);
        w_local_get(b, 11); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 20); w_local_get(b, 18); w_push_static_str(b, wm, rt, m, "true"); w_call(b, rt.fn_loc_join); w_call(b, rt.fn_seq);
            w_if(b, WT_VOID); w_local_get(b, 18); w_local_set(b, 20); w_end(b);
        w_end(b);
        w_local_get(b, 12); w_local_get(b, 18); w_local_get(b, 20); w_call(b, rt.fn_loc_insert); w_drop(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 17); w_local_get(b, 12); w_call(b, rt.fn_loc_finish); w_local_set(b, 17);
}

fn emit_loc_canon(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    loc_scan(b, wm, rt, m, false);
    loc_parse_base(b, rt, 15);
    loc_case_base(b);
    loc_list_alloc(b, rt, 3, 10);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        loc_len(b, 2); w_i32_eqz(b); w_br_if(b, 1);
        loc_len(b, 2); w_i32_const(b, 1); w_i32_ne(b); loc_bad(b, wm, rt, m);
        loc_take(b, 2, 16); w_local_get(b, 16); w_local_set(b, 17);
        loc_match(b, wm, rt, m, 16, "x");
        w_if(b, WT_VOID);
            loc_len(b, 2); w_i32_eqz(b); loc_bad(b, wm, rt, m);
            loc_sequence(b, rt, 1, 17); w_local_get(b, 17); w_local_set(b, 21); w_br(b, 2);
        w_end(b);
        loc_len(b, 2); w_i32_const(b, 2); w_i32_lt_u(b); loc_bad(b, wm, rt, m);
        loc_match(b, wm, rt, m, 16, "t"); w_local_tee(b, 11);
        loc_match(b, wm, rt, m, 16, "u"); w_i32_or(b);
        w_if(b, WT_VOID); loc_keyed_extension(b, wm, rt, m);
        w_else(b); loc_sequence(b, rt, 2, 17); w_end(b);
        w_local_get(b, 10); w_local_get(b, 16); w_local_get(b, 17); w_call(b, rt.fn_loc_insert);
        w_i32_eqz(b); loc_bad(b, wm, rt, m);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 15); w_local_get(b, 10); w_call(b, rt.fn_loc_finish); w_local_get(b, 21); w_call(b, rt.fn_loc_join);
    wm_set_func_body(wm, rt.fn_loc_canon, 14, 7, 0, b[..]);
}

fn emit_loc_list(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 6);
    loc_unwrap(b, 0);
    w_has_tag_local(b, 0, TAG_STR);
    w_if(b, WT_VOID);
        w_local_get(b, 6); w_local_get(b, 0); w_call(b, rt.fn_loc_canon); w_call(b, rt.fn_arr_push); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_NULL); w_i64_eq(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot read null locales"); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_local_get(b, 6); w_return(b); w_end(b);
    w_is_objlike_local(b, 0); w_i32_eqz(b);
    w_if(b, WT_VOID); w_builtin_one(b, rt, BI_OBJ_CTOR, 0, 5); w_local_set(b, 0); w_end(b);
    w_arraylike_length(b, wm, rt, m, 0); w_local_set(b, 1);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
        w_block(b, WT_VOID);
            w_local_get(b, 2); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_to_str); w_local_tee(b, 7);
            w_local_get(b, 0); w_call(b, rt.fn_in); w_i64_const(b, JS_FALSE); w_i64_eq(b); w_br_if(b, 0);
            w_local_get(b, 0); w_local_get(b, 7); w_call(b, rt.fn_prop_get); w_local_set(b, 7);
            loc_unwrap(b, 7);
            w_has_tag_local(b, 7, TAG_STR); w_is_objlike_local(b, 7); w_i32_or(b); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a language tag"); w_end(b);
            w_local_get(b, 7); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 7);
            w_has_tag_local(b, 7, TAG_SYM); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Unexpected symbol"); w_end(b);
            w_local_get(b, 7); w_call(b, rt.fn_to_str); w_call(b, rt.fn_loc_canon); w_local_set(b, 7);
            w_i32_const(b, 0); w_local_set(b, 3);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 6); w_local_get(b, 3); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_prop_get);
                w_local_get(b, 7); w_call(b, rt.fn_seq); w_br_if(b, 2); loc_step(b, 3, 1); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 6); w_local_get(b, 7); w_call(b, rt.fn_arr_push); w_drop(b); loc_step(b, 4, 1);
        w_end(b);
        loc_step(b, 2, 1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 6); wm_set_func_body(wm, rt.fn_loc_list, 5, 2, 0, b[..]);
}

fn emit_locales(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_loc_alias(wm, rt); emit_loc_lists(wm, rt, m);
    emit_loc_base(wm, rt, m); emit_loc_canon(wm, rt, m); emit_loc_list(wm, rt, m);
    emit_loc_lookup(wm, rt);
    emit_loc_parts(wm, rt, m); emit_loc_option(wm, rt, m);
    if rt.intl_globals {
        emit_loc_max(wm, rt, m); emit_loc_info(wm, rt, m); emit_locale(wm, rt, m);
    }
}

fn loc_field(id: i64) -> const u8[:] {
    let names: const u8[:][12] = ["baseName", "language", "script", "region", "variants", "calendar",
        "collation", "firstDayOfWeek", "hourCycle", "caseFirst", "numeric", "numberingSystem"];
    return names[id];
}
fn loc_key(id: i64) -> const u8[:] {
    let keys: const u8[:][7] = ["ca", "co", "fw", "hc", "kf", "kn", "nu"];
    return keys[id - 5];
}
fn loc_unwrap(b: u8[>..]&, val: i64) {
    w_has_tag_local(b, val, TAG_OBJ);
    w_if(b, WT_VOID);
        w_local_get(b, val); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_LOCALE); w_i32_eq(b);
        w_if(b, WT_VOID); w_local_get(b, val); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i64_load(b, 0); w_local_set(b, val); w_end(b);
    w_end(b);
}

// A locale record contains the canonical identifier, the twelve fields,
// other extensions, Unicode attributes and the original keyword sequence.
fn emit_loc_parts(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    loc_scan(b, wm, rt, m, true);
    w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 2);
    w_i32_const(b, 144); w_call(b, rt.fn_alloc); w_local_tee(b, 11); w_local_get(b, 0); w_i64_store(b, 0);
    for k in 17 { w_local_get(b, 11); w_i64_const(b, 0); w_i64_store(b, (k + 1) * 8); }
    w_local_get(b, 11); loc_value(b, 2); w_i64_store(b, 16); loc_step(b, 2, 12);
    loc_len(b, 2); w_i32_const(b, 4); w_i32_eq(b); loc_class(b, 2, 1); w_i32_and(b);
    w_if(b, WT_VOID); w_local_get(b, 11); loc_value(b, 2); w_i64_store(b, 24); loc_step(b, 2, 12); w_end(b);
    loc_len(b, 2); w_i32_const(b, 2); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b);
    w_if(b, WT_VOID); w_local_get(b, 11); loc_value(b, 2); w_i64_store(b, 32); loc_step(b, 2, 12); w_end(b);
    loc_sequence(b, rt, 4, 12); w_local_get(b, 11); w_local_get(b, 12); w_i64_store(b, 40);
    w_local_get(b, 11); w_local_get(b, 11); w_i64_load(b, 16);
    for k in 3 { w_local_get(b, 11); w_i64_load(b, 24 + k * 8); w_call(b, rt.fn_loc_join); }
    w_i64_store(b, 8);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        loc_len(b, 2); w_i32_eqz(b); w_br_if(b, 1); loc_take(b, 2, 12);
        loc_match(b, wm, rt, m, 12, "u");
        w_if(b, WT_VOID);
            loc_sequence(b, rt, 3, 13);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                loc_len(b, 2); w_i32_const(b, 2); w_i32_lt_u(b); w_br_if(b, 1);
                loc_take(b, 2, 14); w_i64_const(b, 0); w_local_set(b, 15); loc_sequence(b, rt, 3, 15);
                w_local_get(b, 16); w_local_get(b, 14); w_call(b, rt.fn_loc_join);
                w_local_get(b, 15); w_call(b, rt.fn_loc_join); w_local_set(b, 16);
                for k in 2 {
                    loc_match(b, wm, rt, m, 14, if k == 0 { "rg" } else { "sd" });
                    w_if(b, WT_VOID); w_local_get(b, 11); w_local_get(b, 15); w_i64_store(b, 128 + k * 8); w_end(b);
                }
                for k in 7 {
                    loc_match(b, wm, rt, m, 14, loc_key(k + 5));
                    w_if(b, WT_VOID);
                        w_local_get(b, 11);
                        if k == 5 {
                            w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE); w_local_get(b, 15); w_i64_eqz(b); w_select(b);
                        } else {
                            w_push_static_str(b, wm, rt, m, ""); w_local_get(b, 15); w_local_get(b, 15); w_i64_eqz(b); w_select(b);
                        }
                        w_i64_store(b, 48 + k * 8);
                    w_end(b);
                }
                w_br(b, 0);
            w_end(b); w_end(b);
        w_else(b);
            loc_match(b, wm, rt, m, 12, "x");
            w_if(b, WT_VOID); loc_sequence(b, rt, 1, 12); w_else(b); loc_sequence(b, rt, 2, 12); w_end(b);
            w_local_get(b, 17); w_local_get(b, 12); w_call(b, rt.fn_loc_join); w_local_set(b, 17);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    for k in 3 { w_local_get(b, 11); w_local_get(b, if k == 0 { 17 } else if k == 1 { 13 } else { 16 }); w_i64_store(b, 104 + k * 8); }
    w_local_get(b, 11); wm_set_func_body(wm, rt.fn_loc_parts, 11, 6, 0, b[..]);
}

fn loc_option_is(b: u8[>..]&, k: i64) {
    w_local_get(b, 12); w_i32_const(b, k); w_i32_eq(b);
}

fn emit_loc_option(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 1); w_local_set(b, 12);
    loc_option_is(b, 10); w_if(b, WT_VOID);
        w_push_static_str(b, wm, rt, m, "true"); w_push_static_str(b, wm, rt, m, "false"); w_local_get(b, 0); w_call(b, rt.fn_to_bool);
        w_select(b); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 0);
    w_has_tag_local(b, 0, TAG_SYM); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid locale option"); w_end(b);
    w_local_get(b, 0); w_call(b, rt.fn_to_str); w_local_set(b, 0);
    for k in 2 {
        loc_option_is(b, 8 + k); w_if(b, WT_VOID);
            let choices: const u8[:][7] = ["h11","h12","h23","h24","upper","lower","false"];
            for j in 7 {
                if (k == 0) == (j < 4) {
                    loc_match(b, wm, rt, m, 0, choices[j]);
                    w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
                }
            }
            big_error(b, wm, rt, m, 3, "Invalid locale option");
        w_end(b);
    }
    loc_scan(b, wm, rt, m, false);
    w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 2);
    loc_option_is(b, 7);
    w_if(b, WT_VOID);
        let days: const u8[:][7] = ["sun","mon","tue","wed","thu","fri","sat"];
        loc_len(b, 2); w_i32_const(b, 1); w_i32_eq(b); w_local_get(b, 3); w_i32_const(b, 1); w_i32_eq(b); w_i32_and(b);
        w_if(b, WT_VOID);
            for k in 8 {
                loc_char(b, 2, 0); w_i32_const(b, 48 + k); w_i32_eq(b);
                w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, days[k % 7]); w_return(b); w_end(b);
            }
        w_end(b);
    w_end(b);
    w_local_get(b, 12); w_i32_const(b, 4); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_ne(b); loc_bad(b, wm, rt, m);
        loc_option_is(b, 1); w_if(b, WT_VOID);
            loc_class(b, 2, 1); w_i32_eqz(b); loc_len(b, 2); w_i32_const(b, 2); w_i32_lt_u(b); w_i32_or(b);
            loc_len(b, 2); w_i32_const(b, 4); w_i32_eq(b); w_i32_or(b); loc_bad(b, wm, rt, m);
        w_end(b);
        loc_option_is(b, 2); w_if(b, WT_VOID);
            loc_class(b, 2, 1); w_i32_eqz(b); loc_len(b, 2); w_i32_const(b, 4); w_i32_ne(b); w_i32_or(b); loc_bad(b, wm, rt, m);
        w_end(b);
        loc_option_is(b, 3); w_if(b, WT_VOID);
            loc_class(b, 2, 1); loc_len(b, 2); w_i32_const(b, 2); w_i32_eq(b); w_i32_and(b);
            loc_class(b, 2, 2); loc_len(b, 2); w_i32_const(b, 3); w_i32_eq(b); w_i32_and(b);
            w_i32_or(b); w_i32_eqz(b); loc_bad(b, wm, rt, m);
        w_end(b);
    w_else(b);
        w_loop(b, WT_VOID);
            loc_len(b, 2); w_i32_const(b, 3); w_i32_lt_u(b); loc_bad(b, wm, rt, m);
            loc_option_is(b, 4); w_if(b, WT_VOID);
                loc_len(b, 2); w_i32_const(b, 4); w_i32_lt_u(b);
                loc_len(b, 2); w_i32_const(b, 4); w_i32_eq(b); loc_char(b, 2, 0); w_i32_const(b, 57);
                w_i32_gt_u(b); w_i32_and(b); w_i32_or(b); loc_bad(b, wm, rt, m);
            w_end(b);
            loc_step(b, 2, 12); loc_len(b, 2); w_br_if(b, 0);
        w_end(b);
    w_end(b);
    loc_option_is(b, 5); w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 2);
        w_i64_const(b, 0); w_local_set(b, 0); loc_sequence(b, rt, 3, 0);
    w_end(b);
    w_local_get(b, 0); wm_set_func_body(wm, rt.fn_loc_option, 11, 0, 0, b[..]);
}

fn emit_locale(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_const(b, BI_LOCALE_MAX); w_i32_ge_u(b);
    w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_loc_info); w_return(b); w_end(b);
    w_bi_case(b, BI_LOCALE_CTOR);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Intl.Locale requires new"); w_end(b);
        w_constructor_proto(b, wm, rt, m, 4, 15, rt.g_locale_proto); w_local_set(b, 9);
        w_bi_arg(b, 0); w_local_set(b, 15); loc_unwrap(b, 15);
        w_has_tag_local(b, 15, TAG_STR); w_is_objlike_local(b, 15); w_i32_or(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a language tag"); w_end(b);
        w_local_get(b, 15); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_SYM); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Unexpected symbol"); w_end(b);
        w_local_get(b, 15); w_call(b, rt.fn_to_str); w_local_set(b, 15);
        w_bi_arg(b, 1); w_local_tee(b, 16); w_i64_const(b, JS_NULL); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid locale options"); w_end(b);
        w_local_get(b, 15); w_call(b, rt.fn_loc_canon); w_call(b, rt.fn_loc_parts); w_local_set(b, 5);
        w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            // Options replace base subtags and take precedence over the
            // original Unicode keywords. Keep unknown keys and private use.
            for j in 11 {
                let k = j + 1;
                w_local_get(b, 16); w_push_static_str(b, wm, rt, m, loc_field(k)); w_call(b, rt.fn_prop_get);
                w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 15); w_i32_const(b, k); w_call(b, rt.fn_loc_option); w_local_set(b, 15);
                    if k < 5 {
                        w_local_get(b, 5); w_local_get(b, 15); w_i64_store(b, (k + 1) * 8);
                    } else {
                        w_local_get(b, 17); w_push_static_str(b, wm, rt, m, loc_key(k)); w_call(b, rt.fn_loc_join);
                        w_local_get(b, 15); w_call(b, rt.fn_loc_join); w_local_set(b, 17);
                    }
                w_end(b);
            }
            w_local_get(b, 5); w_i64_load(b, 16);
            for k in 3 { w_local_get(b, 5); w_i64_load(b, 24 + k * 8); w_call(b, rt.fn_loc_join); }
            w_local_set(b, 18);
            w_local_get(b, 5); w_i64_load(b, 112); w_local_get(b, 17); w_call(b, rt.fn_loc_join);
            w_local_get(b, 5); w_i64_load(b, 120); w_call(b, rt.fn_loc_join); w_local_tee(b, 17); w_i64_eqz(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 18); w_push_static_str(b, wm, rt, m, "u"); w_call(b, rt.fn_loc_join);
                w_local_get(b, 17); w_call(b, rt.fn_loc_join); w_local_set(b, 18);
            w_end(b);
            w_local_get(b, 18); w_local_get(b, 5); w_i64_load(b, 104); w_call(b, rt.fn_loc_join);
            w_call(b, rt.fn_loc_canon); w_call(b, rt.fn_loc_parts); w_local_set(b, 5);
        w_end(b);
        w_local_get(b, 9); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 9);
        w_i32_const(b, OK_LOCALE); w_i32_store(b, 0);
        w_local_get(b, 9); w_local_get(b, 5); w_i32_store(b, 24); w_local_get(b, 19); w_return(b);
    w_end(b);
    w_collection_brand(b, wm, rt, m, OK_LOCALE);
    w_local_get(b, 9); w_i32_load(b, 24);
    w_local_get(b, 0); w_i32_const(b, BI_LOCALE_STRING); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
    w_i64_load(b, 0); w_local_tee(b, 15); w_i64_eqz(b);
    w_if(b, WT_I64); w_i64_const(b, JS_FALSE); w_i64_const(b, JS_UNDEF); w_is_op(b, BI_LOCALE_BASE + 10); w_select(b);
    w_else(b); w_local_get(b, 15); w_end(b);
    wm_set_func_body(wm, rt.fn_locale, 10, 6, 0, b[..]);
}

// Likely subtags operate on the language, script and region alone. An
// explicit field wins over the corresponding default in the CLDR record.
fn loc_triple(b: u8[>..]&, rt: const RtPlan&, parts: i64, mask: i64) {
    w_local_get(b, parts); w_i64_load(b, 16);
    for j in 2 {
        if (mask & (1 << j)) != 0 {
            w_local_get(b, parts); w_i64_load(b, 24 + j * 8); w_call(b, rt.fn_loc_join);
        }
    }
}

fn emit_loc_max(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_block(b, WT_VOID);
    for j in 4 {
        let mask = 3 - j;
        if mask != 0 {
            for k in 2 {
                if (mask & (1 << k)) != 0 {
                    w_local_get(b, 0); w_i64_load(b, 24 + k * 8); w_i64_eqz(b); w_i32_eqz(b);
                }
            }
            if mask == 3 { w_i32_and(b); }
            w_if(b, WT_VOID);
        }
        loc_triple(b, rt, 0, mask); loc_alias(b, rt, 3); w_local_tee(b, 2); w_i64_eqz(b); w_i32_eqz(b);
        w_br_if(b, if mask == 0 { 0 } else { 1 });
        if mask != 0 { w_end(b); }
    }
    loc_triple(b, rt, 0, 3); w_return(b);
    w_end(b);
    w_local_get(b, 2); w_call(b, rt.fn_loc_parts); w_local_set(b, 1);
    let unknown: const u8[:][3] = ["und", "Zzzz", "ZZ"];
    for j in 3 {
        let off = 16 + 8 * j;
        w_local_get(b, 0); w_i64_load(b, off); w_local_tee(b, 2); w_i64_eqz(b);
        w_if(b, WT_I32); w_i32_const(b, 1); w_else(b); loc_match(b, wm, rt, m, 2, unknown[j]); w_end(b);
        w_if(b, WT_I64); w_local_get(b, 1); w_i64_load(b, off); w_else(b); w_local_get(b, 2); w_end(b);
        if j != 0 { w_call(b, rt.fn_loc_join); }
    }
    wm_set_func_body(wm, rt.fn_loc_max, 1, 1, 0, b[..]);
}

// Select the region used for regional preferences. The Unicode region
// override precedes the base region, subdivision and inferred region.
fn loc_preference_region(b: u8[>..]&, rt: const RtPlan&) {
    w_block(b, WT_VOID);
    for k in 2 {
        w_local_get(b, 5); w_i64_load(b, 128 + k * 8); w_local_tee(b, 16); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i32_load8_u(b, 8);
            w_i32_const(b, 57); w_i32_le_u(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 11);
            w_local_get(b, 10); w_i32_load(b, 0); w_local_get(b, 11); w_i32_gt_u(b);
            if k == 0 {
                w_local_get(b, 10); w_i32_load(b, 0); w_local_get(b, 11); w_i32_sub(b); w_i32_const(b, 4); w_i32_eq(b); w_i32_and(b);
                w_local_get(b, 10); w_local_get(b, 11); w_i32_add(b); w_i32_load(b, 8); w_i32_const(b, 0x7a7a7a7a); w_i32_eq(b); w_i32_and(b);
            }
            w_if(b, WT_VOID);
                w_i32_const(b, BI_STR_TO_UPPER); w_local_get(b, 10); w_i32_const(b, 8); w_i32_add(b);
                w_local_get(b, 11); w_call(b, rt.fn_str_alloc);
                w_local_get(b, 2); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin);
                w_local_set(b, 16); w_br(b, 2);
            w_end(b);
        w_end(b);
        w_local_get(b, 5 + k); w_i64_load(b, 32); w_local_tee(b, 16); w_i64_eqz(b); w_i32_eqz(b); w_br_if(b, 0);
    }
    w_end(b);
}

fn loc_data_field(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: const u8[:], value: i64) {
    w_local_get(b, 19); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, key);
    w_local_get(b, value); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
}

fn loc_week(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // Each region encodes the first weekday as an ASCII digit followed
    // by a bit set for each day in its weekend, starting with Monday.
    w_local_get(b, 17); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i32_load8_u(b, 8);
    w_i32_const(b, 48); w_i32_sub(b); w_local_set(b, 11);
    w_local_get(b, 5); w_i64_load(b, 64); w_local_tee(b, 16); w_i64_eqz(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        let days: const u8[:][7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
        for i in 7 {
            loc_match(b, wm, rt, m, 16, days[i]);
            w_if(b, WT_VOID); w_i32_const(b, i + 1); w_local_set(b, 11); w_end(b);
        }
    w_end(b);
    w_local_get(b, 11); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, 16);
    w_i32_const(b, 2); w_call(b, rt.fn_new_arr); w_local_set(b, 18);
    for i in 7 {
        w_local_get(b, 10); w_i32_load8_u(b, 9); w_i32_const(b, 1 << i); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 18); w_i32_const(b, i + 1); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
            w_call(b, rt.fn_arr_push); w_drop(b);
        w_end(b);
    }
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
    loc_data_field(b, wm, rt, m, "firstDay", 16); loc_data_field(b, wm, rt, m, "weekend", 18);
    w_local_get(b, 19); w_return(b);
}

fn emit_loc_info(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_collection_brand(b, wm, rt, m, OK_LOCALE);
    w_local_get(b, 9); w_i32_load(b, 24); w_local_tee(b, 5); w_call(b, rt.fn_loc_max);
    w_local_tee(b, 15); w_call(b, rt.fn_loc_parts); w_local_set(b, 6);
    w_is_op(b, BI_LOCALE_MAX); w_is_op(b, BI_LOCALE_MIN); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_case(b, BI_LOCALE_MIN);
            // Prefer a region over a script if either alone is sufficient.
            let trials: i64[3] = [0, 2, 1];
            w_block(b, WT_VOID);
            for k in 3 {
                loc_triple(b, rt, 6, trials[k]); w_local_tee(b, 16); w_call(b, rt.fn_loc_parts);
                w_call(b, rt.fn_loc_max); w_local_get(b, 15); w_call(b, rt.fn_seq);
                w_if(b, WT_VOID); w_local_get(b, 16); w_local_set(b, 15); w_br(b, 1); w_end(b);
            }
            w_end(b);
        w_end(b);
        w_local_get(b, 15); w_local_get(b, 5); w_i64_load(b, 40); w_call(b, rt.fn_loc_join); w_local_set(b, 15);
        w_local_get(b, 5); w_i64_load(b, 112); w_local_get(b, 5); w_i64_load(b, 120);
        w_call(b, rt.fn_loc_join); w_local_tee(b, 16); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "u"); w_call(b, rt.fn_loc_join);
            w_local_get(b, 16); w_call(b, rt.fn_loc_join); w_local_set(b, 15);
        w_end(b);
        w_local_get(b, 15); w_local_get(b, 5); w_i64_load(b, 104); w_call(b, rt.fn_loc_join);
        w_call(b, rt.fn_loc_canon); w_call(b, rt.fn_loc_parts); w_local_set(b, 5);
        w_global_get(b, rt.g_locale_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 9);
        w_i32_const(b, OK_LOCALE); w_i32_store(b, 0);
        w_local_get(b, 9); w_local_get(b, 5); w_i32_store(b, 24); w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_LOCALE_TEXT);
        w_local_get(b, 5); w_i64_load(b, 24); w_local_tee(b, 16); w_i64_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 6); w_i64_load(b, 24); w_local_set(b, 16); w_end(b);
        w_local_get(b, 16); w_local_tee(b, 16); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 16); loc_alias(b, rt, 7); w_local_set(b, 16); w_end(b);
        w_local_get(b, 16); w_i64_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_local_set(b, 16); w_end(b);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        loc_data_field(b, wm, rt, m, "direction", 16); w_local_get(b, 19); w_return(b);
    w_end(b);
    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
    let overrides: i64[4] = [48, 56, 72, 96];
    for k in 4 {
        w_bi_case(b, BI_LOCALE_CALENDARS + k);
            w_local_get(b, 5); w_i64_load(b, overrides[k]); w_local_tee(b, 17); w_i64_eqz(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 19); w_local_get(b, 17); w_call(b, rt.fn_arr_push); w_return(b);
            w_end(b);
        w_end(b);
    }
    w_block(b, WT_VOID);
        w_bi_case(b, BI_LOCALE_TIMEZONES);
            w_local_get(b, 5); w_i64_load(b, 32); w_local_tee(b, 16); w_i64_eqz(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
            w_local_get(b, 16); loc_alias(b, rt, 8); w_local_set(b, 17); w_br(b, 1);
        w_end(b);
        for k in 2 {
            w_bi_case(b, if k == 0 { BI_LOCALE_COLLATIONS } else { BI_LOCALE_NUMBERS });
                w_local_get(b, 5); w_i64_load(b, 8); w_i32_const(b, 9 + k); w_call(b, rt.fn_loc_lookup);
                w_local_tee(b, 17); w_i64_eqz(b); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    if k == 1 {
                        w_local_get(b, 17); loc_alias(b, rt, 31); w_local_tee(b, 18); w_i64_eqz(b);
                        w_if(b, WT_VOID); w_local_get(b, 17); loc_alias(b, rt, 10); w_local_set(b, 18); w_end(b);
                        w_local_get(b, 18); w_local_set(b, 17);
                    } else { w_local_get(b, 17); loc_alias(b, rt, 9); w_local_set(b, 17); }
                w_end(b);
                w_local_get(b, 17); w_i64_eqz(b);
                w_if(b, WT_VOID);
                    w_push_static_str(b, wm, rt, m, if k == 0 { "emoji eor" } else { "latn" }); w_local_set(b, 17);
                w_end(b);
                w_br(b, 1);
            w_end(b);
        }
        loc_preference_region(b, rt);
        w_i32_const(b, 4); w_i32_const(b, 5); w_is_op(b, BI_LOCALE_CALENDARS); w_select(b); w_local_set(b, 8);
        w_bi_case(b, BI_LOCALE_WEEK); w_i32_const(b, 6); w_local_set(b, 8); w_end(b);
        w_local_get(b, 16); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_bi_case(b, BI_LOCALE_CYCLES);
                w_local_get(b, 5); w_i64_load(b, 16); w_local_get(b, 16); w_call(b, rt.fn_loc_join);
                loc_alias(b, rt, 5); w_local_tee(b, 17); w_i64_eqz(b); w_i32_eqz(b); w_br_if(b, 2);
            w_end(b);
            w_local_get(b, 16); w_local_get(b, 8); w_call(b, rt.fn_loc_alias); w_local_set(b, 17);
        w_end(b);
        w_local_get(b, 17); w_i64_eqz(b);
        w_if(b, WT_VOID);
            w_push_static_str(b, wm, rt, m, "001"); w_local_get(b, 8); w_call(b, rt.fn_loc_alias); w_local_set(b, 17);
        w_end(b);
        w_bi_case(b, BI_LOCALE_WEEK); loc_week(b, wm, rt, m); w_end(b);
    w_end(b);
    // Materialize the selected preference list into a fresh array.
    w_local_get(b, 17); w_i64_eqz(b); w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
    w_local_get(b, 17); w_i32_wrap_i64(b); w_local_tee(b, 7); w_i32_load(b, 0);
    loc_step(b, 7, 8); w_local_get(b, 7); w_i32_add(b); w_local_set(b, 8);
    w_local_get(b, 7); w_local_set(b, 10);
    w_loop(b, WT_VOID);
        w_local_get(b, 7); w_local_get(b, 8); w_i32_eq(b);
        w_local_get(b, 7); w_i32_load8_u(b, 0); w_i32_const(b, 32); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_local_get(b, 10); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_local_get(b, 19); w_local_get(b, 10); w_local_get(b, 7); w_local_get(b, 10); w_i32_sub(b);
                w_call(b, rt.fn_str_alloc); w_call(b, rt.fn_arr_push); w_drop(b);
            w_end(b);
            w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 10);
        w_end(b);
        loc_step(b, 7, 1); w_local_get(b, 7); w_local_get(b, 8); w_i32_le_u(b); w_br_if(b, 0);
    w_end(b);
    w_local_get(b, 19);
    wm_set_func_body(wm, rt.fn_loc_info, 10, 5, 0, b[..]);
}

// LookupMatchingLocaleByPrefix on a canonical base name. A missing
// match is distinct from the service's default locale.
fn emit_loc_lookup(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_local_set(b, 3);
    w_loop(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_loc_alias); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
        w_loop(b, WT_VOID);
            w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 3); w_i32_eqz(b);
            w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
            w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 45); w_i32_ne(b); w_br_if(b, 0);
        w_end(b);
        w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 3);
        w_call(b, rt.fn_str_alloc); w_local_set(b, 0); w_br(b, 0);
    w_end(b);
    w_unreachable(b);
    wm_set_func_body(wm, rt.fn_loc_lookup, 2, 0, 0, b[..]);
}
