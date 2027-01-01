// Shared stable sort for Array and TypedArray.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import invoke;
import rt_typed;
import rt_array;

// Whether comparators can be entered without an argument vector. Their
// environment is in 2 then, and their slot and entry kind in 3, or 0.
fn w_sort_entry(rt: const RtPlan&) -> bool { return rt.entries && rt.fn_active_function < 0; }

// Compare two snapshotted values (16, 17). A false result keeps the
// left item first, including ties and NaN results from a user comparator.
fn w_sort_greater(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // Missing elements come after undefined. Neither is compared in JS.
    w_local_get(b, 17); w_i64_const(b, JS_HOLE); w_i64_eq(b);
    w_if(b, WT_I32); w_i32_const(b, 0); w_else(b);
    w_local_get(b, 16); w_i64_const(b, JS_HOLE); w_i64_eq(b);
    w_if(b, WT_I32); w_i32_const(b, 1); w_else(b);
    w_local_get(b, 17); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_I32); w_i32_const(b, 0); w_else(b);
    w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_I32); w_i32_const(b, 1); w_else(b);
    w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_I32);
        if w_sort_entry(rt) {
            w_block(b, WT_I64);
            w_local_get(b, 3);
            w_if(b, WT_VOID);
                for arity in ENTRY_ARITIES {
                    w_local_get(b, 3); w_i32_const(b, 255); w_i32_and(b); w_i32_const(b, arity + 1); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 2); w_i64_const(b, JS_UNDEF); w_entry_args(b, arity, 2, 16);
                        w_local_get(b, 3); w_i32_const(b, 8); w_i32_shr_u(b); w_call_indirect(b, rt.ty_entries[arity], 0);
                        w_br(b, 2);
                    w_end(b);
                }
            w_end(b);
        }
        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_get(b, 16); w_i64_store(b, 0);
        w_local_get(b, 11); w_local_get(b, 17); w_i64_store(b, 8);
        w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 2);
        w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call);
        w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        if w_sort_entry(rt) { w_end(b); }
        // Most results are numbers, and values of other types are NaNs here.
        w_local_tee(b, 18); w_f64_reinterpret_i64(b); w_local_tee(b, 21); w_f64_const(b, 0.0); w_f64_gt(b);
        w_if(b, WT_I32); w_i32_const(b, 1);
        w_else(b);
            w_local_get(b, 21); w_local_get(b, 21); w_f64_eq(b);
            w_if(b, WT_I32); w_i32_const(b, 0);
            w_else(b); w_local_get(b, 18); w_call(b, rt.fn_to_num); w_f64_const(b, 0.0); w_f64_gt(b); w_end(b);
        w_end(b);
    w_else(b);
        w_array_method(b, BI_ARR_SORT); w_array_method(b, BI_ARR_TO_SORTED); w_i32_or(b);
        w_if(b, WT_I32);
            for i in 2 {
                w_has_tag_local(b, 16 + i, TAG_SYM);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot convert Symbol to string"); w_end(b);
                w_local_get(b, 16 + i); w_call(b, rt.fn_to_str); w_i32_wrap_i64(b);
            }
            w_call(b, rt.fn_str_cmp); w_i32_const(b, 0); w_i32_gt_s(b);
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
    w_end(b);
    w_end(b); w_end(b); w_end(b); w_end(b);
}

fn w_sort_addr(b: u8[>..]&, base: i64, pos: i64) {
    w_local_get(b, base); w_local_get(b, pos); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
}

