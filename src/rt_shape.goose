// Shared layouts for objects that grow one property at a time.
import std;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import invoke;

// Constructor instances and empty literals start with an empty root shape.
// Appending a name that the program spells out moves the object to a child
// shape, so all objects built the same way share one key list. Shapes live
// in static memory: {child @-8, root @-4, count @0, key check @4, keys @8}.
// Shapes in the arena also have {sibling @-12}. A root keeps the number of
// value slots to reserve at -4 instead, learned from earlier objects.
const SHAPE_ARENA_BYTES: i64 = 65536;
const SHAPE_MAX_FIELDS: i64 = 32;
const SHAPE_ROOT_BYTES: i64 = 16;
// {next free byte, epoch}, both relative to zeroed memory.
const SHAPE_STATE_BYTES: i64 = 8;

// Property writes: {flags and shape i64 @0, value offset @8, new shape @12
// or 0 to overwrite, prototype @16, epoch @20}. Method reads: {flags and
// shape i64 @0, property entry @8, prototype @16, epoch @20, slot @24}.
const IC_WIDE_SIZE: i64 = 2 * IC_ENTRY_SIZE;
const METHOD_SHAPES: i64 = 4;
const TEXT_FIELD_MIN: i64 = 256;

fn rt_shape_root(rt: RtPlan&) -> i64 {
    let root = rt_align8(rt.data_end) + 8;
    rt.data_end = root + 8;
    return root;
}

// A cached lookup of a missing name stays valid until some object on its
// prototype chain gains a property or a new prototype.
fn w_shape_epoch(b: u8[>..]&, rt: const RtPlan&) {
    w_i32_const(b, rt.shape_state); w_i32_const(b, rt.shape_state); w_i32_load(b, 4);
    w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 4);
}

fn w_exact_shape(b: u8[>..]&, ptr: i64, shape: i64) {
    w_local_get(b, ptr); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_eq(b);
    w_local_get(b, ptr); w_i32_load(b, 24); w_local_tee(b, shape); w_i32_load(b, 0);
    w_local_get(b, ptr); w_i32_load(b, 12); w_i32_eq(b); w_i32_and(b);
}

fn w_expected_shape(b: u8[>..]&, shape: i64) {
    w_local_get(b, shape); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b);
    w_i64_const(b, OF_RECORD); w_i64_or(b);
}

fn emit_shapes(wm: WasmModule&, rt: const RtPlan&) {
    if rt.fn_shape_append < 0 { return; }
    {
        // (object, key) -> true, false, or undefined when only the full
        // operator can tell. Never turns a compact object into a table.
        var b: u8[>..] = [];
        w_block(b, WT_VOID);
            w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_const(b, rt.data_end); w_i32_ge_u(b); w_br_if(b, 0);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load8_u(b, 8); w_local_tee(b, 2); w_i32_const(b, 48); w_i32_sub(b); w_i32_const(b, 10); w_i32_lt_u(b); w_br_if(b, 0);
            // Typed arrays own "NaN", "Infinity" and negative numbers.
            for first in [45, 73, 78] { w_local_get(b, 2); w_i32_const(b, first); w_i32_eq(b); w_br_if(b, 0); }
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_eqz(b); w_br_if(b, 0);
            // An array keeps its length elsewhere.
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i64_load(b, 8); w_i64_const(b, 16); w_i64_shl(b);
            w_i64_const(b, 0x6874676E656C0000); w_i64_eq(b); w_br_if(b, 0);
            w_read_cache(b, rt, 2, 3, 4, 5, READ_HAS);
        w_end(b);
        w_i64_const(b, JS_UNDEF);
        wm_set_func_body(wm, rt.fn_has_cached, 3, 1, 0, b[..]);
    }
    emit_getter_call(wm, rt);
    emit_new_shaped(wm, rt);
    emit_shape_append(wm, rt);
    emit_chain_lookup(wm, rt);
    emit_set_cache(wm, rt);
    emit_method_cache(wm, rt);
    emit_text_fields(wm, rt);
}

// (getter or undefined, receiver) -> value. Sizes are fields of the receiver.
fn emit_getter_call(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 2 function, 3 builtin, 4 receiver
    w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    if rt.entries {
        // Most getters are compiled code without parameters.
        w_block(b, WT_VOID);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load8_u(b, FN_ENTRY); w_i32_const(b, 1); w_i32_ne(b); w_br_if(b, 0);
            w_entry_guard(b, rt, 2, 0);
            w_record_call(b, rt, 2, 3, 0, 0);
            w_local_get(b, 2); w_i32_load(b, 28); w_local_get(b, 1);
            w_local_get(b, 2); w_i32_load(b, 24); w_return_call_indirect(b, rt.ty_entries[0], 0);
        w_end(b);
    }
    w_block(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 36); w_local_tee(b, 3); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
        w_has_tag_local(b, 1, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 4);
        w_local_get(b, 3); w_i32_const(b, BI_TARR_LENGTH); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_ne(b); w_br_if(b, 1);
            w_local_get(b, 4); w_call(b, rt.fn_typed_length); w_local_tee(b, 3);
            // Out of bounds views report zero.
            w_i32_const(b, 0); w_local_get(b, 3); w_i32_const(b, 0); w_i32_ge_s(b); w_select(b);
            w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
        w_end(b);
        for i in 2 {
            w_local_get(b, 3); w_i32_const(b, if i == 0 { BI_MAP_SIZE } else { BI_SET_SIZE }); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_i32_load(b, 0); w_i32_const(b, if i == 0 { OK_MAP } else { OK_SET }); w_i32_ne(b); w_br_if(b, 1);
                w_local_get(b, 4); w_i32_load(b, 36); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
            w_end(b);
        }
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF);
    w_return_call(b, rt.fn_call);
    wm_set_func_body(wm, rt.fn_getter_call, 3, 0, 0, b[..]);
}

