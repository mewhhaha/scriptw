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
        w_local_get(b, 10); w_i32_load(b, 40); w_i32_load(b, 20); w_i32_const(b, OF_IMMUTABLE); w_i32_and(b); w_i32_or(b);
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