// Bottom-up stable merge sort. Snapshot before invoking user code and
// write back after all comparisons, including any callback effects.
fn emit_indexed_sort(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_array_method(b, BI_ARR_SORT); w_array_method(b, BI_ARR_TO_SORTED); w_i32_or(b); w_local_tee(b, 6);
    w_array_method(b, BI_TARR_SORT); w_array_method(b, BI_TARR_TO_SORTED); w_i32_or(b); w_i32_or(b);
    w_if(b, WT_VOID);
    w_bi_arg(b, 0); w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_has_tag_local(b, 15, TAG_FN); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid comparison function"); w_end(b);
    if w_sort_entry(rt) {
        w_i32_const(b, 0); w_local_set(b, 3);
        w_block(b, WT_VOID);
            w_has_tag_local(b, 15, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load8_u(b, FN_ENTRY); w_local_tee(b, 11);
            w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, ENTRY_ARITIES); w_i32_ge_u(b); w_br_if(b, 0);
            w_entry_guard(b, rt, 2, 0);
            w_local_get(b, 2); w_i32_load(b, 24); w_i32_const(b, 8); w_i32_shl(b); w_local_get(b, 11); w_i32_or(b); w_local_set(b, 3);
            w_local_get(b, 2); w_i32_load(b, 28); w_local_set(b, 2);
        w_end(b);
    }
    w_local_get(b, 6);
    w_if(b, WT_VOID);
        w_array_receiver(b, wm, rt, m);
        w_array_size_check(b, wm, rt, m, 21);
        // In-place sorting never touches an element when length is 0 or 1.
        w_array_method(b, BI_ARR_SORT);
        w_local_get(b, 8); w_i32_const(b, 1); w_i32_le_u(b); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 1); w_return(b); w_end(b);
        w_array_method(b, BI_ARR_SORT);
        w_if(b, WT_I64); w_local_get(b, 1); w_else(b); w_local_get(b, 8); w_call(b, rt.fn_new_arr); w_end(b); w_local_set(b, 19);
    w_else(b);
        w_typed_validate(b, wm, rt, m);
        w_bi_case(b, BI_TARR_SORT);
            w_require_mutable(b, wm, rt, m);
            w_local_get(b, 1); w_local_set(b, 19);
        w_else(b); w_typed_new_like(b, rt); w_end(b);
    w_end(b);
    for i in 2 {
        w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_call(b, rt.fn_alloc); w_local_set(b, 13 + i);
    }
    w_i32_const(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
        w_sort_addr(b, 13, 5);
        w_block(b, WT_I64);
        w_block(b, WT_VOID);
            // A plain element needs no lookup.
            w_has_tag_local(b, 1, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 11); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 5); w_local_get(b, 11); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 0);
            w_local_get(b, 11); w_i32_load(b, 32); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
            w_local_tee(b, 18); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
            w_local_get(b, 18); w_br(b, 1);
        w_end(b);
        w_array_method(b, BI_ARR_SORT);
        w_if(b, WT_I32);
            w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
            w_local_get(b, 1); w_call(b, rt.fn_in); w_i64_const(b, JS_FALSE); w_i64_eq(b);
        w_else(b); w_i32_const(b, 0); w_end(b);
        w_if(b, WT_I64); w_i64_const(b, JS_HOLE); w_else(b); w_typed_read(b, rt, 5); w_end(b);
        w_end(b);
        w_i64_store(b, 0);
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
            // Runs that follow each other already, unless they are so short
            // that asking would take longer.
            w_block(b, WT_VOID);
                w_local_get(b, 12); w_i32_const(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
                w_local_get(b, 7); w_local_get(b, 10); w_i32_ge_u(b); w_br_if(b, 0);
                w_sort_addr(b, 13, 7); w_local_tee(b, 11); w_i64_load(b, 0); w_local_set(b, 17);
                w_local_get(b, 11); w_i32_const(b, 8); w_i32_sub(b); w_i64_load(b, 0); w_local_set(b, 16);
                w_sort_greater(b, wm, rt, m); w_br_if(b, 0);
                w_sort_addr(b, 14, 5); w_sort_addr(b, 13, 5);
                w_local_get(b, 10); w_local_get(b, 5); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
                w_local_get(b, 10); w_local_set(b, 5); w_br(b, 1);
            w_end(b);
            w_loop(b, WT_VOID);
                w_local_get(b, 6); w_local_get(b, 9); w_i32_eq(b);
                w_if(b, WT_I32); w_i32_const(b, 1);
                w_else(b);
                    w_local_get(b, 7); w_local_get(b, 10); w_i32_eq(b);
                    w_if(b, WT_I32); w_i32_const(b, 0);
                    w_else(b);
                        w_sort_addr(b, 13, 6); w_i64_load(b, 0); w_local_set(b, 16);
                        w_sort_addr(b, 13, 7); w_i64_load(b, 0); w_local_set(b, 17);
                        w_sort_greater(b, wm, rt, m);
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
        w_sort_addr(b, 13, 5); w_i64_load(b, 0); w_local_set(b, 20);
        w_bi_case(b, BI_ARR_TO_SORTED);
            w_local_get(b, 19); w_i32_wrap_i64(b); w_local_get(b, 5); w_local_get(b, 20); w_call(b, rt.fn_arr_set);
        w_else(b);
            w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_local_set(b, 18);
            w_local_get(b, 20); w_i64_const(b, JS_HOLE); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 19); w_local_get(b, 18); w_call(b, rt.fn_prop_del); w_i64_const(b, JS_FALSE); w_i64_eq(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot delete sorted property"); w_end(b);
            w_else(b);
                w_block(b, WT_VOID);
                    w_block(b, WT_VOID); w_dense_store(b, 19, 18, 20, 11, 6, 21); w_br(b, 1); w_end(b);
                    w_local_get(b, 19); w_local_get(b, 18); w_local_get(b, 20); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
                w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 19); w_return(b);
    w_end(b);
}
