// String and RegExp replacement. Collect RegExpExec results before
// invoking callbacks, since callbacks can change exec and lastIndex.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_bigint;
import rt_pattern;
import rt_regex;

fn repl_push(b: u8[>..]&, rt: const RtPlan&, list: i64, val: i64) {
    w_local_get(b, list); w_local_get(b, val); w_call(b, rt.fn_arr_push); w_drop(b);
}

fn repl_slot(b: u8[>..]&, list: i64, index: i64) {
    w_local_get(b, list); w_i32_wrap_i64(b); w_i32_load(b, 32);
    w_local_get(b, index); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
}

// Join a private list of primitive strings for replacement and array methods.
// Compute the upper bound in 64 bits before allocating. A short
// replacement template can repeat a long capture billions of bytes.
fn emit_join_fragments(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 1);
    w_local_get(b, 1); w_i32_const(b, 1); w_i32_eq(b);
    w_if(b, WT_VOID); repl_slot(b, 0, 9); w_i64_load(b, 0); w_return(b); w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 9); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 10); repl_slot(b, 0, 9); w_i32_load(b, 0); w_i32_load(b, 0);
        w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, 10);
        rx_step(b, 9, 1); w_br(b, 0);
    w_end(b); w_end(b);
    // String indexing uses signed 32-bit lengths. Reserve room for
    // alignment, allocator metadata and the RangeError itself.
    w_local_get(b, 10); w_i64_const(b, 2147483647); w_i64_gt_u(b);
    w_local_get(b, 10); w_global_get(b, rt.g_heap_ptr); w_i64_extend_i32_u(b); w_i64_add(b);
    w_i64_const(b, 4294901760); w_i64_gt_u(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid combined string length"); w_call(b, rt.fn_throw_err);
    w_end(b);
    w_local_get(b, 10); w_i32_wrap_i64(b); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc);
    w_local_tee(b, 6); w_local_set(b, 2);
    rx_const(b, 9, 0);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 9); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
        repl_slot(b, 0, 9); w_i32_load(b, 0); w_local_tee(b, 3); w_i32_load(b, 0); w_local_set(b, 5);
        w_concat_tail(b, rt);
        w_local_get(b, 4); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 4);
        rx_step(b, 9, 1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 6); w_local_get(b, 4); w_i32_store(b, 0);
    w_local_get(b, 6); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_join_fragments, 9, 1, 0, b[..]);
}

fn repl_byte(b: u8[>..]&, idx: i64, offset: i64) {
    w_local_get(b, 5); w_local_get(b, idx); w_i32_add(b); w_i32_load8_u(b, 8 + offset);
}

fn repl_literal(b: u8[>..]&, rt: const RtPlan&, end: i64) {
    w_local_get(b, 15); w_local_get(b, 5); w_local_get(b, 8); w_local_get(b, end);
    w_call(b, rt.fn_str_slice); w_call(b, rt.fn_arr_push); w_drop(b);
}

