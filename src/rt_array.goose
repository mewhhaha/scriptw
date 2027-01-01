// Generic Array.prototype algorithms using observable property operations.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_buffer;

// Array.prototype.join after separator conversion. No user code can run
// between these passes if every element is an own dense primitive string.
// Local 8 holds the original length, 15 the separator and 14 the locale flag.
fn w_join_strings(b: u8[>..]&, rt: const RtPlan&) {
    w_block(b, WT_VOID);
        w_local_get(b, 14); w_br_if(b, 0);
        w_has_tag_local(b, 1, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 6);
        w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 12); w_br_if(b, 0);
        w_local_get(b, 8); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 24); w_local_get(b, 8); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 28); w_local_get(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 32); w_local_set(b, 13);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 7); w_i32_load(b, 0); w_local_tee(b, 9);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_i32_load8_u(b, 8); w_i32_const(b, 237); w_i32_eq(b); w_br_if(b, 1);
        w_end(b);
        w_local_get(b, 8); w_i32_const(b, 1); w_i32_sub(b); w_i64_extend_i32_u(b);
        w_local_get(b, 9); w_i64_extend_i32_u(b); w_i64_mul(b); w_local_set(b, 18);
        w_local_get(b, 13); w_local_set(b, 5);
        w_local_get(b, 13); w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 12);
        w_loop(b, WT_VOID);
            w_local_get(b, 5); w_i64_load(b, 0); w_local_set(b, 20);
            w_has_tag_local(b, 20, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 20); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i32_load(b, 0); w_local_tee(b, 11);
            w_if(b, WT_VOID);
                // A leading WTF-8 low surrogate may pair with the last
                // nonempty fragment. Let ordinary concatenation handle it.
                w_local_get(b, 10); w_i32_load8_u(b, 8); w_i32_const(b, 237); w_i32_eq(b); w_br_if(b, 2);
                w_local_get(b, 18); w_local_get(b, 11); w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, 18);
            w_end(b);
            w_local_get(b, 5); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 5); w_local_get(b, 12); w_i32_lt_u(b); w_br_if(b, 0);
        w_end(b);
        w_local_get(b, 18); w_i64_const(b, 2147483639); w_i64_gt_u(b); w_br_if(b, 0);
        w_local_get(b, 18); w_i32_wrap_i64(b); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text);
        w_local_tee(b, 6); w_local_get(b, 18); w_i32_wrap_i64(b); w_i32_store(b, 0);
        // Save end_ptr of arr.data in local 8 (no longer needed if we return),
        // dst in local 12, cursor in local 5, sep_src in local 7.
        w_local_get(b, 12); w_local_set(b, 8);
        w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 12);
        w_local_get(b, 13); w_local_set(b, 5);
        w_local_get(b, 9); w_i32_eqz(b);
        w_if(b, WT_VOID);
            // Empty separator: tight copy loop with zero separator checks.
            w_loop(b, WT_VOID);
                w_local_get(b, 5); w_i32_load(b, 0); w_local_tee(b, 10); w_i32_load(b, 0); w_local_tee(b, 11);
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 10);
                    w_copy_bytes(b, 12, 10, 11);
                    w_local_get(b, 12); w_local_get(b, 11); w_i32_add(b); w_local_set(b, 12);
                w_end(b);
                w_local_get(b, 5); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 5); w_local_get(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b);
        w_else(b);
            w_local_get(b, 7); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 7);
            w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 13); w_i32_ne(b);
                w_if(b, WT_VOID);
                    w_copy_bytes(b, 12, 7, 9);
                    w_local_get(b, 12); w_local_get(b, 9); w_i32_add(b); w_local_set(b, 12);
                w_end(b);
                w_local_get(b, 5); w_i32_load(b, 0); w_local_tee(b, 10); w_i32_load(b, 0); w_local_tee(b, 11);
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 10);
                    w_copy_bytes(b, 12, 10, 11);
                    w_local_get(b, 12); w_local_get(b, 11); w_i32_add(b); w_local_set(b, 12);
                w_end(b);
                w_local_get(b, 5); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 5); w_local_get(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b);
        w_end(b);
        w_local_get(b, 6); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
    w_end(b);
}

// ToObject followed by LengthOfArrayLike. Retain the full safe integer
// length for searches, which can start above the wasm32 index range.
fn w_array_object(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_to_object(b, wm, rt, m, 1, 11);
}

fn w_array_receiver(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_array_object(b, wm, rt, m);
    w_local_get(b, 1); w_call(b, rt.fn_array_bound); w_local_tee(b, 21);
    w_i32_trunc_sat_f64_u(b); w_local_set(b, 8);
}

fn w_array_method(b: u8[>..]&, id: i64) {
    w_local_get(b, 0); w_i32_const(b, id); w_i32_eq(b);
}

// After fromIndex coercion, scan only an ordinary array's dense prefix.
// All tags are NaNs, so f64 equality skips non-numeric elements and
// matches both zero signs. At a hole, resume the ordinary algorithm
// at that index so it can observe descriptors or inherited getters.
fn w_dense_number_search(b: u8[>..]&) {
    w_block(b, WT_VOID);
        // Reject tags and NaN needles (includes uses SameValueZero).
        for _ in 2 { w_local_get(b, 15); w_f64_reinterpret_i64(b); }
        w_f64_ne(b); w_br_if(b, 0);
        w_has_tag_local(b, 1, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 6);
        w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 24); w_local_get(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 32); w_local_set(b, 6);
        w_local_get(b, 22); w_f64_const(b, 0.0); w_f64_lt(b); w_br_if(b, 1);
        w_local_get(b, 22); w_i32_trunc_sat_f64_u(b); w_local_set(b, 5);
        w_local_get(b, 23); w_i32_trunc_sat_f64_s(b); w_local_set(b, 7);
        w_loop(b, WT_VOID);
            // The unsigned bound also stops a reverse scan after index 0.
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 2);
            w_local_get(b, 6); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
            w_i64_load(b, 0); w_local_tee(b, 20); w_i64_const(b, JS_HOLE); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_f64_convert_i32_u(b); w_local_set(b, 22); w_br(b, 2);
            w_end(b);
            w_local_get(b, 20); w_f64_reinterpret_i64(b);
            w_local_get(b, 15); w_f64_reinterpret_i64(b); w_f64_eq(b);
            w_if(b, WT_VOID);
                w_bi_case(b, BI_ARR_INCLUDES); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
                w_local_get(b, 5); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
            w_end(b);
            w_local_get(b, 5); w_local_get(b, 7); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b);
    w_end(b);
}