// (prototype, root) -> object with the learned number of value slots.
fn emit_new_shaped(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 2 capacity, 3 pointer, 4 block size, 5 and 6 scratch
    w_local_get(b, 1); w_i32_const(b, 4); w_i32_sub(b); w_i32_load(b, 0); w_local_tee(b, 2);
    w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, RECORD_VALUE_OFFSET + 8); w_i32_add(b); w_local_set(b, 4);
    w_block(b, WT_VOID);
        if rt.gc_idx > 0 {
            w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, 3); w_i32_sub(b);
            w_local_get(b, 4); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 4); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
                w_local_get(b, 3); w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                w_gc_idx_range(b, rt, 3, 4, 5, 6);
                shape_step(b, 3, 8);
                w_global_get(b, rt.g_run_dirty);
                w_if(b, WT_VOID);
                    w_local_get(b, 2); w_local_set(b, 5);
                    w_local_get(b, 3); w_local_set(b, 6);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, 5); w_i32_eqz(b); w_br_if(b, 1);
                        w_local_get(b, 6); w_i64_const(b, 0); w_i64_store(b, RECORD_VALUE_OFFSET);
                        shape_step(b, 6, 8); shape_step(b, 5, -1); w_br(b, 0);
                    w_end(b); w_end(b);
                w_end(b);
                w_br(b, 1);
            w_end(b);
        }
        w_local_get(b, 4); w_i32_const(b, 8); w_i32_sub(b); w_call(b, rt.fn_alloc); w_local_set(b, 3);
    w_end(b);
    w_local_get(b, 3); w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_store(b, 0);
    w_local_get(b, 3); w_i64_const(b, 0); w_i64_store(b, 8);
    w_local_get(b, 3); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, OF_RECORD << 32); w_i64_or(b); w_i64_store(b, 16);
    w_local_get(b, 3); w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_store(b, 24);
    var off: i64 = 32;
    while off < RECORD_VALUE_OFFSET { w_local_get(b, 3); w_i64_const(b, 0); w_i64_store(b, off); off += 8; }
    w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_new_shaped, 5, 0, 0, b[..]);
}

fn shape_step(b: u8[>..]&, local: i64, delta: i64) {
    w_local_get(b, local); w_i32_const(b, delta); w_i32_add(b); w_local_set(b, local);
}

// (object, absent key, value) -> 1 when the object moved to a child shape.
// The caller has checked for a compact extensible object.
fn emit_shape_append(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 3 shape, 4 count, 5 child, 6 root, 7 scratch
    w_local_get(b, 0); w_i32_load(b, 12); w_local_set(b, 4);
    w_local_get(b, 0); w_i32_load(b, 24); w_local_tee(b, 3); w_i32_const(b, rt.data_end); w_i32_ge_u(b);
    // Heap keys can be freed, and dictionaries would fill the arena.
    w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_const(b, rt.data_end); w_i32_ge_u(b); w_i32_or(b);
    // Private names are numbers that no class evaluation draws again.
    if rt.fn_define_private >= 0 { w_private_key(b, 1); w_i32_eqz(b); w_i32_and(b); }
    w_i32_or(b);
    w_local_get(b, 4); w_i32_const(b, SHAPE_MAX_FIELDS); w_i32_ge_u(b); w_i32_or(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_block(b, WT_VOID);
        w_local_get(b, 4); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 3); w_local_set(b, 6); w_br(b, 1); w_end(b);
        w_local_get(b, 3); w_i32_const(b, rt.shape_arena); w_i32_sub(b); w_i32_const(b, SHAPE_ARENA_BYTES); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_const(b, 4); w_i32_sub(b); w_i32_load(b, 0); w_local_set(b, 6);
        w_end(b);
    w_end(b);
    w_local_get(b, 4); w_local_get(b, 0); w_i32_load(b, 16); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        // Reserve more slots for the next object from the same place.
        w_local_get(b, 6);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i32_const(b, 1); w_i32_shr_u(b); w_local_get(b, 4); w_i32_add(b);
            w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 7);
            w_i32_const(b, SHAPE_MAX_FIELDS); w_local_get(b, 7); w_i32_const(b, SHAPE_MAX_FIELDS); w_i32_lt_u(b);
            w_select(b); w_local_set(b, 7);
            w_local_get(b, 6); w_i32_const(b, 4); w_i32_sub(b); w_local_tee(b, 6); w_i32_load(b, 0);
            w_local_get(b, 7); w_i32_lt_u(b);
            w_if(b, WT_VOID); w_local_get(b, 6); w_local_get(b, 7); w_i32_store(b, 0); w_end(b);
        w_end(b);
        w_i32_const(b, 0); w_return(b);
    w_end(b);
    w_block(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_sub(b); w_i32_load(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 5); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 8);
            w_local_get(b, 1); w_i64_eq(b); w_br_if(b, 2);
            w_local_get(b, 5); w_i32_const(b, 12); w_i32_sub(b); w_i32_load(b, 0); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        // A child takes 16 bytes ahead of the count and one more key.
        w_i32_const(b, rt.shape_state); w_i32_load(b, 0); w_local_tee(b, 5);
        w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i32_const(b, 32); w_i32_add(b); w_local_tee(b, 7);
        w_i32_const(b, SHAPE_ARENA_BYTES); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
        w_i32_const(b, rt.shape_state); w_local_get(b, 7); w_i32_store(b, 0);
        w_local_get(b, 5); w_i32_const(b, rt.shape_arena + 16); w_i32_add(b); w_local_set(b, 5);
        w_local_get(b, 5); w_i32_const(b, 12); w_i32_sub(b);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_sub(b); w_i32_load(b, 0); w_i32_store(b, 0);
        w_local_get(b, 5); w_i32_const(b, 4); w_i32_sub(b); w_local_get(b, 6); w_i32_store(b, 0);
        w_local_get(b, 5); w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
        shape_offset(b, 5, 8); shape_offset(b, 3, 8); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
        w_local_get(b, 5); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_get(b, 1); w_i64_store(b, 8);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_sub(b); w_local_get(b, 5); w_i32_store(b, 0);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
    w_local_get(b, 2); w_i64_store(b, RECORD_VALUE_OFFSET);
    w_local_get(b, 0); w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 12);
    w_local_get(b, 0); w_local_get(b, 5); w_i32_store(b, 24);
    w_i32_const(b, 1);
    wm_set_func_body(wm, rt.fn_shape_append, 5, 0, 0, b[..]);
}

fn shape_offset(b: u8[>..]&, local: i64, delta: i64) {
    w_local_get(b, local); w_i32_const(b, delta); w_i32_add(b);
}

// (first object, key) -> property entry, 0 when no object on the chain has
// the key, or 1 when an exotic object makes the answer unusable. Marks the
// chain, so that later additions to it move the epoch.
fn emit_chain_lookup(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 0); w_i32_eqz(b); w_br_if(b, 1);
        w_named_kind(b, 0); w_i32_eqz(b); w_if(b, WT_VOID); w_i32_const(b, 1); w_return(b); w_end(b);
        // An array on the chain of a typed array has its "length" elsewhere.
        w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_eq(b);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_i64_load(b, 0); w_i32_wrap_i64(b); w_i32_const(b, 6); w_i32_eq(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i64_load(b, 8); w_i64_const(b, 16); w_i64_shl(b);
            w_i64_const(b, 0x6874676E656C0000); w_i64_eq(b); w_if(b, WT_VOID); w_i32_const(b, 1); w_return(b); w_end(b);
        w_end(b);
        w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_set(b, 2);
        w_local_get(b, 0); w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_CHAIN); w_i32_or(b); w_i32_store(b, 20);
        w_local_get(b, 2); w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
        w_local_get(b, 0); w_i32_load(b, 4); w_local_set(b, 0); w_br(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_chain_lookup, 1, 0, 0, b[..]);
}

