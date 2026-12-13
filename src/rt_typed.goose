// TypedArray algorithms sharing the builtin dispatcher's locals.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_buffer;

// 9 = source, 12 = element kind, 7 = requested count, 5 = start for
// subarray. Returns a checked result in 19 and its raw pointer in 10.
fn w_typed_species(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // Species lookup is observable even for empty results.
    w_i64_const(b, JS_UNDEF); w_local_set(b, 16);
    w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR); w_call(b, rt.fn_prop_get);
    w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid typed array constructor"); w_end(b);
        w_local_get(b, 15); w_i64_const(b, TAG_SYM | SYM_SPECIES); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
    w_end(b);
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
    w_bi_case(b, BI_TARR_SUBARRAY);
        w_local_get(b, 11); w_local_get(b, 9); w_i64_load(b, 40); w_i64_store(b, 0);
        w_local_get(b, 11); w_local_get(b, 9); w_i32_load(b, 36);
        w_local_get(b, 5); w_typed_size(b, 12); w_i32_mul(b); w_i32_add(b);
        w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_i64_store(b, 8);
        w_local_get(b, 9); w_i32_load(b, 24); w_i32_const(b, -1); w_i32_eq(b);
        w_bi_arg(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_and(b);
        w_if(b, WT_VOID); w_i32_const(b, 2); w_local_set(b, 14);
        w_else(b);
            w_local_get(b, 11); w_local_get(b, 7); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_i64_store(b, 16);
            w_i32_const(b, 3); w_local_set(b, 14);
        w_end(b);
    w_else(b);
        w_local_get(b, 11); w_local_get(b, 7); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_i64_store(b, 0);
        w_i32_const(b, 1); w_local_set(b, 14);
    w_end(b);
    w_local_get(b, 11); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_local_get(b, 16); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
    w_if(b, WT_I64);
        w_local_get(b, 12); w_i32_const(b, BI_TARR_CTOR_BASE - 1); w_i32_add(b);
        w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_local_get(b, 14); w_i64_const(b, JS_NULL);
        w_call(b, rt.fn_call_builtin);
    w_else(b);
        w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_local_get(b, 14); w_local_get(b, 16);
        w_call(b, rt.fn_new);
    w_end(b); w_local_set(b, 19);
    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
    buffer_brand(b, wm, rt, m, 19, 10, OK_TARR);
    w_local_get(b, 10); w_call(b, rt.fn_typed_length);
    w_local_get(b, 7); w_i32_const(b, 0); w_local_get(b, 0); w_i32_const(b, BI_TARR_SUBARRAY); w_i32_ne(b); w_select(b); w_i32_lt_s(b);
    w_local_get(b, 10); w_i32_load(b, 28); w_i32_const(b, TAK_BIG_I64); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b);
    w_local_get(b, 12); w_i32_const(b, TAK_BIG_I64); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b); w_i32_ne(b); w_i32_or(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid typed array species result"); w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_TARR_SUBARRAY); w_i32_ne(b);
    w_if(b, WT_VOID);
        w_local_get(b, 10); w_i32_load(b, 40); w_i32_load(b, 20); w_i32_const(b, OF_IMMUTABLE); w_i32_and(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Immutable typed array result"); w_end(b);
    w_end(b);
}

fn emit_typed_slice(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 0); w_i32_const(b, BI_TARR_SLICE); w_i32_eq(b);
    w_local_get(b, 0); w_i32_const(b, BI_TARR_SUBARRAY); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        buffer_brand(b, wm, rt, m, 1, 9, OK_TARR);
        w_local_get(b, 9); w_call(b, rt.fn_typed_length); w_local_tee(b, 8); w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID);
            w_bi_case(b, BI_TARR_SLICE); w_type_error(b, wm, rt, m, "Invalid typed array"); w_end(b);
            w_i32_const(b, 0); w_local_set(b, 8);
        w_end(b);
        w_local_get(b, 9); w_i32_load(b, 28); w_local_set(b, 12);
        buffer_relative_index(b, rt, 0); w_local_set(b, 5);
        buffer_relative_index(b, rt, 1); w_local_set(b, 6);
        w_local_get(b, 6); w_local_get(b, 5); w_i32_gt_s(b);
        w_if(b, WT_I32); w_local_get(b, 6); w_local_get(b, 5); w_i32_sub(b); w_else(b); w_i32_const(b, 0); w_end(b);
        w_local_set(b, 7);

        w_typed_species(b, wm, rt, m);
        w_bi_case(b, BI_TARR_SUBARRAY); w_local_get(b, 19); w_return(b); w_end(b);
        w_local_get(b, 7); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
        // Recheck the source after user code. Preserve NaN payloads for
        // equal element kinds and convert element by element otherwise.
        w_local_get(b, 9); w_call(b, rt.fn_typed_length); w_local_tee(b, 8); w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid typed array slice"); w_end(b);
        w_local_get(b, 8); w_local_get(b, 5); w_i32_le_u(b); w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
        w_local_get(b, 6); w_local_get(b, 8); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 8); w_local_get(b, 5); w_i32_sub(b); w_local_set(b, 7); w_end(b);
        w_local_get(b, 10); w_i32_load(b, 28); w_local_get(b, 12); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_i32_load(b, 32); w_local_set(b, 10);
            w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 5); w_typed_size(b, 12); w_i32_mul(b); w_i32_add(b); w_local_set(b, 9);
            w_local_get(b, 7); w_typed_size(b, 12); w_i32_mul(b); w_local_set(b, 7);
            // Species may alias the source. Slice observes earlier writes
            // when the destination begins inside the source range.
            w_local_get(b, 10); w_local_get(b, 9); w_i32_sub(b); w_local_get(b, 7); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 0); w_local_set(b, 13);
                w_loop(b, WT_VOID);
                    w_local_get(b, 10); w_local_get(b, 13); w_i32_add(b);
                    w_local_get(b, 9); w_local_get(b, 13); w_i32_add(b); w_i32_load8_u(b, 0); w_i32_store8(b, 0);
                    w_local_get(b, 13); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 13); w_local_get(b, 7); w_i32_lt_u(b); w_br_if(b, 0);
                w_end(b);
            w_else(b);
                w_local_get(b, 10); w_local_get(b, 9); w_local_get(b, 7); w_memory_copy(b);
            w_end(b);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        w_i32_const(b, 0); w_local_set(b, 13);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 13); w_local_get(b, 7); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 19); w_local_get(b, 13); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
            w_local_get(b, 1); w_local_get(b, 5); w_local_get(b, 13); w_i32_add(b); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
            w_call(b, rt.fn_prop_get);
            w_i32_const(b, 0); w_call(b, rt.fn_prop_set); w_drop(b);
            w_local_get(b, 13); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 13); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
}

