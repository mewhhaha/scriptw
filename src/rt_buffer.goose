// ArrayBuffer and DataView methods emitted inside the builtin dispatcher.
// Buffers store current length, data and maximum length at +24/+28/+32.
// A view stores length (-1 tracks the buffer), offset and buffer at +24/+28/+32.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_bigint;

fn buffer_range_error(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid buffer offset or length"); w_call(b, rt.fn_throw_err);
}

// ToIndex, retaining the conversion order when a setter value can throw.
// A valid index above wasm32's address space saturates and fails the bounds check.
fn buffer_index(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_tee(b, 21);
    w_f64_const(b, 0.0); w_f64_lt(b);
    w_local_get(b, 21); w_f64_const(b, 9007199254740991.0); w_f64_gt(b); w_i32_or(b);
    w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
    w_local_get(b, 21); w_i32_trunc_sat_f64_u(b);
}

fn buffer_brand(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, value: i64, ptr: i64, kind: i64) {
    w_has_tag_local(b, value, TAG_OBJ);
    w_if(b, WT_I32);
        w_local_get(b, value); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i32_load(b, 0); w_i32_const(b, kind); w_i32_ne(b);
    w_else(b); w_i32_const(b, 1); w_end(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Incompatible buffer or view"); w_end(b);
}

fn buffer_attached(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_DETACHED); w_i32_and(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Detached ArrayBuffer"); w_end(b);
}

fn buffer_result(b: u8[>..]&, rt: const RtPlan&) {
    w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_return(b);
}

fn buffer_require_unshared(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_SHARED); w_i32_and(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected ArrayBuffer"); w_end(b);
}

fn buffer_detach(b: u8[>..]&) {
    w_local_get(b, 9); w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_DETACHED); w_i32_or(b); w_i32_store(b, 20);
    w_local_get(b, 9); w_i32_const(b, 0); w_i32_store(b, 24);
    w_local_get(b, 9); w_i32_const(b, 0); w_i32_store(b, 32);
}

// GetPrototypeFromConstructor can run user code. The resulting pointer is in local 11.
fn buffer_prototype(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, fallback: i64) {
    w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, 17);
    w_is_objlike_local(b, 17); w_if(b, WT_I32); w_local_get(b, 17); w_i32_wrap_i64(b);
    w_else(b); w_global_get(b, fallback); w_end(b); w_local_set(b, 11);
}

// Interpret start and end relative to the original length (local 8).
// Conversions may execute JavaScript, including resize and detach operations.
fn buffer_relative_index(b: u8[>..]&, rt: const RtPlan&, arg: i64) {
    w_bi_arg(b, arg); w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_I32);
        if arg == 0 { w_i32_const(b, 0); } else { w_local_get(b, 8); }
    w_else(b);
        w_local_get(b, 15); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_tee(b, 21);
        w_f64_const(b, 0.0); w_f64_lt(b);
        w_if(b, WT_F64);
            w_local_get(b, 21); w_local_get(b, 8); w_f64_convert_i32_u(b); w_f64_add(b);
        w_else(b);
            w_local_get(b, 21); w_local_get(b, 8); w_f64_convert_i32_u(b); w_f64_min(b);
        w_end(b);
        w_i32_trunc_sat_f64_u(b);
    w_end(b);
}