// Kinds whose named properties follow the ordinary rules. Names here are
// never indices or "length", and never numeric strings such as "NaN", which
// typed arrays keep for themselves (rt_cached_name).
const NAMED_KINDS: i64 = (1 << OK_TARR) | (1 << OK_ABUF) | (1 << OK_DVIEW) | (1 << OK_ORD) | (1 << OK_ARR) | (1 << OK_FN) | (1 << OK_ERR) | (1 << OK_MAP) | (1 << OK_SET) |
    (1 << OK_REGEXP) | (1 << OK_DATE) | (1 << OK_PROMISE) | (1 << OK_ARRAY_ITER) | (1 << OK_GENERATOR) | (1 << OK_MAP_ITER) |
    (1 << OK_SET_ITER) | (1 << OK_STRING_ITER) | (1 << OK_WEAK_MAP) | (1 << OK_WEAK_SET);

fn rt_cached_name(key: const u8[:]) -> bool {
    return key.len > 0 && (key[0] < '0' || key[0] > '9') && key[0] != '-' && key != "NaN" && key != "Infinity";
}

fn w_named_kind(b: u8[>..]&, ptr: i64) {
    w_local_get(b, ptr); w_i32_load(b, 0); w_i32_const(b, 32); w_i32_lt_u(b);
    w_i32_const(b, NAMED_KINDS); w_local_get(b, ptr); w_i32_load(b, 0); w_i32_shr_u(b); w_i32_and(b);
}

// Identify the own properties of object `ptr` without looking at them: the
// key list of a compact object, else the table and its count, because tables
// only grow. Then select a slot for the name in local 1.
fn w_read_slot(b: u8[>..]&, rt: const RtPlan&, ptr: i64, layout: i64, slot: i64) {
    w_local_get(b, ptr); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
    w_if(b, WT_I64); w_local_get(b, ptr); w_i64_load(b, 20);
    w_else(b);
        // A function that has not built its table yet also looks empty.
        w_local_get(b, ptr); w_i64_load(b, 8); w_local_get(b, ptr); w_i32_load(b, 20); w_i32_const(b, OF_LAZY_FN); w_i32_and(b);
        w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_xor(b);
    w_end(b);
    w_local_tee(b, layout); w_i32_wrap_i64(b); w_local_get(b, layout); w_i64_const(b, 32); w_i64_shr_u(b); w_i32_wrap_i64(b); w_i32_xor(b);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_xor(b);
    w_i32_const(b, -1640531527); w_i32_mul(b); w_i32_const(b, 32 - READ_CACHE_BITS); w_i32_shr_u(b);
    w_i32_const(b, 5); w_i32_shl(b); w_i32_const(b, rt.read_cache); w_i32_add(b); w_local_set(b, slot);
}

// Local 0 receiver, 1 static name. Return the value when the receiver and its
// prototypes are ordinary, else fall through. Without an entry find the
// property once and remember where it was, or that it is missing. With an
// inline cache at local 2, describe compact receivers there too. READ_HAS
// answers the `in` operator instead.
const READ_GET: i64 = 0;
const READ_INLINE: i64 = 1;
const READ_HAS: i64 = 2;

// Give `id` a small body without a frame that answers what the read cache
// knows, and return the function for all other reads with these parameters.
fn split_read(wm: WasmModule&, rt: const RtPlan&, id: i64, params: i64, mode: i64) -> i64 {
    let miss = wm_reserve_func(wm, wm.func_types[id - wm.imports.len]);
    let ptr = params;
    let entry = params + 1;
    let slot = params + 2;
    let layout = params + 3;
    let special = PDF_ACCESSOR | PDF_DELETED | PDF_ARGUMENTS | PDF_CALLER | PDF_LAZY | PDF_MAPPED;
    var b: u8[>..] = [];
    w_block(b, WT_VOID);
        w_is_objlike_local(b, 0); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i32_load(b, 0); w_local_tee(b, entry); w_i32_const(b, 32); w_i32_ge_u(b); w_br_if(b, 0);
        w_i32_const(b, NAMED_KINDS); w_local_get(b, entry); w_i32_shr_u(b); w_i32_const(b, 1); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
        w_read_slot(b, rt, ptr, layout, slot);
        w_local_get(b, slot); w_i64_load(b, 0); w_local_get(b, layout); w_i64_ne(b); w_br_if(b, 0);
        w_local_get(b, slot); w_i64_load(b, 8); w_local_get(b, ptr); w_i64_load32_u(b, 4); w_local_get(b, 1); w_i64_const(b, 32); w_i64_shl(b); w_i64_or(b); w_i64_ne(b); w_br_if(b, 0);
        w_local_get(b, slot); w_i32_load(b, 16); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, slot); w_i32_load(b, 24); w_local_set(b, entry);
        w_local_get(b, slot); w_i32_load(b, 20);
        w_if(b, WT_VOID);
            if mode == READ_INLINE {
                w_local_get(b, layout); w_i32_wrap_i64(b); w_i32_const(b, OF_RECORD); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 2); w_local_get(b, layout); w_i64_store(b, 0);
                    w_local_get(b, 2); w_local_get(b, entry); w_i32_store(b, 8);
                w_end(b);
            }
            w_local_get(b, ptr); w_local_get(b, entry); w_i32_add(b); w_i64_load(b, 0);
            if rt.fn_text_slot >= 0 { w_local_tee(b, layout); w_marked_text(b); w_br_if(b, 1); w_local_get(b, layout); }
            w_return(b);
        w_end(b);
        w_local_get(b, entry); w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        w_local_get(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, special); w_i32_and(b); w_local_tee(b, slot);
        w_if(b, WT_VOID);
            w_local_get(b, slot); w_i32_const(b, PDF_ACCESSOR); w_i32_ne(b); w_br_if(b, 1);
            w_local_get(b, entry); w_i64_load(b, 8); w_local_get(b, 0); w_return_call(b, rt.fn_getter_call);
        w_end(b);
        w_local_get(b, entry); w_i64_load(b, 8); w_return(b);
    w_end(b);
    for i in params { w_local_get(b, i); }
    w_return_call(b, miss);
    wm_set_func_body(wm, id, 3, 1, 0, b[..]);
    return miss;
}