fn emit_array_search(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 0); w_i32_const(b, BI_ARR_INDEX_OF); w_i32_sub(b); w_i32_const(b, 2); w_i32_le_u(b);
    w_array_method(b, BI_ARR_AT); w_i32_or(b);
    w_if(b, WT_VOID);
    w_array_receiver(b, wm, rt, m);
    w_bi_arg(b, 0); w_local_set(b, 15);
    w_block(b, WT_VOID);
        w_array_method(b, BI_ARR_AT); w_i32_eqz(b); w_local_get(b, 8); w_i32_eqz(b); w_i32_and(b); w_br_if(b, 0);
        w_array_method(b, BI_ARR_AT);
        w_if(b, WT_I64); w_local_get(b, 15); w_else(b); w_bi_arg(b, 1); w_end(b);
        w_call(b, rt.fn_to_num); w_f64_trunc(b); w_f64_const(b, 0.0); w_f64_add(b); w_local_tee(b, 22); w_local_get(b, 22); w_f64_ne(b);
        w_if(b, WT_VOID); w_f64_const(b, 0.0); w_local_set(b, 22); w_end(b);
        w_local_get(b, 22); w_f64_const(b, 0.0); w_f64_lt(b);
        w_if(b, WT_VOID); w_local_get(b, 22); w_local_get(b, 21); w_f64_add(b); w_local_set(b, 22); w_end(b);
        w_bi_case(b, BI_ARR_AT);
            w_local_get(b, 22); w_f64_const(b, 0.0); w_f64_lt(b);
            w_local_get(b, 22); w_local_get(b, 21); w_f64_ge(b); w_i32_or(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
            w_local_get(b, 1); w_local_get(b, 22); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_prop_get); w_return(b);
        w_end(b);
        w_bi_case(b, BI_ARR_LAST_INDEX_OF);
            w_local_get(b, 3); w_i32_const(b, 2); w_i32_lt_u(b);
            w_local_get(b, 22); w_local_get(b, 21); w_f64_ge(b); w_i32_or(b);
            w_if(b, WT_VOID); w_local_get(b, 21); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 22); w_end(b);
            w_f64_const(b, -1.0); w_local_set(b, 23);
        w_else(b);
            w_local_get(b, 22); w_f64_const(b, 0.0); w_f64_max(b); w_local_set(b, 22);
            w_f64_const(b, 1.0); w_local_set(b, 23);
        w_end(b);
        w_dense_number_search(b);
        w_loop(b, WT_VOID);
            w_local_get(b, 22); w_f64_const(b, 0.0); w_f64_lt(b); w_br_if(b, 1);
            w_local_get(b, 22); w_local_get(b, 21); w_f64_ge(b); w_br_if(b, 1);
            w_local_get(b, 22); w_call(b, rt.fn_box_f64); w_local_set(b, 16);
            w_array_method(b, BI_ARR_INCLUDES);
            w_if(b, WT_I32); w_i32_const(b, 1);
            w_else(b); w_local_get(b, 16); w_local_get(b, 1); w_call(b, rt.fn_in); w_i64_const(b, JS_TRUE); w_i64_eq(b); w_end(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 16); w_call(b, rt.fn_prop_get); w_local_tee(b, 20);
                w_local_get(b, 15); w_call(b, rt.fn_seq);
                w_array_method(b, BI_ARR_INCLUDES);
                w_local_get(b, 15); w_i64_const(b, CANON_NAN); w_i64_eq(b); w_i32_and(b);
                w_local_get(b, 20); w_i64_const(b, CANON_NAN); w_i64_eq(b); w_i32_and(b); w_i32_or(b);
                w_if(b, WT_VOID);
                    w_bi_case(b, BI_ARR_INCLUDES); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
                    w_local_get(b, 16); w_return(b);
                w_end(b);
            w_end(b);
            w_local_get(b, 22); w_local_get(b, 23); w_f64_add(b); w_local_set(b, 22); w_br(b, 0);
        w_end(b);
    w_end(b);
    w_bi_case(b, BI_ARR_INCLUDES); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    w_f64_const(b, -1.0); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
}

// Leave the block unless a plain array of this realm makes plain arrays.
fn w_plain_species_guard(b: u8[>..]&, rt: const RtPlan&, entry: i64, ptr: i64, value: i64) {
    // Check Array.prototype.constructor is still an unmodified data prop -> BI_ARR_CTOR in g_realm.
    w_global_get(b, rt.g_arr_proto); w_i32_load(b, 8); w_global_get(b, rt.g_arr_ctor_offset); w_i32_add(b);
    w_local_tee(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_br_if(b, 0);
    w_local_get(b, entry); w_i64_load(b, 8); w_local_set(b, value);
    w_intrinsic_guard(b, rt, value, ptr, BI_ARR_CTOR);
    // Check Array[Symbol.species] is still the unmodified intrinsic getter (BI_SPECIES) in g_realm.
    w_local_get(b, ptr); w_i32_load(b, 8); w_global_get(b, rt.g_arr_species_offset); w_i32_add(b);
    w_local_tee(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b);
    w_i32_const(b, PDF_ACCESSOR); w_i32_ne(b); w_br_if(b, 0);
    w_local_get(b, entry); w_i64_load(b, 8); w_local_set(b, value);
    w_intrinsic_guard(b, rt, value, ptr, BI_SPECIES);
}

// These operations are shared by the generic Array methods. Snapshot
// length once, but never cache a property across an observable call.
fn emit_array_helpers(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_load(b, 0);
        w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_load(b, 12); w_br_if(b, 0);
        w_array_length(b, 1); w_f64_convert_i32_u(b); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH);
    w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_num); w_f64_trunc(b);
    w_f64_const(b, 0.0); w_f64_max(b); w_f64_const(b, 9007199254740991.0); w_f64_min(b);
    w_local_tee(b, 2); w_local_get(b, 2); w_f64_eq(b);
    w_if(b, WT_F64); w_local_get(b, 2); w_else(b); w_f64_const(b, 0.0); w_end(b);
    wm_set_func_body(wm, rt.fn_array_bound, 1, 0, 1, b[..]);

    // ArraySpeciesCreate(receiver, length, raw) -> (result, custom).
    // Only the fresh intrinsic result allows direct dense writes. A caller
    // with a dense source passes raw and copies its items right after: the
    // elements of an intrinsic result are then not set here.
    // i32: 3 sp/ptr, 4 custom, 5 len/tmp, 6 data/entry, 7 idx. i64: 8 constructor/getter, 9 result.
    b.clear();
    // Fast path for unmodified ordinary arrays in the active realm: verify
    // no own properties, original Array.prototype, unmodified Array.prototype.constructor,
    // and unmodified Array[Symbol.species] getter before allocating directly.
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3);
        w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 12); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 4); w_global_get(b, rt.g_arr_proto); w_i32_ne(b); w_br_if(b, 0);
        w_plain_species_guard(b, rt, 6, 5, 8);
        // A uint32 round trip below validates the full Array length range.
        w_local_get(b, 1); w_f64_const(b, 0.0); w_f64_eq(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 0); w_call(b, rt.fn_new_arr); w_i32_const(b, 0); w_return(b);
        w_end(b);
        w_local_get(b, 1); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 5);
        w_f64_convert_i32_u(b); w_local_get(b, 1); w_f64_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_call(b, rt.fn_new_arr); w_local_tee(b, 9);
                w_i32_wrap_i64(b); w_local_get(b, 5); w_i32_store(b, 24);
                w_local_get(b, 9); w_i32_const(b, 0); w_return(b);
            w_end(b);
            w_local_get(b, 5); w_i32_const(b, DENSE_LENGTH_MAX); w_i32_gt_u(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_tee(b, 9);
                w_i32_wrap_i64(b); w_local_get(b, 5); w_i32_store(b, 36);
                w_local_get(b, 9); w_i32_const(b, 0); w_return(b);
            w_end(b);
            w_local_get(b, 5); w_call(b, rt.fn_new_arr); w_local_tee(b, 9);
            w_i32_wrap_i64(b); w_local_tee(b, 3); w_local_get(b, 5); w_i32_store(b, 24);
            w_local_get(b, 3); w_i32_load(b, 32); w_local_tee(b, 6);
            w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 7);
            w_loop(b, WT_VOID);
                w_local_get(b, 6); w_i64_const(b, JS_HOLE); w_i64_store(b, 0);
                w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 6);
                w_local_get(b, 7); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b);
            w_local_get(b, 9); w_i32_const(b, 0); w_return(b);
        w_end(b);
    w_end(b);
    w_i64_const(b, JS_UNDEF); w_local_set(b, 8);
    w_has_tag_local(b, 0, TAG_ARR);
    w_if(b, WT_I32);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_eq(b);
    w_else(b); w_i32_const(b, 0); w_end(b);
    w_if(b, WT_I32); w_i32_const(b, 1);
    w_else(b);
        w_builtin_one(b, rt, BI_ARR_IS_ARRAY, 0, 3); w_i64_const(b, JS_TRUE); w_i64_eq(b);
    w_end(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR); w_call(b, rt.fn_prop_get); w_local_set(b, 8);
        // A different realm's intrinsic Array is replaced by the local
        // default before any observable @@species lookup.
        if rt.g_realm >= 0 {
            w_has_tag_local(b, 8, TAG_FN);
            w_if(b, WT_VOID);
                w_local_get(b, 8); w_i32_wrap_i64(b); w_i32_load(b, 36); w_i32_const(b, BI_ARR_CTOR); w_i32_eq(b);
                w_local_get(b, 8); w_i32_wrap_i64(b); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b); w_i32_and(b);
                w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_local_set(b, 8); w_end(b);
            w_end(b);
        }
        w_is_objlike_local(b, 8);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_i64_const(b, TAG_SYM | SYM_SPECIES); w_call(b, rt.fn_prop_get); w_local_tee(b, 8);
            w_i64_const(b, JS_NULL); w_i64_eq(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_local_set(b, 8); w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 8); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_has_tag_local(b, 8, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid array species"); w_end(b);
        // An explicitly selected foreign @@species must construct
        // in that realm. Only the current intrinsic can be inlined.
        w_local_get(b, 8); w_i32_wrap_i64(b); w_i32_load(b, 36); w_i32_const(b, BI_ARR_CTOR); w_i32_ne(b);
        w_local_get(b, 8); w_i32_wrap_i64(b); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b); w_i32_or(b);
        w_local_set(b, 4);
    w_end(b);
    w_local_get(b, 4);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 3); w_local_get(b, 1); w_call(b, rt.fn_box_f64); w_i64_store(b, 0);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 8); w_i64_const(b, JS_UNDEF); w_local_get(b, 3); w_i32_const(b, 1); w_local_get(b, 8);
        w_call(b, rt.fn_new); w_local_set(b, 9);
        w_local_get(b, 3); w_global_set(b, rt.g_arg_sp);
    w_else(b);
        // The Array constructor validates the length and uses sparse storage.
        w_local_get(b, 1); w_f64_const(b, 0.0); w_f64_eq(b);
        w_if(b, WT_I64);
            w_i32_const(b, 0); w_call(b, rt.fn_new_arr);
        w_else(b);
            w_local_get(b, 1); w_call(b, rt.fn_box_f64); w_local_set(b, 8);
            w_builtin_one(b, rt, BI_ARR_CTOR, 8, 3);
        w_end(b); w_local_set(b, 9);
    w_end(b);
    w_local_get(b, 9); w_local_get(b, 4);
    wm_set_func_body(wm, rt.fn_array_species, 5, 2, 0, b[..]);
}