// GetSubstitution uses the builtin signature. 0 position, 1 template,
// 2 input units, 3 capture count, 4 [match, ...captures, pos, str, groups].
// Template syntax is ASCII so scanning the original WTF-8 bytes is safe.
fn emit_repl_template(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0); w_local_set(b, 6);
    w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_load(b, 32); w_i64_load(b, 0); w_local_set(b, 17);
    repl_slot(b, 4, 3); w_i64_load(b, 24); w_local_tee(b, 18); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID); w_to_object(b, wm, rt, m, 18, 11); w_end(b);
    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 15);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        rx_add(b, 7, 1); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 1);
        w_block(b, WT_VOID); // unrecognized substitutions remain literal
            repl_byte(b, 7, 0); w_i32_const(b, 36); w_i32_ne(b); w_br_if(b, 0);
            repl_byte(b, 7, 1); w_local_set(b, 9); rx_add(b, 7, 2); w_local_set(b, 10);
            w_block(b, WT_VOID);
                rx_eq(b, 9, 36); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "$"); w_local_set(b, 16); w_br(b, 1); w_end(b);
                rx_eq(b, 9, 38); w_if(b, WT_VOID); w_local_get(b, 17); w_local_set(b, 16); w_br(b, 1); w_end(b);
                rx_eq(b, 9, 96); w_if(b, WT_VOID);
                    w_local_get(b, 2); w_i32_const(b, 0); w_local_get(b, 0); w_call(b, rt.fn_rx_slice); w_local_set(b, 16); w_br(b, 1);
                w_end(b);
                rx_eq(b, 9, 39); w_if(b, WT_VOID);
                    w_local_get(b, 2); w_local_get(b, 0); w_string_length(b, rt, 17); w_i32_add(b);
                    w_local_get(b, 2); w_i32_load(b, 0); w_call(b, rt.fn_rx_slice); w_local_set(b, 16); w_br(b, 1);
                w_end(b);
                rx_eq(b, 9, 60); w_local_get(b, 18); w_i64_const(b, JS_UNDEF); w_i64_ne(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_local_set(b, 11);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, 10); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 4);
                        repl_byte(b, 10, 0); w_i32_const(b, 62); w_i32_eq(b); w_br_if(b, 1);
                        rx_step(b, 10, 1); w_br(b, 0);
                    w_end(b); w_end(b);
                    w_local_get(b, 18); w_local_get(b, 5); w_local_get(b, 11); w_local_get(b, 10);
                    w_call(b, rt.fn_str_slice); w_call(b, rt.fn_prop_get); w_local_set(b, 16); rx_step(b, 10, 1); w_br(b, 1);
                w_end(b);
                rx_between(b, 9, 48, 57); w_i32_eqz(b); w_br_if(b, 1);
                rx_step(b, 9, -48);
                w_local_get(b, 10); w_local_get(b, 6); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    repl_byte(b, 10, 0); w_local_set(b, 11);
                    rx_between(b, 11, 48, 57); w_if(b, WT_VOID);
                        w_local_get(b, 9); w_i32_const(b, 10); w_i32_mul(b); rx_add(b, 11, -48); w_i32_add(b);
                        w_local_tee(b, 11); w_local_get(b, 3); w_i32_le_u(b);
                        w_if(b, WT_VOID); w_local_get(b, 11); w_local_set(b, 9); rx_step(b, 10, 1); w_end(b);
                    w_end(b);
                w_end(b);
                w_local_get(b, 9); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 9); w_local_get(b, 3); w_i32_gt_u(b); w_br_if(b, 1);
                repl_slot(b, 4, 9); w_i64_load(b, 0); w_local_set(b, 16);
            w_end(b);
            repl_literal(b, rt, 7);
            w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID); w_local_get(b, 16); rx_string(b, wm, rt, m, 16); repl_push(b, rt, 15, 16); w_end(b);
            w_local_get(b, 10); w_local_tee(b, 7); w_local_set(b, 8); w_br(b, 1);
        w_end(b);
        rx_step(b, 7, 1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 8); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 1); w_return(b); w_end(b);
    repl_literal(b, rt, 6); w_local_get(b, 15); w_call(b, rt.fn_join_fragments);
    wm_set_func_body(wm, rt.fn_repl_template, 10, 4, 0, b[..]);
}