fn w_read_cache(b: u8[>..]&, rt: const RtPlan&, ptr: i64, entry: i64, slot: i64, layout: i64, mode: i64) {
    let inline = mode == READ_INLINE;
    let has = mode == READ_HAS;
    let special = PDF_ACCESSOR | PDF_DELETED | PDF_ARGUMENTS | PDF_CALLER | PDF_LAZY | PDF_MAPPED;
    let absent = if has { JS_FALSE } else { JS_UNDEF };
    w_block(b, WT_VOID);
        w_is_objlike_local(b, 0);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_drop(b);
            w_named_kind(b, ptr); w_i32_eqz(b); w_br_if(b, 1);
        w_else(b);
            w_has_tag_local(b, 0, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
            if has { w_br(b, 1); }
            w_global_get(b, rt.g_str_proto); w_local_set(b, ptr);
        w_end(b);
        w_read_slot(b, rt, ptr, layout, slot);
        w_local_get(b, slot); w_i64_load(b, 0); w_local_get(b, layout); w_i64_eq(b);
        // The prototype and the name.
        w_local_get(b, slot); w_i64_load(b, 8); w_local_get(b, ptr); w_i64_load32_u(b, 4); w_local_get(b, 1); w_i64_const(b, 32); w_i64_shl(b); w_i64_or(b); w_i64_eq(b); w_i32_and(b);
        w_local_get(b, slot); w_i32_load(b, 16); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_eq(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, slot); w_i32_load(b, 24); w_local_set(b, entry);
            w_local_get(b, slot); w_i32_load(b, 20);
            w_if(b, WT_VOID);
                if inline {
                    w_local_get(b, layout); w_i32_wrap_i64(b); w_i32_const(b, OF_RECORD); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 2); w_local_get(b, layout); w_i64_store(b, 0);
                        w_local_get(b, 2); w_local_get(b, entry); w_i32_store(b, 8);
                    w_end(b);
                }
                if has { w_i64_const(b, JS_TRUE); } else { w_local_get(b, ptr); w_local_get(b, entry); w_i32_add(b); w_i64_load(b, 0); }
                if !has && rt.fn_text_slot >= 0 { w_local_tee(b, layout); w_marked_text(b); w_br_if(b, 2); w_local_get(b, layout); }
                w_return(b);
            w_end(b);
            w_local_get(b, entry); w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, absent); w_return(b); w_end(b);
            if has { w_local_get(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_DELETED); w_i32_and(b); w_br_if(b, 1); }
            else {
                w_local_get(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, special); w_i32_and(b); w_local_tee(b, slot);
                w_if(b, WT_VOID);
                    w_local_get(b, slot); w_i32_const(b, PDF_ACCESSOR); w_i32_ne(b); w_br_if(b, 2);
                    w_local_get(b, entry); w_i64_load(b, 8); w_local_get(b, 0); w_return_call(b, rt.fn_getter_call);
                w_end(b);
            }
            if has { w_i64_const(b, JS_TRUE); } else { w_local_get(b, entry); w_i64_load(b, 8); }
            w_return(b);
        w_end(b);
        w_local_get(b, ptr); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, ptr); w_local_get(b, 1); w_call(b, rt.fn_record_slot); w_local_tee(b, entry);
            w_if(b, WT_VOID);
                // An object under construction has fewer values than names.
                w_local_get(b, ptr); w_i32_load(b, 24); w_i32_load(b, 0); w_local_get(b, ptr); w_i32_load(b, 12); w_i32_eq(b);
                w_local_get(b, ptr); w_i32_load(b, 24); w_global_get(b, rt.g_gc_end); w_i32_lt_u(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_read_fill(b, rt, ptr, slot, layout);
                    w_local_get(b, slot); w_i32_const(b, 1); w_i32_store(b, 20);
                    w_local_get(b, slot); w_local_get(b, entry); w_local_get(b, ptr); w_i32_sub(b); w_i32_store(b, 24);
                    if inline {
                        w_local_get(b, layout); w_i32_wrap_i64(b); w_i32_const(b, OF_RECORD); w_i32_eq(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 2); w_local_get(b, layout); w_i64_store(b, 0);
                            w_local_get(b, 2); w_local_get(b, entry); w_local_get(b, ptr); w_i32_sub(b); w_i32_store(b, 8);
                        w_end(b);
                    }
                w_end(b);
                if has { w_i64_const(b, JS_TRUE); } else { w_local_get(b, entry); w_i64_load(b, 0); }
                w_return(b);
            w_end(b);
            w_local_get(b, ptr); w_i32_load(b, 24); w_i32_load(b, 0); w_local_get(b, ptr); w_i32_load(b, 12); w_i32_ne(b);
            w_local_get(b, ptr); w_i32_load(b, 24); w_global_get(b, rt.g_gc_end); w_i32_ge_u(b); w_i32_or(b); w_br_if(b, 1);
        w_else(b);
            w_local_get(b, ptr); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_set(b, entry);
            w_read_slot(b, rt, ptr, layout, slot);
            // Dictionaries that come and go must not push out better entries.
            w_local_get(b, ptr); w_i32_load(b, 8); w_global_get(b, rt.g_gc_end); w_i32_ge_u(b);
            w_local_get(b, slot); w_i64_load(b, 0); w_i64_eqz(b); w_i32_eqz(b); w_i32_and(b); w_br_if(b, 1);
        w_end(b);
        w_local_get(b, entry); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, ptr); w_i32_load(b, 4); w_local_get(b, 1); w_call(b, rt.fn_chain_lookup); w_local_tee(b, entry);
            w_i32_const(b, 1); w_i32_eq(b); w_br_if(b, 1);
        w_end(b);
        w_read_fill(b, rt, ptr, slot, layout);
        w_local_get(b, slot); w_i32_const(b, 0); w_i32_store(b, 20);
        w_local_get(b, slot); w_local_get(b, entry); w_i32_store(b, 24);
        w_local_get(b, entry); w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, absent); w_return(b); w_end(b);
        w_local_get(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, if has { PDF_DELETED } else { special }); w_i32_and(b); w_br_if(b, 0);
        if has { w_i64_const(b, JS_TRUE); } else { w_local_get(b, entry); w_i64_load(b, 8); }
            w_return(b);
    w_end(b);
}

fn w_read_fill(b: u8[>..]&, rt: const RtPlan&, ptr: i64, slot: i64, layout: i64) {
    w_local_get(b, slot); w_local_get(b, layout); w_i64_store(b, 0);
    w_local_get(b, slot); w_local_get(b, ptr); w_i32_load(b, 4); w_i32_store(b, 8);
    w_local_get(b, slot); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_store(b, 12);
    w_local_get(b, slot); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_store(b, 16);
}