fn w_array_species(b: u8[>..]&, rt: const RtPlan&, raw: i64) {
    w_local_get(b, 1);
    w_array_method(b, BI_ARR_MAP); w_array_method(b, BI_ARR_SLICE); w_i32_or(b);
    w_array_method(b, BI_ARR_SPLICE); w_i32_or(b);
    w_if(b, WT_F64); w_local_get(b, 21); w_else(b); w_f64_const(b, 0.0); w_end(b);
    if raw >= 0 { w_local_get(b, raw); } else { w_i32_const(b, 0); }
    w_call(b, rt.fn_array_species); w_local_set(b, 12); w_local_set(b, 19);
}

// Edits of an ordinary array with all its elements in the dense part, and
// nothing but intrinsic prototypes behind its holes, are moves in memory.
// Leaves the array in `ptr` and its length in `len`, or takes branch 0.
fn w_dense_edit(b: u8[>..]&, rt: const RtPlan&, receiver: i64, ptr: i64, len: i64) {
    w_dense_push_guard(b, rt, receiver, ptr);
    w_local_get(b, ptr); w_i32_load(b, 24); w_local_set(b, len);
}

fn w_item_address(b: u8[>..]&, ptr: i64, index: i64) {
    w_local_get(b, ptr); w_i32_load(b, 32); w_local_get(b, index); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
}

// A hole that nothing inherits reads as undefined.
fn w_return_item(b: u8[>..]&, item: i64) {
    w_i64_const(b, JS_UNDEF); w_local_get(b, item); w_local_get(b, item); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_select(b); w_return(b);
}

// 5 scratch, 7 new length, 8 length, 9 array, 15 item.
fn emit_dense_ends(b: u8[>..]&, rt: const RtPlan&) {
    w_block(b, WT_VOID);
        w_array_method(b, BI_ARR_SPLICE); w_br_if(b, 0);
        w_dense_edit(b, rt, 1, 9, 8);
        w_array_method(b, BI_ARR_PUSH); w_array_method(b, BI_ARR_UNSHIFT); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_local_get(b, 3); w_i32_add(b); w_local_tee(b, 7); w_i32_const(b, 268435455); w_i32_gt_u(b); w_br_if(b, 1);
            w_local_get(b, 3);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 7); w_i32_const(b, 1); w_i32_sub(b); w_call(b, rt.fn_arr_room);
                w_array_method(b, BI_ARR_UNSHIFT);
                w_if(b, WT_VOID);
                    w_item_address(b, 9, 3); w_local_get(b, 9); w_i32_load(b, 32);
                    w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
                    w_i32_const(b, 0); w_local_set(b, 8);
                w_end(b);
                w_item_address(b, 9, 8); w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
                w_local_get(b, 9); w_local_get(b, 7); w_i32_store(b, 24);
            w_end(b);
            w_local_get(b, 7); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
        w_end(b);
        w_local_get(b, 8); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        w_local_get(b, 9); w_local_get(b, 8); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 7); w_i32_store(b, 24);
        w_bi_case(b, BI_ARR_POP);
            w_item_address(b, 9, 7); w_i64_load(b, 0); w_local_set(b, 15);
        w_else(b);
            w_local_get(b, 9); w_i32_load(b, 32); w_local_tee(b, 5); w_i64_load(b, 0); w_local_set(b, 15);
            w_local_get(b, 5); w_local_get(b, 5); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
        w_end(b);
        w_return_item(b, 15);
    w_end(b);
}

// The source of slice or splice, still as long as its length in 21 and with
// the range in 22 and 23 inside. Sets 13 when the result can be copied.
fn w_dense_source(b: u8[>..]&, rt: const RtPlan&) {
    w_i32_const(b, 0); w_local_set(b, 13);
    w_block(b, WT_VOID);
        w_dense_edit(b, rt, 1, 9, 8);
        w_local_get(b, 8); w_f64_convert_i32_u(b); w_local_get(b, 21); w_f64_ne(b); w_br_if(b, 0);
        w_i32_const(b, 1); w_local_set(b, 13);
    w_end(b);
}

// Copy 7 items from index 10 of array 9 into the new array 19. Takes
// branch 0 unless species left both as they were.
fn w_dense_result(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 13); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, 12); w_br_if(b, 0);
    w_dense_push_guard(b, rt, 1, 9);
    w_local_get(b, 9); w_i32_load(b, 24); w_local_get(b, 8); w_i32_ne(b); w_br_if(b, 0);
    w_local_get(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 11); w_i32_load(b, 28); w_local_get(b, 7); w_i32_lt_u(b); w_br_if(b, 0);
    w_local_get(b, 11); w_i32_load(b, 36); w_br_if(b, 0);
    w_local_get(b, 11); w_i32_load(b, 32); w_item_address(b, 9, 10);
    w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
    w_local_get(b, 11); w_local_get(b, 7); w_i32_store(b, 24);
}

fn w_array_result_item(b: u8[>..]&, rt: const RtPlan&, index: i64, val: i64) {
    // A distant index on a fresh sparse result must not grow the dense
    // buffer across the gap. Define an own property just as for custom species.
    w_local_get(b, 12);
    w_if(b, WT_I32); w_i32_const(b, 1);
    w_else(b);
        w_local_get(b, index); w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 24);
        w_i32_const(b, 4096); w_i32_add(b); w_i32_ge_u(b);
    w_end(b);
    w_if(b, WT_VOID);
        w_local_get(b, 19); w_local_get(b, index); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
        w_local_get(b, val); w_call(b, rt.fn_create_data); w_drop(b);
    w_else(b);
        w_local_get(b, 19); w_i32_wrap_i64(b); w_local_get(b, index); w_local_get(b, val); w_call(b, rt.fn_arr_set);
    w_end(b);
}

fn w_is_array_callback(b: u8[>..]&, id: i64) {
    w_local_get(b, id); w_i32_const(b, BI_ARR_MAP); w_i32_sub(b); w_i32_const(b, BI_ARR_EVERY - BI_ARR_MAP); w_i32_le_u(b);
    for kind in [BI_ARR_FIND_LAST, BI_ARR_FIND_LAST_INDEX] {
        w_local_get(b, id); w_i32_const(b, kind); w_i32_eq(b); w_i32_or(b);
    }
}