// Collect in source order. A custom exec can return the same object
// multiple times, so preserve the identity until the substitution phase.
fn repl_collect(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "flags"); w_call(b, rt.fn_prop_get); rx_string(b, wm, rt, m, 16);
    rx_contains(b, wm, rt, m, 16, "g"); w_local_tee(b, 13);
    w_if(b, WT_VOID);
        rx_contains(b, wm, rt, m, 16, "u"); rx_contains(b, wm, rt, m, 16, "v"); w_i32_or(b); w_local_set(b, 12);
        rx_set_index(b, wm, rt, m, 1, -1);
    w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 1); w_local_get(b, 15); w_call(b, rt.fn_regex_dispatch); w_local_tee(b, 18);
        w_i64_const(b, JS_NULL); w_i64_eq(b); w_br_if(b, 1);
        repl_push(b, rt, 17, 18);
        w_local_get(b, 13); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 18); w_push_static_str(b, wm, rt, m, "0"); w_call(b, rt.fn_prop_get); rx_string(b, wm, rt, m, 22);
        w_local_get(b, 22); w_i32_wrap_i64(b); w_i32_load(b, 0); w_br_if(b, 0);
        rx_last_key(b, wm, rt, m, 1); w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_num); w_local_set(b, 29);
        rx_eq(b, 5, -1); w_if(b, WT_VOID); w_string_length(b, rt, 15); w_local_set(b, 5); w_end(b);
        w_local_get(b, 29); w_local_get(b, 5); w_f64_convert_i32_u(b); w_f64_ge(b);
        w_if(b, WT_VOID);
            rx_last_key(b, wm, rt, m, 1); w_local_get(b, 29); w_f64_floor(b); w_f64_const(b, 9007199254740991.0); w_f64_min(b);
            w_f64_const(b, 1.0); w_f64_add(b); w_call(b, rt.fn_box_f64); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
        w_else(b);
            w_local_get(b, 29); w_i32_trunc_sat_f64_u(b); w_local_set(b, 6);
            rx_advance(b, rt, 15, 6, 12, 14); rx_set_index(b, wm, rt, m, 1, 6);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
}

// Copy the unmatched input range [cursor, end) and advance the output.
fn repl_copy_gap(b: u8[>..]&, end: i64) {
    w_local_get(b, 13);
    w_local_get(b, 15); w_i32_wrap_i64(b); w_local_get(b, 8); w_i32_add(b); w_i32_const(b, 8); w_i32_add(b);
    w_local_get(b, end); w_local_get(b, 8); w_i32_sub(b); w_local_tee(b, 14); w_memory_copy(b);
    w_local_get(b, 13); w_local_get(b, 14); w_i32_add(b); w_local_set(b, 13);
}

// A literal replacement needs neither UTF-16 offsets nor capture arrays.
// Delegate hooks and string conversions have already run. An ASCII match
// cannot split a scalar, and a nonempty ASCII insertion separates any
// lone surrogates. Deletion on non-ASCII input uses the full join path.
fn repl_literal(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_block(b, WT_VOID);
        rx_eq(b, 0, BI_REGEX_REPLACE); w_br_if(b, 0);
        w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_tee(b, 7); w_i32_eqz(b); w_br_if(b, 0);
        for i in 2 {
            w_local_get(b, 16 + 4*i); w_i32_wrap_i64(b); w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 0);
        }
        rx_contains(b, wm, rt, m, 20, "$"); w_br_if(b, 0);
        w_local_get(b, 20); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_tee(b, 10); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 1);
        w_end(b);

        // Count non-overlapping matches, then write one exact allocation.
        // 5 input bytes, 6 match, 7 needle bytes, 8 cursor, 9 count,
        // 10 insertion bytes, 12 output, 13 destination, 14 gap, 26 size.
        w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_set(b, 5);
        for pass in 2 {
            rx_const(b, 8, 0);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 15); w_i32_wrap_i64(b); w_local_get(b, 16); w_i32_wrap_i64(b);
                w_local_get(b, 8); w_call(b, rt.fn_str_index_of); w_local_tee(b, 6);
                w_i32_const(b, -1); w_i32_eq(b); w_br_if(b, 1);
                if pass == 0 { rx_step(b, 9, 1); }
                else {
                    repl_copy_gap(b, 6);
                    w_local_get(b, 13); w_local_get(b, 20); w_i32_wrap_i64(b); w_i32_const(b, 8); w_i32_add(b);
                    w_local_get(b, 10); w_memory_copy(b);
                    w_local_get(b, 13); w_local_get(b, 10); w_i32_add(b); w_local_set(b, 13);
                }
                w_local_get(b, 6); w_local_get(b, 7); w_i32_add(b); w_local_set(b, 8);
                rx_eq(b, 0, BI_STR_REPLACE_ALL); w_br_if(b, 0);
            w_end(b); w_end(b);
            if pass == 0 {
                w_local_get(b, 9); w_i32_eqz(b);
                w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
                w_local_get(b, 10); w_local_get(b, 7); w_i32_sub(b); w_i64_extend_i32_s(b);
                w_local_get(b, 9); w_i64_extend_i32_u(b); w_i64_mul(b);
                w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_add(b); w_local_tee(b, 26);
                w_i64_const(b, 2147483639); w_i64_gt_u(b);
                w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid string length"); w_end(b);
                w_local_get(b, 26); w_i32_wrap_i64(b); w_i32_const(b, 8); w_i32_add(b);
                w_call(b, rt.fn_alloc); w_local_tee(b, 12); w_local_get(b, 26); w_i32_wrap_i64(b); w_i32_store(b, 0);
                rx_add(b, 12, 8); w_local_set(b, 13);
            }
        }
        repl_copy_gap(b, 5);
        w_local_get(b, 12); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
    w_end(b);
}