fn emit_buffer_slice(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // Locals 6/7 = first/final, 8 = initial length, 9/10 = source/destination,
    // 12 = requested size, 13 = expected shared flag, 14 = immutable result.
    buffer_brand(b, wm, rt, m, 1, 9, OK_ABUF);
    w_local_get(b, 0); w_i32_const(b, BI_SAB_SLICE); w_i32_eq(b);
    w_if(b, WT_VOID); w_i32_const(b, OF_SHARED); w_local_set(b, 13); w_end(b);
    w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_SHARED); w_i32_and(b);
    w_local_get(b, 13); w_i32_ne(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Wrong buffer type"); w_end(b);
    buffer_attached(b, wm, rt, m);
    w_local_get(b, 9); w_i32_load(b, 24); w_local_set(b, 8);
    buffer_relative_index(b, rt, 0); w_local_set(b, 6);
    buffer_relative_index(b, rt, 1); w_local_set(b, 7);
    w_local_get(b, 7); w_local_get(b, 6); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_local_get(b, 7); w_local_get(b, 6); w_i32_sub(b); w_local_set(b, 12); w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_ABUF_SLICE_IMMUTABLE); w_i32_eq(b); w_local_set(b, 14);
    w_i64_const(b, JS_UNDEF); w_local_set(b, 16);
    w_local_get(b, 14);
    w_if(b, WT_VOID);
        buffer_attached(b, wm, rt, m);
        w_local_get(b, 6); w_local_get(b, 12); w_i32_add(b); w_local_get(b, 9); w_i32_load(b, 24); w_i32_gt_u(b);
        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_i32_const(b, OF_IMMUTABLE); w_local_set(b, 13);
    w_else(b);
        // SpeciesConstructor is observable even when the slice is empty.
        w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR); w_call(b, rt.fn_prop_get);
        w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_is_objlike_local(b, 15); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid buffer constructor"); w_end(b);
            w_local_get(b, 15); w_i64_const(b, TAG_SYM | SYM_SPECIES); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
        w_end(b);
    w_end(b);
    w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_local_get(b, 16); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_sab_proto); w_global_get(b, rt.g_abuf_proto);
        w_local_get(b, 13); w_i32_const(b, OF_SHARED); w_i32_and(b); w_select(b);
        w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
        w_local_get(b, 10); w_i32_const(b, OK_ABUF); w_i32_store(b, 0);
        w_local_get(b, 10); w_local_get(b, 13); w_i32_store(b, 20);
        w_local_get(b, 10); w_local_get(b, 12); w_i32_store(b, 24);
        w_local_get(b, 10); w_local_get(b, 12); w_call(b, rt.fn_alloc); w_i32_store(b, 28);
        w_local_get(b, 10); w_local_get(b, 12); w_i32_store(b, 32);
    w_else(b);
        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
        w_local_get(b, 12); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_i64_store(b, 0);
        w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 1); w_local_get(b, 16);
        w_call(b, rt.fn_new); w_local_set(b, 19);
        w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        buffer_brand(b, wm, rt, m, 19, 10, OK_ABUF);
        w_local_get(b, 10); w_i32_load(b, 20); w_i32_const(b, OF_SHARED | OF_DETACHED | OF_IMMUTABLE); w_i32_and(b);
        w_local_get(b, 13); w_i32_ne(b);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_eq(b); w_i32_or(b);
        w_local_get(b, 10); w_i32_load(b, 24); w_local_get(b, 12); w_i32_lt_u(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid buffer species result"); w_end(b);
    w_end(b);
    // A species constructor can shrink the source. Never copy past its new end.
    buffer_attached(b, wm, rt, m);
    w_local_get(b, 9); w_i32_load(b, 24); w_local_tee(b, 8); w_local_get(b, 6); w_i32_gt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 10); w_i32_load(b, 28);
        w_local_get(b, 9); w_i32_load(b, 28); w_local_get(b, 6); w_i32_add(b);
        w_local_get(b, 8); w_local_get(b, 6); w_i32_sub(b); w_local_tee(b, 7);
        w_local_get(b, 12); w_local_get(b, 7); w_local_get(b, 12); w_i32_lt_u(b); w_select(b); w_memory_copy(b);
    w_end(b);
    w_local_get(b, 19); w_return(b);
}