// (callee, receiver, environment, second, slot, arity, argc). A replaced,
// bound, foreign or proxied method must receive a fresh, observable arrow.
// The intrinsic consumes its callback synchronously and never publishes it.
fn emit_callback_call(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 7);
    w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 7); w_local_get(b, 3); w_i64_store(b, 8);
    w_block(b, WT_I64);
        w_block(b, WT_VOID);
            w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 8);
            w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 8); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b); w_br_if(b, 0);
            w_local_get(b, 8); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 8); w_i32_load(b, 36); w_local_set(b, 8);
            w_is_array_callback(b, 8); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 7); w_local_get(b, 2); w_i64_store(b, 0);
            w_local_get(b, 8); w_local_get(b, 1); w_local_get(b, 7); w_local_get(b, 6);
            w_local_get(b, 4); w_i64_extend_i32_u(b); w_call(b, rt.fn_array_callbacks); w_br(b, 1);
        w_end(b);
        w_local_get(b, 7);
        w_local_get(b, 4); w_local_get(b, 2); w_i32_wrap_i64(b); w_local_get(b, 5);
        w_i32_const(b, rt_static_str_atom(wm, rt, m, ATOM_EMPTY)); w_call(b, rt.fn_new_method); w_i64_store(b, 0);
        w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 7); w_local_get(b, 6);
        w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call);
    w_end(b);
    w_local_get(b, 7); w_global_set(b, rt.g_arg_sp);
    wm_set_func_body(wm, rt.fn_callback_call, 2, 0, 0, b[..]);
}

// Capture the iteration bound once. HasProperty and Get must still observe
// changes made by earlier callbacks, including inherited indexed values.
fn emit_array_callbacks(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_is_array_callback(b, 0);
    w_if(b, WT_VOID);
    if rt.fn_array_callbacks >= 0 {
        // Only this private entry can supply a table slot. Normal JS
        // calls always pass zero regardless of the value of new.target.
        for i in 4 { w_local_get(b, i); }
        w_i64_const(b, 0); w_return_call(b, rt.fn_array_callbacks);
        w_end(b);
        var body: u8[>..] = [];
        emit_array_iteration(body, wm, rt, m);
        wm_set_func_body(wm, rt.fn_array_callbacks, 10, 6, 3, body[..]);
        emit_callback_call(wm, rt, m);
    } else {
        emit_array_iteration(b, wm, rt, m);
        w_end(b);
    }
}

fn emit_array_iteration(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_array_receiver(b, wm, rt, m);
    w_bi_arg(b, 0); w_local_set(b, 17);
    w_has_tag_local(b, 17, TAG_FN); w_i32_eqz(b);
    if rt.fn_array_callbacks >= 0 { w_local_get(b, 4); w_i64_eqz(b); w_i32_and(b); }
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected an array callback"); w_end(b);
    w_array_method(b, BI_ARR_MAP); w_array_method(b, BI_ARR_FILTER); w_i32_or(b);
    w_if(b, WT_VOID); w_array_species(b, rt, -1); w_end(b);
    w_bi_arg(b, 1); w_local_set(b, 16);
    w_array_method(b, BI_ARR_REDUCE); w_array_method(b, BI_ARR_REDUCE_RIGHT); w_i32_or(b); w_local_tee(b, 13);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 2); w_i32_ge_u(b);
        w_if(b, WT_I64); w_local_get(b, 16); w_else(b); w_i64_const(b, JS_HOLE); w_end(b); w_local_set(b, 18);
        w_i64_const(b, JS_UNDEF); w_local_set(b, 16);
    w_end(b);
    w_array_method(b, BI_ARR_FIND_LAST); w_array_method(b, BI_ARR_FIND_LAST_INDEX); w_i32_or(b); w_local_tee(b, 9);
    w_array_method(b, BI_ARR_REDUCE_RIGHT); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 21); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 23);
        w_i32_const(b, -1); w_local_set(b, 6);
    w_else(b);
        w_f64_const(b, 0.0); w_local_set(b, 23);
        w_i32_const(b, 1); w_local_set(b, 6);
    w_end(b);
    w_array_method(b, BI_ARR_FIND); w_array_method(b, BI_ARR_FIND_INDEX); w_i32_or(b);
    w_local_get(b, 9); w_i32_or(b); w_local_set(b, 9);
    w_i32_const(b, 0); w_local_set(b, 7);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 23); w_local_get(b, 21); w_f64_ge(b); w_br_if(b, 1);
        w_local_get(b, 23); w_f64_const(b, 0.0); w_f64_lt(b); w_br_if(b, 1);
        w_local_get(b, 23); w_i32_trunc_sat_f64_u(b); w_local_set(b, 5);
        w_block(b, WT_VOID);
            // An own dense value satisfies both HasProperty and Get.
            // Recheck the live length, table and backing store each time:
            // a callback can truncate, grow, delete or install accessors.
            w_block(b, WT_VOID);
                w_block(b, WT_VOID);
                    w_has_tag_local(b, 1, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i32_load(b, 0);
                    w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
                    w_local_get(b, 10); w_i32_load(b, 12); w_br_if(b, 0);
                    w_local_get(b, 5); w_local_get(b, 10); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 0);
                    w_dense_item(b, 1, 5); w_local_tee(b, 20); w_i64_const(b, JS_HOLE); w_i64_ne(b); w_br_if(b, 1);
                w_end(b);
                w_local_get(b, 23); w_call(b, rt.fn_box_f64); w_local_set(b, 15);
                w_local_get(b, 9); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 15); w_local_get(b, 1); w_call(b, rt.fn_in); w_i64_const(b, JS_FALSE); w_i64_eq(b); w_br_if(b, 2);
                w_end(b);
                w_local_get(b, 1); w_local_get(b, 15); w_call(b, rt.fn_prop_get); w_local_set(b, 20);
            w_end(b);
            w_local_get(b, 13); w_local_get(b, 18); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 20); w_local_set(b, 18); w_br(b, 1); w_end(b);
            w_indexed_callback(b, rt, false, rt.fn_array_callbacks >= 0);
            w_local_get(b, 13);
            w_if(b, WT_VOID); w_local_get(b, 15); w_local_set(b, 18); w_br(b, 1); w_end(b);
            w_bi_case(b, BI_ARR_MAP); w_array_result_item(b, rt, 5, 15); w_br(b, 1); w_end(b);
            // Inline fast path for boolean/null/undefined predicate returns.
            w_local_get(b, 15); w_i64_const(b, JS_TRUE); w_i64_eq(b);
            w_if(b, WT_I32); w_i32_const(b, 1);
            w_else(b);
                w_local_get(b, 15); w_i64_const(b, TAG_PRIM); w_i64_ge_u(b);
                w_local_get(b, 15); w_i64_const(b, JS_FALSE); w_i64_le_u(b); w_i32_and(b);
                w_if(b, WT_I32); w_i32_const(b, 0);
                w_else(b); w_local_get(b, 15); w_call(b, rt.fn_to_bool); w_end(b);
            w_end(b);
            w_if(b, WT_VOID);
                w_bi_case(b, BI_ARR_FILTER);
                    w_array_result_item(b, rt, 7, 20);
                    w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
                w_end(b);
                w_bi_case(b, BI_ARR_SOME); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
                w_local_get(b, 9); w_if(b, WT_VOID);
                    w_array_method(b, BI_ARR_FIND); w_array_method(b, BI_ARR_FIND_LAST); w_i32_or(b);
                    w_if(b, WT_VOID); w_local_get(b, 20); w_return(b); w_end(b);
                    w_local_get(b, 23); w_call(b, rt.fn_box_f64); w_return(b);
                w_end(b);
            w_else(b);
                w_bi_case(b, BI_ARR_EVERY); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 23); w_local_get(b, 6); w_f64_convert_i32_s(b); w_f64_add(b); w_local_set(b, 23); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 13);
    w_if(b, WT_VOID);
        w_local_get(b, 18); w_i64_const(b, JS_HOLE); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Reduce of empty array without initial value"); w_end(b);
        w_local_get(b, 18); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ARR_SOME); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    w_bi_case(b, BI_ARR_EVERY); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
    w_array_method(b, BI_ARR_FIND_INDEX); w_array_method(b, BI_ARR_FIND_LAST_INDEX); w_i32_or(b);
    w_if(b, WT_VOID); w_f64_const(b, -1.0); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
    w_array_method(b, BI_ARR_MAP); w_array_method(b, BI_ARR_FILTER); w_i32_or(b);
    w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
    w_i64_const(b, JS_UNDEF); w_return(b);
}