fn repl_find(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_const(b, 0); w_call(b, rt.fn_rx_units); w_local_set(b, 12);
    rx_load(b, 12, 0, 7);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 6); w_local_get(b, 7); w_i32_add(b); w_local_get(b, 5); w_i32_gt_u(b); w_br_if(b, 1);
        w_block(b, WT_VOID);
            rx_const(b, 14, 0);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 14); w_local_get(b, 7); w_i32_ge_u(b); w_br_if(b, 1);
                rx_at(b, 10, 6); w_local_get(b, 14); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b); w_i32_load(b, 4);
                rx_at(b, 12, 14); w_i32_load(b, 4); w_i32_ne(b); w_br_if(b, 2);
                rx_step(b, 14, 1); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 17); w_local_get(b, 6); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_arr_push); w_drop(b);
            rx_eq(b, 0, BI_STR_REPLACE); w_br_if(b, 2);
            w_local_get(b, 7); w_if(b, WT_VOID);
                w_local_get(b, 6); w_local_get(b, 7); w_i32_add(b); w_local_set(b, 6); w_br(b, 2);
            w_end(b);
        w_end(b);
        rx_step(b, 6, 1); w_br(b, 0);
    w_end(b); w_end(b);
}

// Read length, match, index, captures and groups in observable order.
fn repl_captures(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_arraylike_length(b, wm, rt, m, 18); w_local_set(b, 12);
    w_local_get(b, 18); w_push_static_str(b, wm, rt, m, "0"); w_call(b, rt.fn_prop_get); rx_string(b, wm, rt, m, 22);
    repl_push(b, rt, 19, 22); w_string_length(b, rt, 22); w_local_set(b, 7);
    w_local_get(b, 18); w_push_static_str(b, wm, rt, m, "index"); w_call(b, rt.fn_prop_get);
    w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 6); w_local_get(b, 5); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_local_get(b, 5); w_local_set(b, 6); w_end(b);
    rx_const(b, 14, 1);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 14); w_local_get(b, 12); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 18); w_local_get(b, 14); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_prop_get);
        w_local_tee(b, 23); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID); w_local_get(b, 23); rx_string(b, wm, rt, m, 23); w_end(b);
        repl_push(b, rt, 19, 23); rx_step(b, 14, 1); w_br(b, 0);
    w_end(b); w_end(b);
    rx_add(b, 14, -1); w_local_set(b, 12);
    w_local_get(b, 18); w_push_static_str(b, wm, rt, m, "groups"); w_call(b, rt.fn_prop_get); w_local_set(b, 21);
}