// Validate once before the loop. Each read still checks the current
// bounds because a callback can resize or detach the backing buffer.
fn w_typed_validate(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    buffer_brand(b, wm, rt, m, 1, 9, OK_TARR);
    w_local_get(b, 9); w_call(b, rt.fn_typed_length); w_local_tee(b, 8); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid typed array"); w_end(b);
    w_local_get(b, 9); w_i32_load(b, 28); w_local_set(b, 12);
}

fn w_typed_read(b: u8[>..]&, rt: const RtPlan&, index: i64) {
    w_local_get(b, 1); w_local_get(b, index); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_prop_get);
}

fn w_typed_match(b: u8[>..]&, id: i64) {
    w_local_get(b, 0); w_i32_const(b, id); w_i32_eq(b);
}

fn w_typed_range(b: u8[>..]&, first: i64, last: i64) {
    w_local_get(b, 0); w_i32_const(b, first); w_i32_sub(b); w_i32_const(b, last - first); w_i32_le_u(b);
    w_if(b, WT_VOID);
}

// The callback receives (value, index, view), prefixed by the accumulator
// for reduce. Keep the captured value in 20 across callback side effects.
fn emit_typed_callbacks(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_typed_range(b, BI_TARR_MAP, BI_TARR_REDUCE_RIGHT);
    w_typed_validate(b, wm, rt, m);
    w_bi_arg(b, 0); w_local_set(b, 17);
    w_has_tag_local(b, 17, TAG_FN); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a callback"); w_end(b);
    w_bi_case(b, BI_TARR_MAP);
        w_local_get(b, 8); w_local_set(b, 7);
        w_typed_species(b, wm, rt, m);
    w_end(b);
    w_bi_case(b, BI_TARR_FILTER);
        w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 18);
    w_end(b);
    w_bi_arg(b, 1); w_local_set(b, 16);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_i32_const(b, 1); w_local_set(b, 6);
    w_typed_match(b, BI_TARR_FIND_LAST); w_typed_match(b, BI_TARR_FIND_LAST_INDEX); w_i32_or(b);
    w_typed_match(b, BI_TARR_REDUCE_RIGHT); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 8); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 5);
        w_i32_const(b, -1); w_local_set(b, 6);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_TARR_REDUCE); w_i32_ge_u(b); w_local_tee(b, 13);
    w_if(b, WT_VOID);
        w_local_get(b, 16); w_local_set(b, 18);
        w_i64_const(b, JS_UNDEF); w_local_set(b, 16);
        w_local_get(b, 3); w_i32_const(b, 2); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Reduce of empty typed array"); w_end(b);
            w_typed_read(b, rt, 5); w_local_set(b, 18);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 5);
        w_end(b);
    w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
        w_typed_read(b, rt, 5); w_local_set(b, 20);
        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_set(b, 14);
        w_local_get(b, 13); w_if(b, WT_VOID);
            w_local_get(b, 11); w_local_get(b, 18); w_i64_store(b, 0);
            w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 14);
        w_end(b);
        w_local_get(b, 14); w_local_get(b, 20); w_i64_store(b, 0);
        w_local_get(b, 14); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_i64_store(b, 8);
        w_local_get(b, 14); w_local_get(b, 1); w_i64_store(b, 16);
        w_local_get(b, 14); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 17); w_local_get(b, 16); w_local_get(b, 11); w_local_get(b, 13); w_i32_const(b, 3); w_i32_add(b);
        w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call); w_local_set(b, 15);
        w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 13);
        w_if(b, WT_VOID); w_local_get(b, 15); w_local_set(b, 18); w_end(b);
        w_bi_case(b, BI_TARR_MAP);
            w_local_get(b, 19); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
            w_local_get(b, 15); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
        w_end(b);
        w_local_get(b, 15); w_call(b, rt.fn_to_bool);
        w_if(b, WT_VOID);
            w_bi_case(b, BI_TARR_FILTER);
                w_local_get(b, 18); w_local_get(b, 20); w_call(b, rt.fn_arr_push); w_drop(b);
            w_end(b);
            w_bi_case(b, BI_TARR_SOME); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
            w_typed_match(b, BI_TARR_FIND); w_typed_match(b, BI_TARR_FIND_LAST); w_i32_or(b);
            w_if(b, WT_VOID); w_local_get(b, 20); w_return(b); w_end(b);
            w_typed_match(b, BI_TARR_FIND_INDEX); w_typed_match(b, BI_TARR_FIND_LAST_INDEX); w_i32_or(b);
            w_if(b, WT_VOID); w_local_get(b, 5); buffer_result(b, rt); w_end(b);
        w_else(b);
            w_bi_case(b, BI_TARR_EVERY); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
        w_end(b);
        w_local_get(b, 5); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 13); w_if(b, WT_VOID); w_local_get(b, 18); w_return(b); w_end(b);
    w_bi_case(b, BI_TARR_FILTER);
        w_local_get(b, 18); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 7);
        w_typed_species(b, wm, rt, m);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 7); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 19); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
            w_dense_item(b, 18, 5); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_TARR_MAP); w_local_get(b, 19); w_return(b); w_end(b);
    w_bi_case(b, BI_TARR_EVERY); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
    w_bi_case(b, BI_TARR_SOME); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    w_typed_match(b, BI_TARR_FIND_INDEX); w_typed_match(b, BI_TARR_FIND_LAST_INDEX); w_i32_or(b);
    w_if(b, WT_VOID); w_f64_const(b, -1.0); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
    w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
}