fn emit_buffer_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 0); w_i32_const(b, BI_ABUF_CTOR); w_i32_eq(b);
    w_local_get(b, 0); w_i32_const(b, BI_SAB_CTOR); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "ArrayBuffer requires new"); w_end(b);
        w_bi_arg(b, 0); buffer_index(b, wm, rt, m); w_local_tee(b, 8); w_local_set(b, 12);
        w_bi_arg(b, 1); w_local_set(b, 15);
        w_is_objlike_local(b, 15);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "maxByteLength"); w_call(b, rt.fn_prop_get);
            w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_local_get(b, 16); buffer_index(b, wm, rt, m); w_local_set(b, 12);
                w_i32_const(b, OF_RESIZABLE); w_local_set(b, 13);
            w_end(b);
        w_end(b);
        // Keep the address stable for typed arrays sharing the same backing store.
        w_local_get(b, 12); w_local_get(b, 8); w_i32_lt_u(b);

        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_SAB_CTOR); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 13); w_i32_const(b, OF_SHARED); w_i32_or(b); w_local_set(b, 13);
            buffer_prototype(b, wm, rt, m, rt.g_sab_proto);
        w_else(b); buffer_prototype(b, wm, rt, m, rt.g_abuf_proto); w_end(b);
        w_local_get(b, 12); w_i32_const(b, 268435456); w_i32_gt_u(b);
        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_local_get(b, 11); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
        w_local_get(b, 9); w_i32_const(b, OK_ABUF); w_i32_store(b, 0);
        w_local_get(b, 9); w_local_get(b, 13); w_i32_store(b, 20);
        w_local_get(b, 9); w_local_get(b, 8); w_i32_store(b, 24);
        w_local_get(b, 9); w_local_get(b, 12); w_call(b, rt.fn_alloc); w_i32_store(b, 28);
        w_local_get(b, 9); w_local_get(b, 12); w_i32_store(b, 32);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_ABUF_SLICE); w_i32_sub(b); w_i32_const(b, 2); w_i32_le_u(b);
    w_if(b, WT_VOID); emit_buffer_slice(b, wm, rt, m); w_end(b);
    w_bi_case(b, BI_ABUF_IS_VIEW);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_OBJ);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_tee(b, 9);
            w_i32_const(b, OK_TARR); w_i32_eq(b);
            w_local_get(b, 9); w_i32_const(b, OK_DVIEW); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
        w_end(b);
        w_i64_const(b, JS_FALSE); w_return(b);
    w_end(b);
    if rt.g_realm >= 0 {
        w_bi_case(b, BI_DETACH_BUFFER);
            w_bi_arg(b, 0); w_local_set(b, 15);
            buffer_brand(b, wm, rt, m, 15, 9, OK_ABUF);
            buffer_require_unshared(b, wm, rt, m);
            buffer_detach(b);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
    }
    w_local_get(b, 0); w_i32_const(b, BI_ABUF_IMMUTABLE); w_i32_sub(b); w_i32_const(b, 3); w_i32_le_u(b);
    w_if(b, WT_VOID);
        buffer_brand(b, wm, rt, m, 1, 9, OK_ABUF);
        buffer_require_unshared(b, wm, rt, m);
        w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_IMMUTABLE); w_i32_and(b); w_local_set(b, 14);
        w_bi_case(b, BI_ABUF_IMMUTABLE);
            w_local_get(b, 14); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
        w_end(b);
        w_bi_arg(b, 0); w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_I32); w_local_get(b, 9); w_i32_load(b, 24);
        w_else(b); w_local_get(b, 15); buffer_index(b, wm, rt, m); w_end(b);
        w_local_tee(b, 8); w_local_set(b, 12);
        buffer_attached(b, wm, rt, m);
        w_local_get(b, 14); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Immutable ArrayBuffer"); w_end(b);
        w_bi_case(b, BI_ABUF_TRANSFER);
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_RESIZABLE); w_i32_and(b); w_local_tee(b, 13);
            w_if(b, WT_VOID); w_local_get(b, 9); w_i32_load(b, 32); w_local_set(b, 12); w_end(b);
        w_end(b);
        w_bi_case(b, BI_ABUF_TO_IMMUTABLE); w_i32_const(b, OF_IMMUTABLE); w_local_set(b, 13); w_end(b);
        w_local_get(b, 8); w_local_get(b, 12); w_i32_gt_u(b);
        w_local_get(b, 12); w_i32_const(b, 268435456); w_i32_gt_u(b); w_i32_or(b);
        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_global_get(b, rt.g_abuf_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
        w_local_get(b, 10); w_i32_const(b, OK_ABUF); w_i32_store(b, 0);
        w_local_get(b, 10); w_local_get(b, 13); w_i32_store(b, 20);
        w_local_get(b, 10); w_local_get(b, 8); w_i32_store(b, 24);
        w_local_get(b, 10); w_local_get(b, 12); w_call(b, rt.fn_alloc); w_i32_store(b, 28);
        w_local_get(b, 10); w_local_get(b, 12); w_i32_store(b, 32);
        w_local_get(b, 10); w_i32_load(b, 28); w_local_get(b, 9); w_i32_load(b, 28);
        w_local_get(b, 8); w_local_get(b, 9); w_i32_load(b, 24); w_local_tee(b, 6);
        w_local_get(b, 8); w_local_get(b, 6); w_i32_lt_u(b); w_select(b); w_memory_copy(b);
        buffer_detach(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_SAB_LENGTH); w_i32_sub(b); w_i32_const(b, 3); w_i32_le_u(b);
    w_if(b, WT_VOID);
        buffer_brand(b, wm, rt, m, 1, 9, OK_ABUF);
        w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_SHARED); w_i32_and(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected SharedArrayBuffer"); w_end(b);
        w_bi_case(b, BI_SAB_LENGTH); w_local_get(b, 9); w_i32_load(b, 24); buffer_result(b, rt); w_end(b);
        w_bi_case(b, BI_SAB_MAX); w_local_get(b, 9); w_i32_load(b, 32); buffer_result(b, rt); w_end(b);
        w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_RESIZABLE); w_i32_and(b); w_local_set(b, 12);
        w_bi_case(b, BI_SAB_GROWABLE);
            w_local_get(b, 12); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
        w_end(b);
        w_local_get(b, 12); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "SharedArrayBuffer has fixed length"); w_end(b);
        w_bi_arg(b, 0); buffer_index(b, wm, rt, m); w_local_tee(b, 8); w_local_get(b, 9); w_i32_load(b, 24); w_i32_lt_u(b);
        w_local_get(b, 8); w_local_get(b, 9); w_i32_load(b, 32); w_i32_gt_u(b); w_i32_or(b);
        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_local_get(b, 9); w_local_get(b, 8); w_i32_store(b, 24);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_ABUF_LENGTH); w_i32_sub(b); w_i32_const(b, 4); w_i32_le_u(b);
    w_if(b, WT_VOID);
        buffer_brand(b, wm, rt, m, 1, 9, OK_ABUF);
        buffer_require_unshared(b, wm, rt, m);
        w_bi_case(b, BI_ABUF_LENGTH); w_local_get(b, 9); w_i32_load(b, 24); buffer_result(b, rt); w_end(b);
        w_bi_case(b, BI_ABUF_MAX); w_local_get(b, 9); w_i32_load(b, 32); buffer_result(b, rt); w_end(b);
        w_bi_case(b, BI_ABUF_DETACHED);
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_DETACHED); w_i32_and(b);
            w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
        w_end(b);
        w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_RESIZABLE); w_i32_and(b); w_local_set(b, 12);
        w_bi_case(b, BI_ABUF_RESIZABLE);
            w_local_get(b, 12); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
        w_end(b);
        w_local_get(b, 12); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "ArrayBuffer has fixed length"); w_end(b);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_set(b, 21);
        buffer_attached(b, wm, rt, m);
        w_local_get(b, 21); w_f64_const(b, 0.0); w_f64_lt(b);
        w_local_get(b, 21); w_local_get(b, 9); w_i32_load(b, 32); w_f64_convert_i32_u(b); w_f64_gt(b); w_i32_or(b);
        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_local_get(b, 21); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 8); w_local_get(b, 9); w_i32_load(b, 24); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 28); w_local_get(b, 8); w_i32_add(b); w_i32_const(b, 0);
            w_local_get(b, 9); w_i32_load(b, 24); w_local_get(b, 8); w_i32_sub(b); w_memory_fill(b);
        w_end(b);
        w_local_get(b, 9); w_local_get(b, 8); w_i32_store(b, 24);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);

    w_bi_case(b, BI_DV_CTOR);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "DataView requires new"); w_end(b);
        w_bi_arg(b, 0); w_local_set(b, 15); buffer_brand(b, wm, rt, m, 15, 9, OK_ABUF);
        w_bi_arg(b, 1); buffer_index(b, wm, rt, m); w_local_set(b, 7);
        buffer_attached(b, wm, rt, m);
        w_local_get(b, 7); w_local_get(b, 9); w_i32_load(b, 24); w_i32_gt_u(b);
        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_bi_arg(b, 2); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 16); buffer_index(b, wm, rt, m); w_local_set(b, 8);
            buffer_attached(b, wm, rt, m);
            w_local_get(b, 7); w_i64_extend_i32_u(b); w_local_get(b, 8); w_i64_extend_i32_u(b); w_i64_add(b);
            w_local_get(b, 9); w_i32_load(b, 24); w_i64_extend_i32_u(b); w_i64_gt_u(b);
            w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_else(b); w_i32_const(b, -1); w_local_set(b, 8); w_end(b);
        buffer_prototype(b, wm, rt, m, rt.g_dv_proto);
        buffer_attached(b, wm, rt, m);
        w_local_get(b, 7); w_local_get(b, 9); w_i32_load(b, 24); w_i32_gt_u(b);
        w_local_get(b, 8); w_i32_const(b, -1); w_i32_ne(b);
        w_local_get(b, 8); w_local_get(b, 9); w_i32_load(b, 24); w_local_get(b, 7); w_i32_sub(b); w_i32_gt_u(b);
        w_i32_and(b); w_i32_or(b);
        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_local_get(b, 11); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
        w_local_get(b, 10); w_i32_const(b, OK_DVIEW); w_i32_store(b, 0);
        w_local_get(b, 10); w_local_get(b, 8); w_i32_store(b, 24);
        w_local_get(b, 10); w_local_get(b, 7); w_i32_store(b, 28);
        w_local_get(b, 10); w_local_get(b, 15); w_i64_store(b, 32);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_DV_BUFFER); w_i32_sub(b); w_i32_const(b, BI_DV_SET + 10 - BI_DV_BUFFER); w_i32_le_u(b);
    w_if(b, WT_VOID);
        buffer_brand(b, wm, rt, m, 1, 10, OK_DVIEW);
        w_bi_case(b, BI_DV_BUFFER); w_local_get(b, 10); w_i64_load(b, 32); w_return(b); w_end(b);
        w_local_get(b, 10); w_i64_load(b, 32); w_i32_wrap_i64(b); w_local_set(b, 9);
        w_local_get(b, 0); w_i32_const(b, BI_DV_SET); w_i32_ge_u(b); w_local_set(b, 14);
        w_local_get(b, 14);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_IMMUTABLE); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Immutable ArrayBuffer"); w_end(b);
        w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_DV_GET); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_const(b, BI_DV_SET); w_i32_const(b, BI_DV_GET); w_local_get(b, 14); w_select(b);
            w_i32_sub(b); w_local_set(b, 12);
            w_bi_arg(b, 0); buffer_index(b, wm, rt, m); w_local_set(b, 6);
            w_local_get(b, 14);
            w_if(b, WT_VOID);
                w_local_get(b, 12); w_i32_const(b, 9); w_i32_ge_u(b);
                w_if(b, WT_VOID); w_bi_arg(b, 1); w_i32_const(b, 0); w_call(b, rt.fn_big_convert); w_i32_wrap_i64(b); w_local_set(b, 13);
                w_else(b); w_bi_arg(b, 1); w_call(b, rt.fn_to_num); w_local_set(b, 21); w_end(b);
                w_bi_arg(b, 2); w_call(b, rt.fn_to_bool); w_local_set(b, 5);
            w_else(b); w_bi_arg(b, 1); w_call(b, rt.fn_to_bool); w_local_set(b, 5); w_end(b);
        w_end(b);
        // Read current capacity only after all observable conversions.
        buffer_attached(b, wm, rt, m);
        w_local_get(b, 10); w_i32_load(b, 28); w_local_tee(b, 7); w_local_get(b, 9); w_i32_load(b, 24); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "View outside buffer"); w_end(b);
        w_local_get(b, 9); w_i32_load(b, 24); w_local_get(b, 7); w_i32_sub(b); w_local_set(b, 8);
        w_local_get(b, 10); w_i32_load(b, 24); w_i32_const(b, -1); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_i32_load(b, 24); w_local_get(b, 8); w_i32_gt_u(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "View outside buffer"); w_end(b);
            w_local_get(b, 10); w_i32_load(b, 24); w_local_set(b, 8);
        w_end(b);
        w_bi_case(b, BI_DV_OFFSET); w_local_get(b, 7); buffer_result(b, rt); w_end(b);
        w_bi_case(b, BI_DV_LENGTH); w_local_get(b, 8); buffer_result(b, rt); w_end(b);
        var widths: i64[11] = [1, 1, 2, 2, 4, 4, 2, 4, 8, 8, 8];
        for i in 11 {
            w_local_get(b, 12); w_i32_const(b, i); w_i32_eq(b);
            w_if(b, WT_VOID); w_i32_const(b, widths[i]); w_local_set(b, 10); w_end(b);
        }
        w_local_get(b, 6); w_local_get(b, 8); w_i32_gt_u(b);
        w_local_get(b, 8); w_local_get(b, 6); w_i32_sub(b); w_local_get(b, 10); w_i32_lt_u(b); w_i32_or(b);
        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_local_get(b, 9); w_i32_load(b, 28); w_local_get(b, 7); w_i32_add(b); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 9);
        emit_view_access(b, rt);
    w_end(b);
}