fn repl_gap(b: u8[>..]&, rt: const RtPlan&, end: i64) {
    w_local_get(b, 24); w_local_get(b, 10); w_local_get(b, 8); w_local_get(b, end);
    w_call(b, rt.fn_rx_slice); w_call(b, rt.fn_arr_push); w_drop(b);
}

fn emit_rt_replace(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_join_fragments(wm, rt, m); emit_repl_template(wm, rt, m);
    var b: u8[>..] = [];
    // 5 length, 6 position, 7 match length, 8 source cursor, 9 result index,
    // 10 UTF-16 input, 11 sp, 12..14 scratch, 15 input, 16 search,
    // 17 results, 18 result, 19 args, 20 replacer, 21 groups, 22 match,
    // 23 capture, 24 parts, 25 substitution, 29 lastIndex.
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
    w_bi_case(b, BI_REGEX_REPLACE);
        w_is_objlike_local(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected object receiver"); w_end(b);
        w_bi_arg(b, 0); rx_string(b, wm, rt, m, 15);
    w_else(b);
        w_bi_case(b, BI_STR_REPLACE_ALL);
            rx_string_delegate(b, wm, rt, m, SYM_REPLACE, true);
        w_else(b); rx_string_delegate(b, wm, rt, m, SYM_REPLACE, false); w_end(b);
        w_local_get(b, 16); rx_string(b, wm, rt, m, 16);
    w_end(b);
    w_bi_arg(b, 1); w_local_set(b, 20); w_has_tag_local(b, 20, TAG_FN); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 20); rx_string(b, wm, rt, m, 20);
        repl_literal(b, wm, rt, m);
    w_end(b);
    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 17);
    w_bi_case(b, BI_REGEX_REPLACE);
        rx_const(b, 5, -1); repl_collect(b, wm, rt, m);
        w_local_get(b, 17); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
    w_end(b);
    w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_const(b, 0); w_call(b, rt.fn_rx_units); w_local_set(b, 10);
    rx_load(b, 10, 0, 5);
    w_is_op(b, BI_REGEX_REPLACE); w_i32_eqz(b); w_if(b, WT_VOID); repl_find(b, rt); w_end(b);
    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 24);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 9); w_local_get(b, 17); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 1);
        repl_slot(b, 17, 9); w_i64_load(b, 0); w_local_set(b, 18); rx_step(b, 9, 1);
        w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
        w_bi_case(b, BI_REGEX_REPLACE); repl_captures(b, wm, rt, m);
        w_else(b);
            w_local_get(b, 18); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_u(b); w_local_set(b, 6);
            repl_push(b, rt, 19, 16); rx_const(b, 12, 0); w_i64_const(b, JS_UNDEF); w_local_set(b, 21);
        w_end(b);
        w_local_get(b, 19); w_local_get(b, 6); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_arr_push); w_drop(b);
        repl_push(b, rt, 19, 15);
        w_has_tag_local(b, 20, TAG_FN);
        w_if(b, WT_VOID);
            w_local_get(b, 21); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID); repl_push(b, rt, 19, 21); w_end(b);
            w_local_get(b, 20); w_i64_const(b, JS_UNDEF); w_local_get(b, 19); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_spread); rx_string(b, wm, rt, m, 25);
        w_else(b);
            repl_push(b, rt, 19, 21);
            w_local_get(b, 6); w_local_get(b, 20); w_local_get(b, 10); w_local_get(b, 12); w_local_get(b, 19);
            w_call(b, rt.fn_repl_template); w_local_set(b, 25);
        w_end(b);
        w_local_get(b, 6); w_local_get(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
        repl_gap(b, rt, 6); repl_push(b, rt, 24, 25);
        w_local_get(b, 6); w_local_get(b, 7); w_i32_add(b); w_local_set(b, 8); w_br(b, 0);
    w_end(b); w_end(b);
    repl_gap(b, rt, 5); w_local_get(b, 24); w_call(b, rt.fn_join_fragments);
    wm_set_func_body(wm, rt.fn_regex_replace, 10, 14, 1, b[..]);
}