fn emit_typed_search(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_typed_range(b, BI_TARR_AT, BI_TARR_LAST_INDEX_OF);
    w_typed_validate(b, wm, rt, m);
    w_bi_arg(b, 0); w_local_set(b, 15);
    w_bi_case(b, BI_TARR_AT);
        w_local_get(b, 15); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_s(b); w_local_tee(b, 5);
        w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID); w_local_get(b, 5); w_local_get(b, 8); w_i32_add(b); w_local_set(b, 5); w_end(b);
        w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        w_typed_read(b, rt, 5); w_return(b);
    w_end(b);
    w_local_get(b, 8); w_if(b, WT_VOID);
        w_bi_arg(b, 1); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_s(b); w_local_tee(b, 5);
        w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID); w_local_get(b, 5); w_local_get(b, 8); w_i32_add(b); w_local_set(b, 5); w_end(b);
        w_bi_case(b, BI_TARR_LAST_INDEX_OF);
            w_local_get(b, 3); w_i32_const(b, 2); w_i32_lt_u(b);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_s(b); w_i32_or(b);
            w_if(b, WT_VOID); w_local_get(b, 8); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 5); w_end(b);
            w_i32_const(b, -1); w_local_set(b, 6);
        w_else(b);
            w_local_get(b, 5); w_i32_const(b, 0); w_i32_lt_s(b);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 5); w_end(b);
            w_i32_const(b, 1); w_local_set(b, 6);
        w_end(b);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_typed_read(b, rt, 5); w_local_tee(b, 20); w_local_get(b, 15); w_call(b, rt.fn_seq);
            w_if(b, WT_VOID);
                w_bi_case(b, BI_TARR_INCLUDES); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
                // Detached or shrunken views no longer have this property.
                w_local_get(b, 20); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
                w_if(b, WT_VOID); w_local_get(b, 5); buffer_result(b, rt); w_end(b);
            w_end(b);
            w_bi_case(b, BI_TARR_INCLUDES);
                w_local_get(b, 15); w_i64_const(b, CANON_NAN); w_i64_eq(b);
                w_local_get(b, 20); w_i64_const(b, CANON_NAN); w_i64_eq(b); w_i32_and(b);
                w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
            w_end(b);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
    w_bi_case(b, BI_TARR_INCLUDES); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    w_f64_const(b, -1.0); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
}