// Write through the cache entry at local 5 and return. Leave the block when
// it describes another object. 4 object, 6 new shape, 7 value offset.
// `site` is the address of the entry to fill with one that came from the shared
// table, when the code of the site reads it without a call.
fn w_set_through(b: u8[>..]&, rt: const RtPlan&, site: i64) {
    // An empty entry must not match an object without a shape.
    w_local_get(b, 4); w_i64_load(b, 20);
    w_local_get(b, 5); w_i64_load(b, 0); w_i64_const(b, OF_RECORD); w_i64_or(b); w_i64_ne(b); w_br_if(b, 0);
    w_local_get(b, 5); w_i32_load(b, 8); w_local_set(b, 7);
    w_local_get(b, 5); w_i32_load(b, 12); w_local_tee(b, 6);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_i32_load(b, 4); w_local_get(b, 5); w_i32_load(b, 16); w_i32_ne(b);
        w_local_get(b, 5); w_i32_load(b, 20); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_ne(b); w_i32_or(b);
        w_local_get(b, 7); w_local_get(b, 4); w_i32_load(b, 16); w_i32_const(b, 3); w_i32_shl(b);
        w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b); w_i32_ge_u(b); w_i32_or(b); w_br_if(b, 1);
        w_local_get(b, 4); w_local_get(b, 6); w_i32_store(b, 24);
        w_local_get(b, 4); w_local_get(b, 6); w_i32_load(b, 0); w_i32_store(b, 12);
    if site >= 0 {
        w_else(b);
            w_local_get(b, site); w_i32_const(b, -2); w_i32_and(b); w_local_tee(b, 6); w_local_get(b, 5); w_i64_load(b, 0); w_i64_store(b, 0);
            w_local_get(b, 6); w_local_get(b, 5); w_i64_load(b, 8); w_i64_store(b, 8);
    }
    w_end(b);
    w_local_get(b, 4); w_local_get(b, 7); w_i32_add(b); w_local_get(b, 2); w_i64_store(b, 0);
    w_local_get(b, 2); w_return(b);
}

// (object, key, value, strict): a write of a name that the program contains
// uses the same table as writes with a fixed name. Others go on.
fn w_set_named(b: u8[>..]&, rt: RtPlan&) {
    if rt.fn_set_cached < 0 || rt.ic_base <= 0 { return; }
    let site = rt.ic_base + rt.ic_next * IC_ENTRY_SIZE;
    rt.ic_next += 2;
    w_block(b, WT_VOID);
        w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 4); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_const(b, rt.data_end); w_i32_ge_u(b); w_br_if(b, 0);
        w_local_get(b, 5); w_i32_load8_u(b, 8); w_i32_const(b, '0'); w_i32_sub(b); w_i32_const(b, 10); w_i32_lt_u(b); w_br_if(b, 0);
        w_block(b, WT_VOID);
            w_local_get(b, 4); w_i32_load(b, 24); w_local_set(b, 7);
            w_set_slot(b, rt, 7); w_local_tee(b, 5); w_i32_load(b, 24);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_ne(b); w_br_if(b, 0);
            w_set_through(b, rt, -1);
        w_end(b);
        w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, site); w_local_get(b, 3); w_i32_or(b); w_return_call(b, rt.fn_set_miss);
    w_end(b);
}

// Push the shared entry for a write of the name in local 1 to an object with
// `shape` and the prototype of local 4.
fn w_set_slot(b: u8[>..]&, rt: const RtPlan&, shape: i64) {
    w_local_get(b, shape); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_xor(b); w_local_get(b, 4); w_i32_load(b, 4); w_i32_xor(b);
    w_i32_const(b, -1640531527); w_i32_mul(b); w_i32_const(b, 32 - SET_CACHE_BITS); w_i32_shr_u(b);
    w_i32_const(b, 5); w_i32_shl(b); w_i32_const(b, rt.read_cache + READ_CACHE_BYTES); w_i32_add(b);
}

// Copy the site's new entry at local 5 for the other sites that write this name.
fn w_set_share(b: u8[>..]&, rt: const RtPlan&, shape: i64, slot: i64) {
    w_set_slot(b, rt, shape); w_local_tee(b, slot);
    w_local_get(b, 5); w_i32_const(b, 24); w_memory_copy(b);
    w_local_get(b, slot); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_store(b, 24);
}

// Call `method` of local 0 with the value in local 2 and leave that value.
fn w_call_setter(b: u8[>..]&, rt: const RtPlan&, method: i64, args: i64) {
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, args); w_local_get(b, 2); w_i64_store(b, 0);
    w_local_get(b, args); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, method); w_local_get(b, 0); w_local_get(b, args); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call); w_drop(b);
    w_local_get(b, args); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 2);
}