// Round directly from binary64 to binary16. Scaling by a power of two keeps
// halfway cases exact and avoids double rounding through binary32.
fn w_pack_half(b: u8[>..]&) {
    w_local_get(b, 21); w_f64_abs(b); w_local_tee(b, 22); w_local_get(b, 22); w_f64_ne(b);
    w_if(b, WT_I32); w_i32_const(b, 0x7e00);
    w_else(b);
        w_local_get(b, 22); w_f64_const(b, 65520.0); w_f64_ge(b);
        w_if(b, WT_I32); w_i32_const(b, 0x7c00);
        w_else(b);
            w_local_get(b, 22); w_i64_reinterpret_f64(b); w_i64_const(b, 52); w_i64_shr_u(b); w_i32_wrap_i64(b); w_local_tee(b, 7);
            w_i32_const(b, 1009); w_i32_lt_u(b);
            w_if(b, WT_I32);
                w_local_get(b, 22); w_f64_const(b, 16777216.0); w_f64_mul(b); w_f64_nearest(b); w_i32_trunc_sat_f64_u(b);
            w_else(b);
                w_local_get(b, 22); w_i32_const(b, 2056); w_local_get(b, 7); w_i32_sub(b);
                w_i64_extend_i32_u(b); w_i64_const(b, 52); w_i64_shl(b); w_f64_reinterpret_i64(b);
                w_f64_mul(b); w_f64_nearest(b); w_i32_trunc_sat_f64_u(b);
                w_local_get(b, 7); w_i32_const(b, 1009); w_i32_sub(b); w_i32_const(b, 10); w_i32_shl(b); w_i32_add(b);
            w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 21); w_i64_reinterpret_f64(b); w_i64_const(b, 48); w_i64_shr_u(b); w_i32_wrap_i64(b);
    w_i32_const(b, 32768); w_i32_and(b); w_i32_or(b);
}