fn w_require_mutable(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 9); w_i32_load(b, 40); w_i32_load(b, 20); w_i32_const(b, OF_IMMUTABLE); w_i32_and(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Immutable typed array"); w_end(b);
}

// Move raw bytes so that noncanonical NaN encodings are preserved.
fn w_typed_address(b: u8[>..]&, index: i64) {
    w_local_get(b, 9); w_i32_load(b, 32);
    w_local_get(b, index); w_local_get(b, 13); w_i32_mul(b); w_i32_add(b);
}

fn emit_typed_reorder(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_typed_range(b, BI_TARR_COPY_WITHIN, BI_TARR_REVERSE);
    w_typed_validate(b, wm, rt, m);
    w_require_mutable(b, wm, rt, m);
    w_typed_size(b, 12); w_local_set(b, 13);
    w_bi_case(b, BI_TARR_REVERSE);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_local_get(b, 8); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 6);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_s(b); w_br_if(b, 1);
            w_typed_address(b, 5); w_local_set(b, 10);
            w_typed_address(b, 6); w_local_set(b, 11);
            w_i32_const(b, 0); w_local_set(b, 7);
            w_loop(b, WT_VOID);
                w_local_get(b, 10); w_i32_load8_u(b, 0); w_local_set(b, 14);
                w_local_get(b, 10); w_local_get(b, 11); w_i32_load8_u(b, 0); w_i32_store8(b, 0);
                w_local_get(b, 11); w_local_get(b, 14); w_i32_store8(b, 0);
                w_local_get(b, 10); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 10);
                w_local_get(b, 11); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 11);
                w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 7); w_local_get(b, 13); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
            w_local_get(b, 6); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 6); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 1); w_return(b);
    w_end(b);
    buffer_index_default(b, rt, 0, false); w_local_set(b, 5);
    buffer_index_default(b, rt, 1, false); w_local_set(b, 6);
    buffer_index_default(b, rt, 2, true); w_local_set(b, 7);
    w_local_get(b, 7); w_local_get(b, 6); w_i32_gt_u(b);
    w_local_get(b, 5); w_local_get(b, 8); w_i32_lt_u(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 9); w_call(b, rt.fn_typed_length); w_local_tee(b, 10); w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid typed array"); w_end(b);
        w_local_get(b, 10); w_local_get(b, 8); w_i32_lt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 10); w_local_set(b, 8); w_end(b);
        w_local_get(b, 7); w_local_get(b, 6); w_i32_sub(b); w_local_set(b, 7);
        for i in 2 {
            w_local_get(b, 8); w_local_get(b, 5 + i); w_i32_sub(b); w_local_tee(b, 10); w_local_get(b, 7); w_i32_lt_s(b);
            w_if(b, WT_VOID); w_local_get(b, 10); w_local_set(b, 7); w_end(b);
        }
        w_local_get(b, 7); w_i32_const(b, 0); w_i32_gt_s(b);
        w_if(b, WT_VOID);
            w_typed_address(b, 5); w_typed_address(b, 6);
            w_local_get(b, 7); w_local_get(b, 13); w_i32_mul(b); w_memory_copy(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 1); w_return(b);
    w_end(b);
}