// (receiver, name, value, cache address with the strict flag in bit 0).
fn emit_set_cache(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 4 object, 5 cache, 6 new shape, 7 value offset
    w_local_get(b, 3); w_i32_const(b, -2); w_i32_and(b); w_local_set(b, 5);
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 4);
        w_block(b, WT_VOID); w_set_through(b, rt, -1); w_end(b);
        // Sites that see several shapes find each of them in the shared table.
        w_local_get(b, 4); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 4); w_i32_load(b, 24); w_local_set(b, 7);
        w_set_slot(b, rt, 7); w_local_tee(b, 5); w_i32_load(b, 24);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_ne(b); w_br_if(b, 0);
        w_set_through(b, rt, 3);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 3); w_return_call(b, rt.fn_set_miss);
    wm_set_func_body(wm, rt.fn_set_cached, 4, 0, 0, b[..]);

    // Perform the ordinary write, then describe what it did. A setter or
    // proxy can run any code, so compare only the states before and after.
    b.clear();
    // 4 object, 5 cache, 6 old shape, 7 new shape, 8 scratch
    w_has_tag_local(b, 0, TAG_OBJ);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 4); w_i32_load(b, 0); w_i32_eqz(b);
        w_local_get(b, 4); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_eq(b); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 4); w_i32_load(b, 24); w_local_set(b, 6); w_end(b);
    w_end(b);
    // A read has found a setter with this name for objects of this layout.
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_named_kind(b, 4); w_i32_eqz(b); w_br_if(b, 0);
        w_read_slot(b, rt, 4, 9, 7);
        w_local_get(b, 7); w_i64_load(b, 0); w_local_get(b, 9); w_i64_ne(b); w_br_if(b, 0);
        w_local_get(b, 7); w_i32_load(b, 8); w_local_get(b, 4); w_i32_load(b, 4); w_i32_ne(b);
        w_local_get(b, 7); w_i32_load(b, 12); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_ne(b); w_i32_or(b);
        w_local_get(b, 7); w_i32_load(b, 16); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_ne(b); w_i32_or(b);
        w_local_get(b, 7); w_i32_load(b, 20); w_i32_or(b); w_br_if(b, 0);
        w_local_get(b, 7); w_i32_load(b, 24); w_local_tee(b, 8); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 8); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_i32_const(b, PDF_ACCESSOR); w_i32_ne(b); w_br_if(b, 0);
        w_load_accessor(b, 8, 1); w_local_set(b, 9);
        w_has_tag_local(b, 9, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
        w_call_setter(b, rt, 9, 8); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, 1); w_i32_and(b);
    w_call(b, rt.fn_prop_set); w_drop(b);
    w_block(b, WT_VOID);
        w_local_get(b, 6); w_i32_eqz(b); w_br_if(b, 0);
        w_exact_shape(b, 4, 7); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_const(b, -2); w_i32_and(b); w_local_set(b, 5);
        w_local_get(b, 6); w_local_get(b, 7); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 1); w_call(b, rt.fn_record_slot); w_local_tee(b, 8); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 5); w_expected_shape(b, 7); w_i64_store(b, 0);
            w_local_get(b, 5); w_local_get(b, 8); w_local_get(b, 4); w_i32_sub(b); w_i32_store(b, 8);
            w_local_get(b, 5); w_i32_const(b, 0); w_i32_store(b, 12);
            w_set_share(b, rt, 7, 8);
            w_br(b, 1);
        w_end(b);
        // Only shared shapes have children. The new one must add this key.
        w_local_get(b, 6); w_i32_const(b, rt.data_end); w_i32_ge_u(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_const(b, 8); w_i32_sub(b); w_i32_load(b, 0); w_local_set(b, 8);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 8); w_i32_eqz(b); w_br_if(b, 2);
            w_local_get(b, 8); w_local_get(b, 7); w_i32_eq(b); w_br_if(b, 1);
            w_local_get(b, 8); w_i32_const(b, 12); w_i32_sub(b); w_i32_load(b, 0); w_local_set(b, 8); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 7); w_local_get(b, 6); w_i32_load(b, 0); w_i32_const(b, 3); w_i32_shl(b); w_local_tee(b, 8); w_i32_add(b);
        w_i64_load(b, 8); w_local_get(b, 1); w_i64_ne(b); w_br_if(b, 0);
        w_local_get(b, 4); w_i32_load(b, 4); w_local_get(b, 1); w_call(b, rt.fn_chain_lookup); w_br_if(b, 0);
        w_local_get(b, 5); w_expected_shape(b, 6); w_i64_store(b, 0);
        w_local_get(b, 5); w_local_get(b, 8); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b); w_i32_store(b, 8);
        w_local_get(b, 5); w_local_get(b, 7); w_i32_store(b, 12);
        w_local_get(b, 5); w_local_get(b, 4); w_i32_load(b, 4); w_i32_store(b, 16);
        w_local_get(b, 5); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_store(b, 20);
        w_set_share(b, rt, 6, 8);
    w_end(b);
    w_local_get(b, 2);
    wm_set_func_body(wm, rt.fn_set_miss, 5, 1, 0, b[..]);
}

// Return the method if the entry in local 2 is for this prototype and these own
// properties. Otherwise leave `depth` blocks.
fn w_builtin_hit(b: u8[>..]&, rt: const RtPlan&, proto: i64, layout: i64, special: i64, depth: i64) {
    w_local_get(b, 2); w_i64_load(b, 0); w_local_get(b, layout); w_i64_ne(b); w_br_if(b, depth);
    w_local_get(b, 2); w_i64_load(b, 16);
    w_local_get(b, proto); w_i64_extend_i32_u(b); w_i32_const(b, rt.shape_state); w_i64_load32_u(b, 4); w_i64_const(b, 32); w_i64_shl(b); w_i64_or(b); w_i64_ne(b); w_br_if(b, depth);
    w_local_get(b, 2); w_i32_load(b, 8); w_i32_load(b, PROP_FLAGS); w_i32_const(b, special); w_i32_and(b); w_br_if(b, depth);
    w_local_get(b, 2); w_i32_load(b, 8); w_i64_load(b, 8); w_return(b);
}

// (receiver, name, cache) -> value, for a name that is about to be called.
// The receiver's shape proves that no own property hides the method. The
// entry is read each time, so replacing the method needs no invalidation.
fn emit_method_cache(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 3 object, 4 entry, 5 shape
    let special = PDF_ACCESSOR | PDF_DELETED | PDF_ARGUMENTS | PDF_CALLER | PDF_LAZY | PDF_MAPPED;
    w_block(b, WT_VOID);
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i64_load(b, 20);
        w_local_get(b, 2); w_i64_load(b, 0); w_i64_const(b, OF_RECORD); w_i64_or(b); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b); w_br_if(b, 2);
            w_named_kind(b, 3); w_i32_eqz(b); w_br_if(b, 2);
            w_table_layout(b, 3, 5, false);
            w_local_get(b, 3); w_i32_load(b, 4); w_local_set(b, 3);
            w_builtin_hit(b, rt, 3, 5, special, 2);
        w_end(b);
        w_local_get(b, 3); w_i32_load(b, 4); w_local_get(b, 2); w_i32_load(b, 16); w_i32_ne(b);
        w_local_get(b, 2); w_i32_load(b, 20); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_ne(b); w_i32_or(b); w_br_if(b, 1);
        w_local_get(b, 2); w_i32_load(b, 8); w_local_tee(b, 4); w_i32_load(b, PROP_FLAGS); w_i32_const(b, special); w_i32_and(b); w_br_if(b, 1);
        w_local_get(b, 4); w_i64_load(b, 8); w_return(b);
    w_end(b);
        w_builtin_layout(b, rt, 3, 5);
        w_builtin_hit(b, rt, 3, 5, special, 0);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_return_call(b, rt.fn_method_miss);
    wm_set_func_body(wm, rt.fn_method_get, 2, 1, 0, b[..]);

    // A site that has seen several shapes keeps its entry, and uses the read
    // cache for the others. It counts at 12 how often the entry was replaced.
    b.clear();
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 2); w_i32_load(b, 12); w_i32_const(b, METHOD_SHAPES); w_i32_ge_u(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_br_if(b, 0);
        w_exact_shape(b, 3, 5); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 3); w_local_get(b, 1); w_call(b, rt.fn_record_slot); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 4); w_local_get(b, 1); w_call(b, rt.fn_chain_lookup); w_local_tee(b, 4);
        w_i32_const(b, 1); w_i32_le_u(b); w_br_if(b, 0);
        w_local_get(b, 4); w_i32_load(b, PROP_FLAGS); w_i32_const(b, special); w_i32_and(b); w_br_if(b, 0);
        w_local_get(b, 2); w_expected_shape(b, 5); w_i64_store(b, 0);
        w_local_get(b, 2); w_local_get(b, 4); w_i32_store(b, 8);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_load(b, 4); w_i32_store(b, 16);
        w_local_get(b, 2); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_store(b, 20);
        w_local_get(b, 2); w_local_get(b, 2); w_i32_load(b, 12); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 12);
        w_local_get(b, 4); w_i64_load(b, 8); w_return(b);
    w_end(b);
    w_block(b, WT_VOID);
        w_local_get(b, 2); w_i32_load(b, 12); w_i32_const(b, METHOD_SHAPES); w_i32_ge_u(b); w_br_if(b, 0);
        w_local_get(b, 2); w_local_get(b, 2); w_i32_load(b, 12); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 12);
        w_builtin_layout(b, rt, 3, 6);
        w_has_tag_local(b, 0, TAG_STR); w_is_num_local(b, 0); w_i32_or(b);
        w_if(b, WT_VOID);
            // The prototype holds a text or number itself, so chain_lookup refuses it.
            w_local_get(b, 3); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 4); w_i32_eqz(b); w_br_if(b, 1);
        w_else(b);
            // This may build the table of a function.
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_set(b, 4);
            w_block(b, WT_VOID); w_builtin_layout(b, rt, 3, 6); w_end(b);
            w_local_get(b, 6); w_i64_const(b, TAG_OBJ | RX_FRESH); w_i64_eq(b); w_local_get(b, 4); w_i32_const(b, 0); w_i32_ne(b); w_i32_and(b); w_br_if(b, 1);
        w_end(b);
        w_local_get(b, 4); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 3); w_local_get(b, 1); w_call(b, rt.fn_chain_lookup); w_local_set(b, 4); w_end(b);
        w_local_get(b, 4);
        w_i32_const(b, 1); w_i32_le_u(b); w_br_if(b, 0);
        w_local_get(b, 4); w_i32_load(b, PROP_FLAGS); w_i32_const(b, special); w_i32_and(b); w_br_if(b, 0);
        w_local_get(b, 2); w_local_get(b, 6); w_i64_store(b, 0);
        w_local_get(b, 2); w_local_get(b, 4); w_i32_store(b, 8);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_store(b, 16);
        w_local_get(b, 2); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_store(b, 20);
        w_local_get(b, 4); w_i64_load(b, 8); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 24); w_i32_add(b);
    w_return_call(b, rt.fn_cached_get);
    wm_set_func_body(wm, rt.fn_method_miss, 3, 1, 0, b[..]);
}