// Normalize an index against the original safe-integer length in 21.
fn w_array_relative(b: u8[>..]&, rt: const RtPlan&, arg: i64, dst: i64, end: bool) {
    w_bi_arg(b, arg); w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_F64);
        if end { w_local_get(b, 21); } else { w_f64_const(b, 0.0); }
    w_else(b);
        w_local_get(b, 15); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_tee(b, dst);
        w_local_get(b, dst); w_f64_ne(b);
        w_if(b, WT_VOID); w_f64_const(b, 0.0); w_local_set(b, dst); w_end(b);
        w_local_get(b, dst); w_f64_const(b, 0.0); w_f64_lt(b);
        w_if(b, WT_F64);
            w_local_get(b, 21); w_local_get(b, dst); w_f64_add(b); w_f64_const(b, 0.0); w_f64_max(b);
        w_else(b); w_local_get(b, 21); w_local_get(b, dst); w_f64_min(b); w_end(b);
    w_end(b); w_local_set(b, dst);
}

fn w_array_set_length(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, target: i64, count: i64) {
    w_local_get(b, target); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH);
    w_local_get(b, count); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
    w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
}

fn w_array_size_check(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, size: i64) {
    w_local_get(b, size); w_f64_const(b, 9007199254740991.0); w_f64_gt(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Array-like length exceeds safe integer range"); w_end(b);
    w_local_get(b, size); w_f64_const(b, 268435455.0); w_f64_gt(b);
    w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid array length"); w_call(b, rt.fn_throw_err); w_end(b);
}

// Slice preserves holes and consults species. Change-by-copy always
// materializes values, including undefined for a missing indexed property.
fn emit_array_copy(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_array_method(b, BI_ARR_SLICE);
    w_local_get(b, 0); w_i32_const(b, BI_ARR_WITH); w_i32_sub(b); w_i32_const(b, 2); w_i32_le_u(b); w_i32_or(b);
    w_if(b, WT_VOID);
    w_array_receiver(b, wm, rt, m);
    w_bi_case(b, BI_ARR_SLICE);
        w_array_relative(b, rt, 0, 22, false);
        w_array_relative(b, rt, 1, 23, true);
        w_dense_source(b, rt);
        w_local_get(b, 23); w_local_get(b, 22); w_f64_sub(b); w_f64_const(b, 0.0); w_f64_max(b);
        w_local_tee(b, 21); w_i32_trunc_sat_f64_u(b); w_local_set(b, 7);
        w_local_get(b, 22); w_local_tee(b, 23); w_i32_trunc_sat_f64_u(b); w_local_set(b, 10);
        w_array_species(b, rt, 13);
        w_block(b, WT_VOID); w_dense_result(b, rt); w_local_get(b, 19); w_return(b); w_end(b);
    w_else(b);
        w_bi_case(b, BI_ARR_WITH);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_tee(b, 22);
            w_local_get(b, 22); w_f64_ne(b); w_if(b, WT_VOID); w_f64_const(b, 0.0); w_local_set(b, 22); w_end(b);
            w_local_get(b, 22); w_f64_const(b, 0.0); w_f64_lt(b);
            w_if(b, WT_VOID); w_local_get(b, 22); w_local_get(b, 21); w_f64_add(b); w_local_set(b, 22); w_end(b);
            w_local_get(b, 22); w_f64_const(b, 0.0); w_f64_lt(b);
            w_local_get(b, 22); w_local_get(b, 21); w_f64_ge(b); w_i32_or(b);
            w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_end(b);
        w_bi_case(b, BI_ARR_TO_SPLICED);
            w_splice_arguments(b, rt);
            w_local_get(b, 21); w_local_get(b, 23); w_f64_sub(b); w_local_get(b, 6); w_f64_convert_i32_u(b); w_f64_add(b); w_local_set(b, 21);
        w_end(b);
        w_array_size_check(b, wm, rt, m, 21);
        w_local_get(b, 21); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 7); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
    w_end(b);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 7); w_i32_ge_u(b); w_br_if(b, 1);
        w_block(b, WT_VOID);
            w_local_get(b, 5); w_f64_convert_i32_u(b); w_local_set(b, 21);
            w_bi_case(b, BI_ARR_SLICE);
                w_local_get(b, 21); w_local_get(b, 23); w_f64_add(b); w_local_tee(b, 21); w_call(b, rt.fn_box_f64);
                w_local_get(b, 1); w_call(b, rt.fn_in); w_i64_const(b, JS_FALSE); w_i64_eq(b); w_br_if(b, 1);
            w_end(b);
            w_bi_case(b, BI_ARR_TO_REVERSED);
                w_local_get(b, 7); w_local_get(b, 5); w_i32_sub(b); w_i32_const(b, 1); w_i32_sub(b); w_f64_convert_i32_u(b); w_local_set(b, 21);
            w_end(b);
            w_block(b, WT_VOID);
                w_bi_case(b, BI_ARR_WITH);
                    w_local_get(b, 21); w_local_get(b, 22); w_f64_eq(b);
                    w_if(b, WT_VOID); w_bi_arg(b, 1); w_local_set(b, 20); w_br(b, 2); w_end(b);
                w_end(b);
                w_bi_case(b, BI_ARR_TO_SPLICED);
                    w_local_get(b, 21); w_local_get(b, 22); w_f64_ge(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 21); w_local_get(b, 22); w_f64_sub(b); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 9);
                        w_local_get(b, 6); w_i32_lt_u(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 2); w_local_get(b, 9); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 16); w_local_set(b, 20); w_br(b, 3);
                        w_end(b);
                        w_local_get(b, 21); w_local_get(b, 6); w_f64_convert_i32_u(b); w_f64_sub(b); w_local_get(b, 23); w_f64_add(b); w_local_set(b, 21);
                    w_end(b);
                w_end(b);
                w_local_get(b, 1); w_local_get(b, 21); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_prop_get); w_local_set(b, 20);
            w_end(b);
            w_array_result_item(b, rt, 5, 20);
        w_end(b);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
    w_bi_case(b, BI_ARR_SLICE); w_array_set_length(b, wm, rt, m, 19, 7); w_end(b);
    w_local_get(b, 19); w_return(b);
    w_end(b);
}

fn emit_array_concat(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_ARR_CONCAT);
    w_array_object(b, wm, rt, m);
    w_array_species(b, rt, -1);
    // 5 = argument ordinal including the receiver, 6 = input index,
    // 7 = output index, 16 = current input, 19 = result.
    w_i32_const(b, 0); w_local_set(b, 5);
    w_i32_const(b, 0); w_local_set(b, 7);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 3); w_i32_gt_u(b); w_br_if(b, 1);
        w_local_get(b, 5); w_i32_eqz(b);
        w_if(b, WT_I64); w_local_get(b, 1);
        w_else(b);
            w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
        w_end(b); w_local_set(b, 16);
        // The untouched prototypes don't carry Symbol.isConcatSpreadable.
        w_block(b, WT_VOID);
            w_local_get(b, 12); w_br_if(b, 0);
            w_dense_edit(b, rt, 16, 9, 8);
            w_local_get(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 11); w_i32_load(b, 24); w_local_get(b, 7); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 11); w_i32_load(b, 36); w_br_if(b, 0);
            w_local_get(b, 7); w_local_get(b, 8); w_i32_add(b); w_local_tee(b, 10); w_i32_const(b, 268435455); w_i32_gt_u(b); w_br_if(b, 0);
            w_local_get(b, 8);
            w_if(b, WT_VOID);
                w_local_get(b, 11); w_local_get(b, 10); w_i32_const(b, 1); w_i32_sub(b); w_call(b, rt.fn_arr_room);
                w_item_address(b, 11, 7); w_local_get(b, 9); w_i32_load(b, 32);
                w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
                w_local_get(b, 11); w_local_get(b, 10); w_i32_store(b, 24);
            w_end(b);
            w_local_get(b, 10); w_local_set(b, 7);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 1);
        w_end(b);
        w_is_objlike_local(b, 16);
        w_if(b, WT_I32);
            w_local_get(b, 16); w_i64_const(b, TAG_SYM | SYM_CONCAT_SPREAD); w_call(b, rt.fn_prop_get);
            w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_I32); w_builtin_one(b, rt, BI_ARR_IS_ARRAY, 16, 11); w_call(b, rt.fn_to_bool);
            w_else(b); w_local_get(b, 15); w_call(b, rt.fn_to_bool); w_end(b);
        w_else(b); w_i32_const(b, 0); w_end(b);
        w_if(b, WT_VOID);
            w_local_get(b, 16); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH);
            w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_f64_const(b, 9007199254740991.0); w_f64_min(b);
            w_local_tee(b, 21); w_i32_trunc_sat_f64_u(b); w_local_set(b, 8);
            w_local_get(b, 21); w_local_get(b, 7); w_f64_convert_i32_u(b); w_f64_add(b); w_local_set(b, 21);
            w_local_get(b, 21); w_f64_const(b, 9007199254740991.0); w_f64_gt(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Concatenated length exceeds safe integer range"); w_end(b);
            w_i32_const(b, 0); w_local_set(b, 6);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 6); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 7); w_i32_const(b, 268435455); w_i32_ge_u(b);
                w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
                w_local_get(b, 6); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_local_tee(b, 15);
                w_local_get(b, 16); w_call(b, rt.fn_in); w_i64_const(b, JS_TRUE); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 16); w_local_get(b, 15); w_call(b, rt.fn_prop_get); w_local_set(b, 20);
                    w_array_result_item(b, rt, 7, 20);
                w_end(b);
                w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
                w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6); w_br(b, 0);
            w_end(b); w_end(b);
        w_else(b);
            w_array_result_item(b, rt, 7, 16);
            w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
        w_end(b);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
    w_array_set_length(b, wm, rt, m, 19, 7);
    w_local_get(b, 19); w_return(b);
    w_end(b);
}