fn w_typed_big_kind(b: u8[>..]&, kind: i64) {
    w_local_get(b, kind); w_i32_const(b, TAK_BIG_I64); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b);
}

// Coerce a value once before any subsequent index conversions or checks.
fn w_typed_convert(b: u8[>..]&, rt: const RtPlan&, arg: i64) {
    w_typed_big_kind(b, 12);
    w_if(b, WT_I64); w_bi_arg(b, arg); w_i32_const(b, 0); w_call(b, rt.fn_big_convert);
    w_else(b); w_bi_arg(b, arg); w_call(b, rt.fn_to_num); w_call(b, rt.fn_box_f64); w_end(b);
}

fn emit_typed_writes(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_TARR_FILL);
        w_typed_validate(b, wm, rt, m);
        w_require_mutable(b, wm, rt, m);
        w_typed_convert(b, rt, 0); w_local_set(b, 17);
        buffer_index_default(b, rt, 1, false); w_local_set(b, 5);
        buffer_index_default(b, rt, 2, true); w_local_set(b, 6);
        w_typed_validate(b, wm, rt, m);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 1); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
            w_local_get(b, 17); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 1); w_return(b);
    w_end(b);

    w_bi_case(b, BI_TARR_SET);
        buffer_brand(b, wm, rt, m, 1, 9, OK_TARR);
        w_require_mutable(b, wm, rt, m);
        w_bi_arg(b, 1); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_tee(b, 21); w_f64_const(b, 0.0); w_f64_lt(b);
        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_local_get(b, 21); w_i32_trunc_sat_f64_u(b); w_local_set(b, 6);
        w_typed_validate(b, wm, rt, m);
        w_bi_arg(b, 0); w_local_set(b, 16);
        w_is_objlike_local(b, 16);
        w_if(b, WT_I32);
            w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
        w_else(b); w_i32_const(b, 0); w_end(b); w_local_tee(b, 14);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_call(b, rt.fn_typed_length); w_local_tee(b, 7); w_i32_const(b, 0); w_i32_lt_s(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid source typed array"); w_end(b);
        w_else(b);
            w_arraylike_length(b, wm, rt, m, 16); w_local_set(b, 7);
        w_end(b);
        w_local_get(b, 6); w_local_get(b, 8); w_i32_gt_u(b);
        w_local_get(b, 7); w_local_get(b, 8); w_local_get(b, 6); w_i32_sub(b); w_i32_gt_u(b); w_i32_or(b);
        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_local_get(b, 14);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_i32_load(b, 28); w_local_set(b, 11);
            w_typed_big_kind(b, 11); w_typed_big_kind(b, 12); w_i32_ne(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Different typed array content types"); w_end(b);
            w_local_get(b, 11); w_local_get(b, 12); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_typed_size(b, 12); w_local_set(b, 13);
                w_typed_address(b, 6); w_local_get(b, 10); w_i32_load(b, 32);
                w_local_get(b, 7); w_local_get(b, 13); w_i32_mul(b); w_memory_copy(b);
                w_i64_const(b, JS_UNDEF); w_return(b);
            w_end(b);
            // Snapshot aliased input before conversion changes its bytes.
            w_local_get(b, 10); w_i32_load(b, 40); w_local_get(b, 9); w_i32_load(b, 40); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 7); w_call(b, rt.fn_new_arr); w_local_set(b, 18);
                w_i32_const(b, 0); w_local_set(b, 5);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 7); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 18); w_local_get(b, 16); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
                    w_call(b, rt.fn_prop_get); w_call(b, rt.fn_arr_push); w_drop(b);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 18); w_local_set(b, 16);
            w_end(b);
        w_end(b);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 7); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 1); w_local_get(b, 6); w_local_get(b, 5); w_i32_add(b); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
            w_local_get(b, 16); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
            w_call(b, rt.fn_prop_get); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
}