const RX_FRESH: i64 = 1 << 32 | 2; // no table starts at address 2

// For a receiver in local 0 that isn't a compact object: its first prototype,
// and a word for its own properties that no compact object has. Leave the
// block for everything else. Tables only grow.
fn w_builtin_layout(b: u8[>..]&, rt: const RtPlan&, proto: i64, layout: i64) {
    w_global_get(b, rt.g_str_proto); w_local_set(b, proto);
    w_has_tag_local(b, 0, TAG_STR); w_i32_eqz(b);
    w_if(b, WT_VOID); w_global_get(b, rt.g_num_proto); w_local_set(b, proto); w_end(b);
    w_has_tag_local(b, 0, TAG_STR); w_is_num_local(b, 0); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, proto); w_i64_load(b, 8); w_i64_const(b, TAG_STR); w_i64_or(b); w_local_set(b, layout);
    w_else(b);
        w_is_objlike_local(b, 0); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, proto);
        w_named_kind(b, proto); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, proto); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b); w_br_if(b, 1);
        w_table_layout(b, proto, layout, true);
        w_local_get(b, proto); w_i32_load(b, 4); w_local_set(b, proto);
    w_end(b);
}

// The same word for an object at `ptr`.
fn w_table_layout(b: u8[>..]&, ptr: i64, layout: i64, functions: bool) {
    w_local_get(b, ptr); w_i64_load(b, 8);
    if functions {
        // A function that has not built its table yet also looks empty.
        w_local_get(b, ptr); w_i64_load32_u(b, 20); w_i64_const(b, LAZY_FN_BIT); w_i64_shr_u(b); w_i64_const(b, 1); w_i64_and(b); w_i64_or(b);
    }
    w_i64_const(b, TAG_OBJ); w_i64_or(b); w_local_set(b, layout);
    // Every evaluation of a literal makes a RegExp with a table of its
    // own. Until something is added it holds "lastIndex" alone.
    w_local_get(b, ptr); w_i32_load(b, 0); w_i32_const(b, OK_REGEXP); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, ptr); w_i32_load(b, 12); w_i32_const(b, 1); w_i32_eq(b);
        w_if(b, WT_VOID); w_i64_const(b, TAG_OBJ | RX_FRESH); w_local_set(b, layout); w_end(b);
    w_end(b);
}

// Fields whose text grows in place. The field holds the mark STR_OWNED while
// nothing else has seen the text, and STR_LENT between the read and the
// write of one append. Only fields of compact objects are ever marked.
fn emit_text_fields(wm: WasmModule&, rt: const RtPlan&) {
    if rt.fn_text_slot < 0 { return; }
    var b: u8[>..] = [];
    // Static names in a shape are compared by address. A name that came from
    // parsed text is not found, and its field stays an ordinary one.
    // 2 end of the names, 3 object, then its value, 4 name
    w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0);
    w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_i32_or(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 3); w_i32_load(b, 24); w_local_tee(b, 4);
    w_local_get(b, 3); w_i32_load(b, 12); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 4); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 4); w_i64_load(b, 8); w_local_get(b, 1); w_i64_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 3); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b); w_return(b); w_end(b);
        big_step(b, 3, 8); big_step(b, 4, 8); w_br(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_text_slot, 3, 0, 0, b[..]);

    // 2 inline cache, 3 address, 4 value
    b.clear();
    w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_text_slot); w_local_tee(b, 3);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i64_load(b, 0); w_local_tee(b, 4); w_marked_text(b);
        w_if(b, WT_VOID); w_local_get(b, 4); w_return(b); w_end(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_return_call(b, rt.fn_ic_get);
    wm_set_func_body(wm, rt.fn_text_raw, 1, 1, 0, b[..]);

    // 2 marked value, 3 lend, 4 address. Lent a second time means that the
    // first append never finished.
    b.clear();
    w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_text_slot); w_local_tee(b, 4);
    w_if(b, WT_VOID);
        w_local_get(b, 4);
        w_local_get(b, 2); w_i64_const(b, ~(STR_OWNED | STR_LENT)); w_i64_and(b);
        w_local_get(b, 2); w_i64_const(b, STR_OWNED); w_i64_and(b); w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_shl(b);
        w_i64_const(b, STR_LENT); w_i64_and(b); w_i64_or(b);
        w_i64_store(b, 0);
    w_end(b);
    w_local_get(b, 2); w_i64_const(b, ~(STR_OWNED | STR_LENT)); w_i64_and(b);
    wm_set_func_body(wm, rt.fn_text_read, 1, 0, 0, b[..]);

    // 0 object, 1 name, 2 old text, 3 right operand, 4 strict, 5 address,
    // 6 owned. The text still is the field's own if no read took the mark off
    // since it was lent. An object may run such a read while it is converted,
    // so it never appends in place.
    b.clear();
    w_block(b, WT_VOID);
        w_is_objlike_local(b, 3); w_br_if(b, 0);
        w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_text_slot); w_local_tee(b, 5); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 5); w_i64_load(b, 0); w_local_get(b, 2); w_i64_const(b, STR_LENT); w_i64_or(b); w_i64_eq(b); w_local_tee(b, 6); w_i32_eqz(b);
        // Short texts are cheaper to copy.
        w_local_get(b, 2); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, TEXT_FIELD_MIN); w_i32_lt_u(b); w_i32_and(b); w_br_if(b, 0);
        w_local_get(b, 5);
        w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 6); w_call(b, rt.fn_str_append);
        w_i64_const(b, STR_OWNED); w_i64_or(b); w_i64_store(b, 0);
        w_return(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1);
    w_local_get(b, 2); w_local_get(b, 3); w_call(b, rt.fn_add);
    w_local_get(b, 4); w_call(b, rt.fn_prop_set); w_drop(b);
    wm_set_func_body(wm, rt.fn_text_append, 2, 0, 0, b[..]);
}