// The elements may still be missing, as in new Array(n).fill(0). Start and
// count in 18 and 19, 20 the value. 5 cursor, 7 end, 10 array.
fn emit_dense_fill(b: u8[>..]&, rt: const RtPlan&) {
    w_block(b, WT_VOID);
        w_has_tag_local(b, 1, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i64_load(b, 0);
        w_global_get(b, rt.g_arr_proto); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_const(b, OK_ARR); w_i64_or(b);
        w_i64_ne(b); w_br_if(b, 0);
        w_local_get(b, 10); w_i32_load(b, 12); w_local_get(b, 10); w_i32_load(b, 20); w_i32_or(b); w_br_if(b, 0);
        w_push_prototype_guard(b, rt);
        w_local_get(b, 19); w_i64_const(b, 1); w_i64_lt_s(b); w_br_if(b, 0);
        w_local_get(b, 18); w_local_get(b, 10); w_i32_load(b, 24); w_i64_extend_i32_u(b); w_i64_gt_s(b); w_br_if(b, 0);
        w_local_get(b, 18); w_local_get(b, 19); w_i64_add(b); w_local_tee(b, 15); w_i64_const(b, 268435455); w_i64_gt_s(b); w_br_if(b, 0);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 7); w_array_length(b, 10); w_i32_gt_u(b); w_br_if(b, 0);
        w_local_get(b, 10); w_local_get(b, 7); w_i32_const(b, 1); w_i32_sub(b); w_call(b, rt.fn_arr_room);
        w_local_get(b, 7); w_local_get(b, 10); w_i32_load(b, 24); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_dense_end(b, 10, 7); w_end(b);
        w_item_address(b, 10, 7); w_local_set(b, 7);
        w_local_get(b, 18); w_i32_wrap_i64(b); w_local_set(b, 5); w_item_address(b, 10, 5); w_local_set(b, 5);
        w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 20); w_i64_store(b, 0);
            big_step(b, 5, 8); w_local_get(b, 5); w_local_get(b, 7); w_i32_lt_u(b); w_br_if(b, 0);
        w_end(b);
        w_local_get(b, 1); w_return(b);
    w_end(b);
}

fn emit_array_move(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_array_method(b, BI_ARR_FILL); w_array_method(b, BI_ARR_COPY_WITHIN); w_i32_or(b);
    w_if(b, WT_VOID);
    w_array_receiver(b, wm, rt, m);
    // Keep indices as i64 so a short range near 2^53 never truncates.
    w_bi_case(b, BI_ARR_COPY_WITHIN);
        w_array_relative(b, rt, 0, 22, false);
        w_local_get(b, 22); w_i64_trunc_sat_f64_s(b); w_local_set(b, 17);
    w_end(b);
    w_array_relative(b, rt, 1, 22, false);
    w_array_relative(b, rt, 2, 23, true);
    w_local_get(b, 22); w_i64_trunc_sat_f64_s(b); w_local_set(b, 18);
    w_local_get(b, 23); w_local_get(b, 22); w_f64_sub(b); w_i64_trunc_sat_f64_s(b); w_local_set(b, 19);
    w_i32_const(b, 1); w_local_set(b, 9);
    w_bi_case(b, BI_ARR_FILL);
        w_bi_arg(b, 0); w_local_set(b, 20);
        w_local_get(b, 18); w_local_set(b, 17);
        emit_dense_fill(b, rt);
    w_else(b);
        w_local_get(b, 21); w_i64_trunc_sat_f64_s(b); w_local_get(b, 17); w_i64_sub(b); w_local_tee(b, 15);
        w_local_get(b, 19); w_i64_lt_s(b);
        w_if(b, WT_VOID); w_local_get(b, 15); w_local_set(b, 19); w_end(b);
        w_block(b, WT_VOID);
            w_dense_edit(b, rt, 1, 10, 8);
            w_local_get(b, 19); w_i64_const(b, 1); w_i64_lt_s(b); w_br_if(b, 0);
            for i in 2 {
                w_local_get(b, 17+i); w_local_get(b, 19); w_i64_add(b); w_local_get(b, 8); w_i64_extend_i32_u(b); w_i64_gt_s(b); w_br_if(b, 0);
                w_local_get(b, 17+i); w_i32_wrap_i64(b); w_local_set(b, 5+i);
            }
            w_item_address(b, 10, 5); w_item_address(b, 10, 6);
            w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
            w_local_get(b, 1); w_return(b);
        w_end(b);
        w_local_get(b, 17); w_local_get(b, 18); w_i64_sub(b); w_local_get(b, 19); w_i64_lt_u(b);
        w_local_get(b, 17); w_local_get(b, 18); w_i64_ne(b); w_i32_and(b);
        w_if(b, WT_VOID);
            for i in 2 {
                w_local_get(b, 17+i); w_local_get(b, 19); w_i64_add(b); w_i64_const(b, 1); w_i64_sub(b); w_local_set(b, 17+i);
            }
            w_i32_const(b, -1); w_local_set(b, 9);
        w_end(b);
    w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 19); w_i64_const(b, 1); w_i64_lt_s(b); w_br_if(b, 1);
        w_local_get(b, 17); w_f64_convert_i64_s(b); w_call(b, rt.fn_box_f64); w_local_set(b, 15);
        w_block(b, WT_VOID);
            w_bi_case(b, BI_ARR_COPY_WITHIN);
                w_local_get(b, 18); w_f64_convert_i64_s(b); w_call(b, rt.fn_box_f64); w_local_tee(b, 16);
                w_local_get(b, 1); w_call(b, rt.fn_in); w_i64_const(b, JS_FALSE); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 1); w_local_get(b, 15); w_call(b, rt.fn_prop_del); w_i64_const(b, JS_FALSE); w_i64_eq(b);
                    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot delete array element"); w_end(b);
                    w_br(b, 2);
                w_end(b);
                w_local_get(b, 1); w_local_get(b, 16); w_call(b, rt.fn_prop_get); w_local_set(b, 20);
            w_end(b);
            w_local_get(b, 1); w_local_get(b, 15); w_local_get(b, 20); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
        w_end(b);
        for i in 2 {
            w_local_get(b, 17+i); w_local_get(b, 9); w_i64_extend_i32_s(b); w_i64_add(b); w_local_set(b, 17+i);
        }
        w_local_get(b, 19); w_i64_const(b, 1); w_i64_sub(b); w_local_set(b, 19); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 1); w_return(b);
    w_end(b);
}