fn emit_typed_factories(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_typed_range(b, BI_TARR_FROM, BI_TARR_OF);
    w_has_tag_local(b, 1, TAG_FN);
    w_if(b, WT_I32); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 20); w_i32_const(b, OF_NO_CTOR); w_i32_and(b);
    w_else(b); w_i32_const(b, 1); w_end(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a constructor"); w_end(b);
    w_bi_case(b, BI_TARR_FROM);
        w_bi_arg(b, 1); w_local_tee(b, 17); w_i64_const(b, JS_UNDEF); w_i64_ne(b); w_local_tee(b, 13);
        w_if(b, WT_VOID);
            w_has_tag_local(b, 17, TAG_FN); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a mapping function"); w_end(b);
        w_end(b);
        w_bi_arg(b, 0); w_local_tee(b, 16); w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_call(b, rt.fn_prop_get); w_local_set(b, 15);
        w_has_method(b, wm, rt, m, 15);
        w_if(b, WT_VOID); w_local_get(b, 16); w_local_get(b, 15); w_call(b, rt.fn_collect_iter); w_local_set(b, 16); w_end(b);
        w_arraylike_length(b, wm, rt, m, 16); w_local_set(b, 8);
    w_else(b);
        w_local_get(b, 3); w_local_set(b, 8);
    w_end(b);
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_get(b, 8); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_i64_store(b, 0);
    w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 1); w_local_get(b, 1);
    w_call(b, rt.fn_new); w_local_set(b, 19);
    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
    buffer_brand(b, wm, rt, m, 19, 9, OK_TARR);
    w_require_mutable(b, wm, rt, m);
    w_local_get(b, 9); w_call(b, rt.fn_typed_length); w_f64_convert_i32_s(b); w_local_get(b, 8); w_f64_convert_i32_u(b); w_f64_lt(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Short typed array result"); w_end(b);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_local_set(b, 18);
        w_bi_case(b, BI_TARR_OF);
            w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0); w_local_set(b, 20);
        w_else(b);
            w_local_get(b, 16); w_local_get(b, 18); w_call(b, rt.fn_prop_get); w_local_set(b, 20);
            w_local_get(b, 13); w_if(b, WT_VOID);
                w_local_get(b, 11); w_local_get(b, 20); w_i64_store(b, 0);
                w_local_get(b, 11); w_local_get(b, 18); w_i64_store(b, 8);
                w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 17); w_bi_arg(b, 2); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_local_set(b, 20);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_end(b);
        w_end(b);
        w_local_get(b, 19); w_local_get(b, 18); w_local_get(b, 20); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 19); w_return(b);
    w_end(b);
}

// Change-by-copy uses the intrinsic constructor, ignoring @@species.
fn w_typed_new_like(b: u8[>..]&, rt: const RtPlan&) {
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_get(b, 8); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_i64_store(b, 0);
    w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 12); w_i32_const(b, BI_TARR_CTOR_BASE - 1); w_i32_add(b);
    w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_NULL);
    w_call(b, rt.fn_call_builtin); w_local_set(b, 19);
    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
}

fn emit_typed_copy(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_typed_range(b, BI_TARR_WITH, BI_TARR_TO_REVERSED);
    w_typed_validate(b, wm, rt, m);
    w_bi_case(b, BI_TARR_WITH);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_s(b); w_local_tee(b, 6);
        w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID); w_local_get(b, 6); w_local_get(b, 8); w_i32_add(b); w_local_set(b, 6); w_end(b);
        w_typed_convert(b, rt, 1); w_local_set(b, 17);
        w_valid_typed_index(b, rt, 9, 6); w_i32_eqz(b);
        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
    w_end(b);
    w_typed_new_like(b, rt);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
        w_bi_case(b, BI_TARR_WITH);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_eq(b);
            w_if(b, WT_I64); w_local_get(b, 17); w_else(b); w_typed_read(b, rt, 5); w_end(b); w_local_set(b, 20);
        w_else(b);
            w_local_get(b, 8); w_local_get(b, 5); w_i32_sub(b); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 7);
            w_typed_read(b, rt, 7); w_local_set(b, 20);
        w_end(b);
        w_local_get(b, 19); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
        w_local_get(b, 20); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 19); w_return(b);
    w_end(b);
}