fn w_unpack_half(b: u8[>..]&) {
    w_i32_load16_u(b, 0); w_local_tee(b, 7); w_i32_const(b, 10); w_i32_shr_u(b);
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

// All conversions that can invoke JS have completed. Copy the checked region
// to/from little-endian scratch space, reversing bytes for big-endian accesses.
fn emit_view_access(b: u8[>..]&, rt: const RtPlan&) {
    // 5 little endian, 9 address, 10 width, 12 kind, 13 bigint, 14 store
    w_local_get(b, 14);
    w_if(b, WT_VOID);
        w_local_get(b, 12); w_i32_const(b, 6); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_i32_const(b, MEM_TMP_BUF);
            w_local_get(b, 21); w_f64_abs(b); w_f64_const(b, 1.0 / 0.0); w_f64_lt(b);
            w_if(b, WT_I32);
                w_local_get(b, 21); w_f64_const(b, 4294967296.0); w_call(b, rt.fn_fmod_f64); w_f64_to_i32_es(b);
            w_else(b); w_i32_const(b, 0); w_end(b);
            w_i32_store(b, 0);
        w_end(b);
        for i in 3 {
            w_local_get(b, 12); w_i32_const(b, 6 + i); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_i32_const(b, MEM_TMP_BUF);
                if i == 0 { w_pack_half(b); w_i32_store16(b, 0); }
                else if i == 1 { w_local_get(b, 21); w_f32_demote_f64(b); w_f32_store(b, 0); }
                else { w_local_get(b, 21); w_f64_store(b, 0); }
            w_end(b);
        }
        w_local_get(b, 12); w_i32_const(b, 9); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 0); w_local_set(b, 6);
            w_loop(b, WT_VOID);
                w_local_get(b, 6); big_read(b, 13, 6); w_i32_store8(b, MEM_TMP_BUF);
                w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 6); w_i32_const(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b);
        w_end(b);
    w_end(b);
    w_i32_const(b, 0); w_local_set(b, 6);
    w_loop(b, WT_VOID);
        w_local_get(b, 9);
        w_local_get(b, 6); w_local_get(b, 10); w_i32_const(b, 1); w_i32_sub(b); w_local_get(b, 6); w_i32_sub(b);
        w_local_get(b, 5); w_select(b); w_i32_add(b); w_local_set(b, 7);
        w_local_get(b, 14);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_local_get(b, 6); w_i32_load8_u(b, MEM_TMP_BUF); w_i32_store8(b, 0);
        w_else(b);
            w_local_get(b, 6); w_local_get(b, 7); w_i32_load8_u(b, 0); w_i32_store8(b, MEM_TMP_BUF);
        w_end(b);
        w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 6); w_local_get(b, 10); w_i32_lt_u(b); w_br_if(b, 0);
    w_end(b);
    w_local_get(b, 14); w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    for i in 9 {
        w_local_get(b, 12); w_i32_const(b, i); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_i32_const(b, MEM_TMP_BUF);
            if i == 0 { w_i32_load8_s(b, 0); w_f64_convert_i32_s(b); }
            else if i == 1 { w_i32_load8_u(b, 0); w_f64_convert_i32_u(b); }
            else if i == 2 { w_i32_load16_s(b, 0); w_f64_convert_i32_s(b); }
            else if i == 3 { w_i32_load16_u(b, 0); w_f64_convert_i32_u(b); }
            else if i == 4 { w_i32_load(b, 0); w_f64_convert_i32_s(b); }
            else if i == 5 { w_i32_load(b, 0); w_f64_convert_i32_u(b); }
            else if i == 6 { w_unpack_half(b); }
            else if i == 7 { w_f32_load(b, 0); w_f64_promote_f32(b); }
            else { w_f64_load(b, 0); }
            w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
    }
    w_i32_const(b, 8); w_call(b, rt.fn_big_new); w_local_tee(b, 13);
    w_i32_const(b, MEM_TMP_BUF); w_i64_load(b, 0); w_i64_store(b, 8);
    w_local_get(b, 13); w_i32_const(b, 8);
    w_i32_const(b, 255); w_i32_const(b, 0);
    w_local_get(b, 12); w_i32_const(b, 9); w_i32_eq(b);
    w_i32_const(b, MEM_TMP_BUF); w_i32_load8_s(b, 7); w_i32_const(b, 0); w_i32_lt_s(b); w_i32_and(b); w_select(b);
    w_call(b, rt.fn_big_norm); w_big_tag(b); w_return(b);
}