// Original length in 21. Produce start in 22, delete count in 23,
// and insertion count in 6. Shared by splice and toSpliced.
fn w_splice_arguments(b: u8[>..]&, rt: const RtPlan&) {
    w_array_relative(b, rt, 0, 22, false);
    w_local_get(b, 3); w_i32_const(b, 1); w_i32_eq(b);
    w_if(b, WT_F64); w_local_get(b, 21); w_local_get(b, 22); w_f64_sub(b);
    w_else(b);
        w_bi_arg(b, 1); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_tee(b, 23); w_local_get(b, 23); w_f64_ne(b);
        w_if(b, WT_VOID); w_f64_const(b, 0.0); w_local_set(b, 23); w_end(b);
        w_local_get(b, 23); w_f64_const(b, 0.0); w_f64_max(b);
        w_local_get(b, 21); w_local_get(b, 22); w_f64_sub(b); w_f64_min(b);
    w_end(b); w_local_set(b, 23);
    w_local_get(b, 3); w_i32_const(b, 2); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_local_get(b, 3); w_i32_const(b, 2); w_i32_sub(b); w_local_set(b, 6); w_end(b);
}

fn w_array_delete(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: i64) {
    w_local_get(b, 1); w_local_get(b, key); w_call(b, rt.fn_prop_del); w_i64_const(b, JS_FALSE); w_i64_eq(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot delete array property"); w_end(b);
}

fn w_array_read_present(b: u8[>..]&, rt: const RtPlan&, key: i64, item: i64) {
    w_local_get(b, key); w_local_get(b, 1); w_call(b, rt.fn_in); w_i64_const(b, JS_TRUE); w_i64_eq(b);
    w_if(b, WT_I64); w_local_get(b, 1); w_local_get(b, key); w_call(b, rt.fn_prop_get);
    w_else(b); w_i64_const(b, JS_HOLE); w_end(b); w_local_set(b, item);
}

fn w_array_write(b: u8[>..]&, rt: const RtPlan&, key: i64, item: i64) {
    w_local_get(b, 1); w_local_get(b, key); w_local_get(b, item); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
}

fn emit_array_reverse(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_ARR_REVERSE);
        w_block(b, WT_VOID);
            w_dense_edit(b, rt, 1, 9, 8);
            w_local_get(b, 9); w_i32_load(b, 32); w_local_set(b, 5);
            w_item_address(b, 9, 8); w_i32_const(b, 8); w_i32_sub(b); w_local_set(b, 6);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_s(b); w_br_if(b, 1);
                w_local_get(b, 5); w_i64_load(b, 0); w_local_set(b, 15);
                w_local_get(b, 5); w_local_get(b, 6); w_i64_load(b, 0); w_i64_store(b, 0);
                w_local_get(b, 6); w_local_get(b, 15); w_i64_store(b, 0);
                big_step(b, 5, 8); big_step(b, 6, -8); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 1); w_return(b);
        w_end(b);
        w_array_receiver(b, wm, rt, m);
        w_f64_const(b, 0.0); w_local_set(b, 22);
        w_local_get(b, 21); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 23);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 22); w_local_get(b, 23); w_f64_ge(b); w_br_if(b, 1);
            w_local_get(b, 22); w_call(b, rt.fn_box_f64); w_local_set(b, 15);
            w_local_get(b, 23); w_call(b, rt.fn_box_f64); w_local_set(b, 16);
            w_array_read_present(b, rt, 15, 17);
            w_array_read_present(b, rt, 16, 18);
            w_local_get(b, 18); w_i64_const(b, JS_HOLE); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 17); w_i64_const(b, JS_HOLE); w_i64_ne(b);
                w_if(b, WT_VOID); w_array_delete(b, wm, rt, m, 15); w_array_write(b, rt, 16, 17); w_end(b);
            w_else(b);
                w_array_write(b, rt, 15, 18);
                w_local_get(b, 17); w_i64_const(b, JS_HOLE); w_i64_eq(b);
                w_if(b, WT_VOID); w_array_delete(b, wm, rt, m, 16); w_else(b); w_array_write(b, rt, 16, 17); w_end(b);
            w_end(b);
            w_local_get(b, 22); w_f64_const(b, 1.0); w_f64_add(b); w_local_set(b, 22);
            w_local_get(b, 23); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 23); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 1); w_return(b);
    w_end(b);
}