// Private elements bypass [[Get]], [[Set]], proxies and prototype walks.
// Their mutability is independent of ordinary property integrity levels.
// Fields and methods of compact objects sit between the other fields, under
// keys that no ordinary operation lists. Accessors need a property table.
fn emit_private_names(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    if rt.fn_define_private < 0 { return; }
    let shapes = rt.fn_shape_append >= 0;
    var b: u8[>..] = [];
    // 3 shape or entry, 4 remaining
    w_block(b, WT_VOID);
        w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_load(b, 12); w_local_set(b, 4);
        w_local_get(b, 0); w_i32_load(b, 24); w_local_set(b, 3);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 4); w_i32_eqz(b); w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
            w_local_get(b, 3); w_i64_load(b, 8); w_local_get(b, 1); w_i64_eq(b); w_br_if(b, 1);
            shape_step(b, 3, 8); shape_step(b, 4, -1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 3); w_local_get(b, 0); w_i32_load(b, 24); w_i32_sub(b); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b); w_local_set(b, 4);
        // Only shared shapes hold private names, and they stay forever.
        w_local_get(b, 2); w_i32_eqz(b); w_i32_eqz(b);
        w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_eq(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 0); w_i64_load(b, 20); w_i64_store(b, 0);
            w_local_get(b, 2); w_local_get(b, 4); w_i32_store(b, 8);
            w_local_get(b, 2); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_store(b, 12);
        w_end(b);
        w_local_get(b, 0); w_local_get(b, 4); w_i32_add(b); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 3);
    w_if(b, WT_I32); w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_else(b); w_i32_const(b, 0); w_end(b);
    wm_set_func_body(wm, rt.fn_private_slot, 2, 0, 0, b[..]);

    // A large class can define thousands of fields. Emit these checks once.
    b.clear();
    // 0 receiver, 1 key, 2 value, 3 attributes, 4 object, 5 shape, 6 count
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 4);
    w_i32_load(b, 0); w_i32_const(b, OK_MODULE); w_i32_eq(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot add private field to module namespace"); w_end(b);
    w_local_get(b, 4); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_and(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot add private member to non-extensible object"); w_end(b);
    if shapes {
        w_block(b, WT_VOID);
            w_local_get(b, 4); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 4); w_i32_load(b, 24); w_local_tee(b, 5); w_i32_const(b, rt.data_end); w_i32_ge_u(b); w_br_if(b, 0);
            w_local_get(b, 4); w_i32_load(b, 12); w_local_tee(b, 6); w_local_get(b, 4); w_i32_load(b, 16); w_i32_ge_u(b); w_br_if(b, 0);
            // The last object with this layout got the same name next.
            w_local_get(b, 5); w_i32_const(b, 8); w_i32_sub(b); w_i32_load(b, 0); w_local_tee(b, 5); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 8);
            w_local_get(b, 1); w_i64_ne(b); w_br_if(b, 0);
            w_local_get(b, 4); w_local_get(b, 6); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_get(b, 2); w_i64_store(b, RECORD_VALUE_OFFSET);
            w_local_get(b, 4); w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 12);
            w_local_get(b, 4); w_local_get(b, 5); w_i32_store(b, 24);
            w_local_get(b, 0); w_return(b);
        w_end(b);
    }
    w_local_get(b, 4); w_local_get(b, 1); w_i32_const(b, 0); w_call(b, rt.fn_private_slot);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Duplicate private member"); w_end(b);
    if shapes {
        w_local_get(b, 4); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 1); w_local_get(b, 2); w_call(b, rt.fn_shape_append);
            w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
        w_end(b);
    }
    w_local_get(b, 4); w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 3); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_define_private, 3, 0, 0, b[..]);
    for write in [false, true] { emit_private_access(wm, rt, m, write); }
}

fn emit_private_access(wm: WasmModule&, rt: RtPlan&, m: Model&, write: bool) {
    var b: u8[>..] = [];
    // receiver, key, [value,] site, entry, method, arguments
    let site: i64 = if write { 3 } else { 2 };
    let entry = site + 1;
    let args = entry + 1;
    let method = args + 1;
    w_is_objlike_local(b, 0); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid private receiver"); w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_get(b, 1);
    w_local_get(b, site);
    w_call(b, rt.fn_private_slot); w_local_tee(b, entry); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Receiver lacks private member"); w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, entry); w_i32_const(b, 8); w_i32_sub(b); w_local_tee(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b);
        w_if(b, WT_VOID);
            w_load_accessor(b, entry, if write { 1 } else { 0 }); w_local_set(b, method);
            w_has_tag_local(b, method, TAG_FN); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Missing private accessor"); w_end(b);
            if write { w_call_setter(b, rt, method, args); }
            else { w_local_get(b, method); w_local_get(b, 0); w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call); }
            w_return(b);
        w_end(b);
        w_local_get(b, entry); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, entry);
    w_end(b);
    if write {
        w_local_get(b, 1); w_i64_const(b, PRIVATE_METHOD); w_i64_and(b); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot write private method"); w_end(b);
        w_local_get(b, entry); w_local_get(b, 2); w_i64_store(b, 0); w_local_get(b, 2);
    } else { w_local_get(b, entry); w_i64_load(b, 0); }
    wm_set_func_body(wm, if write { rt.fn_private_set } else { rt.fn_private_get }, 2, 1, 0, b[..]);
}