// Compare two snapshotted values (16, 17). A false result keeps the
// left item first, including ties and NaN results from a user comparator.
fn w_typed_greater(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_I32);
        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_get(b, 16); w_i64_store(b, 0);
        w_local_get(b, 11); w_local_get(b, 17); w_i64_store(b, 8);
        w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 2);
        w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call);
        w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        w_call(b, rt.fn_to_num); w_f64_const(b, 0.0); w_f64_gt(b);
    w_else(b);
        w_has_tag_local(b, 16, TAG_BIG);
        w_if(b, WT_I32);
            w_big_ptr(b, 16); w_big_ptr(b, 17); w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_gt_s(b);
        w_else(b);
            // Numbers sort before NaNs. Break zero ties by sign.
            w_local_get(b, 16); w_i64_const(b, CANON_NAN); w_i64_eq(b);
            w_local_get(b, 17); w_i64_const(b, CANON_NAN); w_i64_ne(b); w_i32_and(b);
            w_local_get(b, 16); w_f64_reinterpret_i64(b); w_local_get(b, 17); w_f64_reinterpret_i64(b); w_f64_gt(b); w_i32_or(b);
            w_local_get(b, 16); w_i64_eqz(b);
            w_local_get(b, 17); w_i64_const(b, 1); w_i64_const(b, 63); w_i64_shl(b); w_i64_eq(b); w_i32_and(b); w_i32_or(b);
        w_end(b);
    w_end(b);
}

fn w_sort_addr(b: u8[>..]&, base: i64, pos: i64) {
    w_local_get(b, base); w_local_get(b, pos); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
}

// Bottom-up stable merge sort. Snapshot before invoking user code and
// write back through integer-indexed [[Set]] after all comparisons.
fn emit_typed_sort(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_typed_range(b, BI_TARR_SORT, BI_TARR_TO_SORTED);
    w_bi_arg(b, 0); w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_has_tag_local(b, 15, TAG_FN); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid comparison function"); w_end(b);
    w_typed_validate(b, wm, rt, m);
    w_bi_case(b, BI_TARR_SORT);
        w_require_mutable(b, wm, rt, m);
        w_local_get(b, 1); w_local_set(b, 19);
    w_else(b); w_typed_new_like(b, rt); w_end(b);
    for i in 2 {
        w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_call(b, rt.fn_alloc); w_local_set(b, 13 + i);
    }
    w_i32_const(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
        w_sort_addr(b, 13, 5); w_typed_read(b, rt, 5); w_i64_store(b, 0);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 1); w_local_set(b, 12);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 12); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            // Input runs [6,9) and [7,10) merge into the other buffer.
            w_local_get(b, 5); w_local_set(b, 6);
            for k in 2 {
                w_local_get(b, if k == 0 { 5 } else { 9 }); w_local_get(b, 12); w_i32_add(b); w_local_tee(b, 9 + k);
                w_local_get(b, 8); w_i32_gt_u(b);
                w_if(b, WT_VOID); w_local_get(b, 8); w_local_set(b, 9 + k); w_end(b);
            }
            w_local_get(b, 9); w_local_set(b, 7);
            w_loop(b, WT_VOID);
                w_local_get(b, 6); w_local_get(b, 9); w_i32_eq(b);
                w_if(b, WT_I32); w_i32_const(b, 1);
                w_else(b);
                    w_local_get(b, 7); w_local_get(b, 10); w_i32_eq(b);
                    w_if(b, WT_I32); w_i32_const(b, 0);
                    w_else(b);
                        w_sort_addr(b, 13, 6); w_i64_load(b, 0); w_local_set(b, 16);
                        w_sort_addr(b, 13, 7); w_i64_load(b, 0); w_local_set(b, 17);
                        w_typed_greater(b, rt);
                    w_end(b);
                w_end(b);
                w_if(b, WT_I64);
                    w_sort_addr(b, 13, 7); w_i64_load(b, 0);
                    w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
                w_else(b);
                    w_sort_addr(b, 13, 6); w_i64_load(b, 0);
                    w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6);
                w_end(b); w_local_set(b, 18);
                w_sort_addr(b, 14, 5); w_local_get(b, 18); w_i64_store(b, 0);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 5); w_local_get(b, 10); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 13); w_local_get(b, 14); w_local_set(b, 13); w_local_set(b, 14);
        w_local_get(b, 12); w_i32_const(b, 1); w_i32_shl(b); w_local_set(b, 12); w_br(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 19); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
        w_sort_addr(b, 13, 5); w_i64_load(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 19); w_return(b);
    w_end(b);
}