// Push, pop, shift and unshift are edits at the ends. Like splice they
// move the suffix in the direction that avoids overwriting unread items.
// Only splice creates an array of removed elements and observes species.
fn emit_array_mutations(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 0); w_i32_const(b, BI_ARR_PUSH); w_i32_sub(b); w_i32_const(b, 3); w_i32_le_u(b);
    w_array_method(b, BI_ARR_SPLICE); w_i32_or(b);
    w_if(b, WT_VOID);
    emit_dense_ends(b, rt);
    w_array_receiver(b, wm, rt, m);
    w_i64_const(b, JS_UNDEF); w_local_set(b, 19);
    w_i32_const(b, 0); w_local_set(b, 6);
    w_bi_case(b, BI_ARR_SPLICE);
        w_splice_arguments(b, rt);
    w_else(b);
        w_f64_const(b, 0.0); w_local_set(b, 22);
        w_f64_const(b, 0.0); w_local_set(b, 23);
        w_array_method(b, BI_ARR_PUSH); w_array_method(b, BI_ARR_UNSHIFT); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_local_set(b, 6);
            w_bi_case(b, BI_ARR_PUSH); w_local_get(b, 21); w_local_set(b, 22); w_end(b);
        w_else(b);
            w_local_get(b, 8); w_if(b, WT_VOID);
                w_f64_const(b, 1.0); w_local_set(b, 23);
                w_bi_case(b, BI_ARR_POP);
                    w_local_get(b, 21); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 22);
                w_end(b);
                w_local_get(b, 1); w_local_get(b, 22); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_prop_get); w_local_set(b, 19);
            w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 21); w_local_get(b, 23); w_f64_sub(b); w_local_get(b, 6); w_f64_convert_i32_u(b); w_f64_add(b);
    w_call(b, rt.fn_box_f64); w_local_tee(b, 18); w_f64_reinterpret_i64(b); w_f64_const(b, 9007199254740991.0); w_f64_gt(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Array length exceeds safe integer range"); w_end(b);
    w_bi_case(b, BI_ARR_SPLICE);
        w_local_get(b, 21); w_i64_reinterpret_f64(b); w_local_set(b, 16);
        w_local_get(b, 22); w_i64_reinterpret_f64(b); w_local_set(b, 17);
        w_dense_source(b, rt);
        w_local_get(b, 23); w_local_set(b, 21);
        w_array_species(b, rt, 13);
        w_local_get(b, 16); w_f64_reinterpret_i64(b); w_local_set(b, 21);
        w_local_get(b, 17); w_f64_reinterpret_i64(b); w_local_set(b, 22);
        w_local_get(b, 23); w_i32_trunc_sat_f64_u(b); w_local_set(b, 7);
        w_block(b, WT_VOID);
            w_local_get(b, 22); w_i32_trunc_sat_f64_u(b); w_local_set(b, 10);
            w_local_get(b, 8); w_local_get(b, 6); w_i32_add(b); w_i32_const(b, 268435455); w_i32_gt_u(b); w_br_if(b, 0);
            w_dense_result(b, rt);
            // 5 first item after the deleted ones, 7 its new place, 8 the
            // number of items there, 11 the new length.
            w_local_get(b, 10); w_local_get(b, 7); w_i32_add(b); w_local_set(b, 5);
            w_local_get(b, 8); w_local_get(b, 7); w_i32_sub(b); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 11);
            w_local_get(b, 8); w_local_get(b, 5); w_i32_sub(b); w_local_set(b, 8);
            w_local_get(b, 11); w_if(b, WT_VOID); w_local_get(b, 9); w_local_get(b, 11); w_i32_const(b, 1); w_i32_sub(b); w_call(b, rt.fn_arr_room); w_end(b);
            w_local_get(b, 7); w_local_get(b, 6); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_local_get(b, 10); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 7);
                w_item_address(b, 9, 7); w_item_address(b, 9, 5);
                w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
            w_end(b);
            w_local_get(b, 6);
            w_if(b, WT_VOID);
                w_item_address(b, 9, 10); w_local_get(b, 2); w_i32_const(b, 16); w_i32_add(b);
                w_local_get(b, 6); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
            w_end(b);
            w_local_get(b, 9); w_local_get(b, 11); w_i32_store(b, 24);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 7); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 22); w_local_get(b, 5); w_f64_convert_i32_u(b); w_f64_add(b); w_call(b, rt.fn_box_f64); w_local_set(b, 15);
            w_array_read_present(b, rt, 15, 20);
            w_local_get(b, 20); w_i64_const(b, JS_HOLE); w_i64_ne(b);
            w_if(b, WT_VOID); w_array_result_item(b, rt, 5, 20); w_end(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_array_set_length(b, wm, rt, m, 19, 7);
    w_end(b);
    // 17 tracks the suffix offset. 21, 22 and 23 retain the old
    // length, start and delete count even across accessor calls.
    w_local_get(b, 23); w_local_get(b, 6); w_f64_convert_i32_u(b); w_f64_ne(b);
    w_if(b, WT_VOID);
        w_local_get(b, 21); w_local_get(b, 22); w_f64_sub(b); w_local_get(b, 23); w_f64_sub(b);
        w_i64_trunc_sat_f64_s(b); w_local_set(b, 17);
        w_local_get(b, 23); w_local_get(b, 6); w_f64_convert_i32_u(b); w_f64_gt(b); w_local_tee(b, 9);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_local_set(b, 18);
        w_else(b); w_local_get(b, 17); w_i64_const(b, 1); w_i64_sub(b); w_local_set(b, 18); w_end(b);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 17); w_i64_eqz(b); w_br_if(b, 1);
            w_local_get(b, 22); w_local_get(b, 18); w_f64_convert_i64_s(b); w_f64_add(b); w_local_get(b, 23); w_f64_add(b); w_call(b, rt.fn_box_f64); w_local_set(b, 15);
            w_local_get(b, 22); w_local_get(b, 18); w_f64_convert_i64_s(b); w_f64_add(b); w_local_get(b, 6); w_f64_convert_i32_u(b); w_f64_add(b); w_call(b, rt.fn_box_f64); w_local_set(b, 16);
            w_array_read_present(b, rt, 15, 20);
            w_local_get(b, 20); w_i64_const(b, JS_HOLE); w_i64_eq(b);
            w_if(b, WT_VOID); w_array_delete(b, wm, rt, m, 16);
            w_else(b); w_array_write(b, rt, 16, 20); w_end(b);
            w_local_get(b, 18); w_i64_const(b, 1); w_i64_const(b, -1); w_local_get(b, 9); w_select(b); w_i64_add(b); w_local_set(b, 18);
            w_local_get(b, 17); w_i64_const(b, 1); w_i64_sub(b); w_local_set(b, 17); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 21); w_i64_trunc_sat_f64_s(b); w_local_set(b, 17);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 17); w_f64_convert_i64_s(b);
            w_local_get(b, 21); w_local_get(b, 23); w_f64_sub(b); w_local_get(b, 6); w_f64_convert_i32_u(b); w_f64_add(b);
            w_f64_le(b); w_br_if(b, 1);
            w_local_get(b, 17); w_i64_const(b, 1); w_i64_sub(b); w_local_tee(b, 17);
            w_f64_convert_i64_s(b); w_call(b, rt.fn_box_f64); w_local_set(b, 15);
            w_array_delete(b, wm, rt, m, 15); w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 22); w_local_get(b, 5); w_f64_convert_i32_u(b); w_f64_add(b); w_call(b, rt.fn_box_f64); w_local_set(b, 15);
        w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 6); w_i32_sub(b); w_local_get(b, 5); w_i32_add(b);
        w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0); w_local_set(b, 20);
        w_array_write(b, rt, 15, 20);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 21); w_local_get(b, 23); w_f64_sub(b); w_local_get(b, 6); w_f64_convert_i32_u(b); w_f64_add(b);
    w_call(b, rt.fn_box_f64); w_local_set(b, 18);
    w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_local_set(b, 15);
    w_array_write(b, rt, 15, 18);
    w_array_method(b, BI_ARR_PUSH); w_array_method(b, BI_ARR_UNSHIFT); w_i32_or(b);
    w_if(b, WT_I64); w_local_get(b, 18); w_else(b); w_local_get(b, 19); w_end(b); w_return(b);
    w_end(b);
}

// FlattenIntoArray visits each nested array before reading the next source
// element. Keep parent frames in linear memory and reuse them across siblings.
// 5 parent, 6 target index, 7 spare frames, 21 length, 22 depth, 23 index.
fn emit_array_flatten(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_array_method(b, BI_ARR_FLAT); w_array_method(b, BI_ARR_FLAT_MAP); w_i32_or(b);
    w_if(b, WT_VOID);
    w_array_receiver(b, wm, rt, m);
    w_bi_arg(b, 0); w_local_set(b, 17);
    w_bi_arg(b, 1); w_local_set(b, 16);
    w_f64_const(b, 1.0); w_local_set(b, 23);
    w_bi_case(b, BI_ARR_FLAT_MAP);
        w_has_tag_local(b, 17, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a mapping function"); w_end(b);
    w_else(b);
        w_local_get(b, 17); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID); w_local_get(b, 17); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_set(b, 23); w_end(b);
    w_end(b);
    w_array_species(b, rt, -1);
    w_local_get(b, 23); w_local_set(b, 22);
    w_f64_const(b, 0.0); w_local_set(b, 23);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_i32_const(b, 0); w_local_set(b, 6);
    w_i32_const(b, 0); w_local_set(b, 7);
    w_i32_const(b, 0); w_local_set(b, 13);
    w_loop(b, WT_VOID);
        w_local_get(b, 23); w_local_get(b, 21); w_f64_ge(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
            w_local_get(b, 5); w_i64_load(b, 8); w_local_set(b, 1);
            for k in 3 { w_local_get(b, 5); w_f64_load(b, 16 + 8 * k); w_local_set(b, 21 + k); }
            w_local_get(b, 5); w_i32_load(b, 0); w_local_set(b, 9);
            w_local_get(b, 5); w_local_get(b, 7); w_i32_store(b, 0);
            w_local_get(b, 5); w_local_set(b, 7);
            w_local_get(b, 9); w_local_set(b, 5);
            w_br(b, 1);
        w_end(b);
        w_local_get(b, 23); w_call(b, rt.fn_box_f64); w_local_tee(b, 15);
        w_local_get(b, 1); w_call(b, rt.fn_in); w_i64_const(b, JS_TRUE); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 15); w_call(b, rt.fn_prop_get); w_local_set(b, 20);
            w_array_method(b, BI_ARR_FLAT_MAP); w_local_get(b, 5); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID); w_indexed_callback(b, rt, false, false); w_local_get(b, 15); w_local_set(b, 20); w_end(b);
            w_local_get(b, 22); w_f64_const(b, 0.0); w_f64_gt(b);
            w_if(b, WT_VOID);
                w_builtin_one(b, rt, BI_ARR_IS_ARRAY, 20, 11); w_i64_const(b, JS_TRUE); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 7);
                    w_if(b, WT_VOID);
                        w_local_get(b, 7); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 7);
                    w_else(b); w_i32_const(b, 40); w_call(b, rt.fn_alloc); w_local_set(b, 9); w_end(b);
                    w_local_get(b, 9); w_local_get(b, 5); w_i32_store(b, 0);
                    w_local_get(b, 9); w_local_get(b, 1); w_i64_store(b, 8);
                    w_local_get(b, 23); w_f64_const(b, 1.0); w_f64_add(b); w_local_set(b, 23);
                    for k in 3 { w_local_get(b, 9); w_local_get(b, 21 + k); w_f64_store(b, 16 + 8 * k); }
                    w_local_get(b, 9); w_local_set(b, 5);
                    w_local_get(b, 20); w_local_set(b, 1);
                    w_array_receiver(b, wm, rt, m);
                    w_local_get(b, 22); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 22);
                    w_f64_const(b, 0.0); w_local_set(b, 23);
                    w_br(b, 3);
                w_end(b);
            w_end(b);
            w_array_result_item(b, rt, 6, 20);
            w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6);
        w_end(b);
        w_local_get(b, 23); w_f64_const(b, 1.0); w_f64_add(b); w_local_set(b, 23);
        w_br(b, 0);
    w_end(b);
    w_end(b);
}
