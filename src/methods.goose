// The second look at a method call whose site has just seen other objects.
//
// A site that reads a method keeps {flags and layout i64 @0, property @8,
// uses @12, prototype @16, epoch @20, slot @24}, see emit_method_cache. A call
// adds the function @28 that it may enter. The table that cached writes share
// has the same for more layouts, with the site at 24. Functions that
// are fields of the receiver are only there: METHOD_OWN is their prototype and
// the property is an offset.
import std;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_shape;
import fields;

const METHOD_FN: i64 = 28;
const METHOD_OWN: i64 = -1;
const METHOD_SPECIAL: i64 = PDF_ACCESSOR | PDF_DELETED | PDF_ARGUMENTS | PDF_CALLER | PDF_LAZY | PDF_MAPPED;

fn w_method_slot(b: u8[>..]&, rt: const RtPlan&, shape: i64, site: i64, object: i64) {
    w_local_get(b, shape); w_local_get(b, site); w_i32_xor(b); w_local_get(b, object); w_i32_load(b, 4); w_i32_xor(b);
    w_i32_const(b, -1640531527); w_i32_mul(b); w_i32_const(b, 32 - SET_CACHE_BITS); w_i32_shr_u(b);
    w_i32_const(b, 5); w_i32_shl(b); w_i32_const(b, rt.read_cache + READ_CACHE_BYTES); w_i32_add(b);
}

// (receiver, site) -> the function that a call may enter, or 0.
fn method_find(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_method_find >= 0 { return rt.fn_method_find; }
    let params: u8[2] = [WT_I64, WT_I32];
    let result: u8[1] = [WT_I64];
    rt.fn_method_find = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    var b: u8[>..] = [];
    // 2 object, 3 layout, 4 entry, 5 property; 6 function
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 2); w_i32_load(b, 24); w_local_set(b, 3);
        w_method_slot(b, rt, 3, 1, 2); w_local_tee(b, 4); w_i32_load(b, 24); w_local_get(b, 1); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 4); w_i32_load(b, 4); w_local_get(b, 3); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 4); w_i32_load(b, 16); w_i32_const(b, METHOD_OWN); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 4); w_i32_load(b, 8); w_i32_add(b); w_i64_load(b, 0); w_local_set(b, 6);
        w_else(b);
            w_local_get(b, 4); w_i32_load(b, 16); w_local_get(b, 2); w_i32_load(b, 4); w_i32_ne(b); w_br_if(b, 1);
            w_local_get(b, 4); w_i32_load(b, 8); w_local_tee(b, 5); w_i32_load(b, PROP_FLAGS); w_i32_const(b, METHOD_SPECIAL); w_i32_and(b); w_br_if(b, 1);
            w_local_get(b, 5); w_i64_load(b, 8); w_local_set(b, 6);
        w_end(b);
        w_local_get(b, 4); w_i32_load(b, 20); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 6); w_local_get(b, 4); w_i64_load32_u(b, METHOD_FN); w_i64_const(b, TAG_FN); w_i64_or(b); w_i64_ne(b); w_br_if(b, 0);
        w_local_get(b, 6); w_return(b);
    w_end(b);
    w_i64_const(b, 0);
    wm_set_func_body(wm, rt.fn_method_find, 4, 1, 0, b[..]);
    return rt.fn_method_find;
}

// (receiver, name, site, function): remember that calls may enter this function.
fn method_note(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_method_note >= 0 { return rt.fn_method_note; }
    let params: u8[4] = [WT_I64, WT_I64, WT_I32, WT_I32];
    rt.fn_method_note = wm_reserve_func(wm, wm_add_type(wm, params[..], []));
    var b: u8[>..] = [];
    // 4 object, 5 layout, 6 entry, 7 property, 8 prototype
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 4); w_i32_load(b, 0); w_br_if(b, 0);
        w_local_get(b, 4); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_br_if(b, 0);
        w_exact_shape(b, 4, 5); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 5); w_global_get(b, rt.g_gc_end); w_i32_ge_u(b); w_br_if(b, 0);
        // The site describes this object: the next call needs no second look.
        w_local_get(b, 2); w_i64_load(b, 0); w_local_get(b, 4); w_i64_load(b, 20); w_i64_eq(b);
        w_local_get(b, 2); w_i32_load(b, 16); w_local_get(b, 4); w_i32_load(b, 4); w_i32_eq(b); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 2); w_local_get(b, 3); w_i32_store(b, METHOD_FN); w_return(b); w_end(b);
        w_local_get(b, 4); w_local_get(b, 1); w_call(b, rt.fn_record_slot); w_local_tee(b, 7);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_local_get(b, 4); w_i32_sub(b); w_local_set(b, 7); w_i32_const(b, METHOD_OWN); w_local_set(b, 8);
        w_else(b);
            w_local_get(b, 4); w_i32_load(b, 4); w_local_tee(b, 8); w_local_get(b, 1); w_call(b, rt.fn_chain_lookup); w_local_tee(b, 7);
            w_i32_const(b, 1); w_i32_le_u(b); w_br_if(b, 1);
            w_local_get(b, 7); w_i32_load(b, PROP_FLAGS); w_i32_const(b, METHOD_SPECIAL); w_i32_and(b); w_br_if(b, 1);
        w_end(b);
        w_method_slot(b, rt, 5, 2, 4); w_local_tee(b, 6); w_expected_shape(b, 5); w_i64_store(b, 0);
        w_local_get(b, 6); w_local_get(b, 7); w_i32_store(b, 8);
        w_local_get(b, 6); w_local_get(b, 8); w_i32_store(b, 16);
        w_local_get(b, 6); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_store(b, 20);
        w_local_get(b, 6); w_local_get(b, 2); w_i32_store(b, 24);
        w_local_get(b, 6); w_local_get(b, 3); w_i32_store(b, METHOD_FN);
    w_end(b);
    wm_set_func_body(wm, rt.fn_method_note, 5, 0, 0, b[..]);
    return rt.fn_method_note;
}
