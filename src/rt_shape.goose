// Shared layouts for objects that grow one property at a time.
import std;
import wasm_enc;
import rt_layout;
import rt_core;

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
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load8_u(b, 8); w_i32_const(b, 48); w_i32_sub(b); w_i32_const(b, 10); w_i32_lt_u(b); w_br_if(b, 0);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_eqz(b); w_br_if(b, 0);
            // An array keeps its length elsewhere.
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i64_load(b, 8); w_i64_const(b, 16); w_i64_shl(b);
            w_i64_const(b, 0x6874676E656C0000); w_i64_eq(b); w_br_if(b, 0);
            w_read_cache(b, rt, 2, 3, 4, 5, READ_HAS);
        w_end(b);
        w_i64_const(b, JS_UNDEF);
        wm_set_func_body(wm, rt.fn_has_cached, 3, 1, 0, b[..]);
    }
    emit_new_shaped(wm, rt);
    emit_shape_append(wm, rt);
    emit_chain_lookup(wm, rt);
    emit_set_cache(wm, rt);
    emit_method_cache(wm, rt);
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
    w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_i32_or(b);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_const(b, rt.data_end); w_i32_ge_u(b); w_i32_or(b);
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
        w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_set(b, 2);
        w_local_get(b, 0); w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_CHAIN); w_i32_or(b); w_i32_store(b, 20);
        w_local_get(b, 2); w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
        w_local_get(b, 0); w_i32_load(b, 4); w_local_set(b, 0); w_br(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_chain_lookup, 1, 0, 0, b[..]);
}

// Kinds whose named properties follow the ordinary rules. Names here are
// never indices or "length".
const NAMED_KINDS: i64 = (1 << OK_ORD) | (1 << OK_ARR) | (1 << OK_FN) | (1 << OK_ERR) | (1 << OK_MAP) | (1 << OK_SET) |
    (1 << OK_REGEXP) | (1 << OK_DATE) | (1 << OK_PROMISE) | (1 << OK_ARRAY_ITER) | (1 << OK_GENERATOR) | (1 << OK_MAP_ITER) |
    (1 << OK_SET_ITER) | (1 << OK_STRING_ITER) | (1 << OK_WEAK_MAP) | (1 << OK_WEAK_SET);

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
        w_local_get(b, slot); w_i32_load(b, 8); w_local_get(b, ptr); w_i32_load(b, 4); w_i32_eq(b); w_i32_and(b);
        w_local_get(b, slot); w_i32_load(b, 12); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_eq(b); w_i32_and(b);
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
                w_return(b);
            w_end(b);
            w_local_get(b, entry); w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, absent); w_return(b); w_end(b);
            w_local_get(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, if has { PDF_DELETED } else { special }); w_i32_and(b); w_br_if(b, 1);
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
            w_local_get(b, ptr); w_i32_load(b, 8); w_global_get(b, rt.g_gc_end); w_i32_ge_u(b); w_br_if(b, 1);
        w_end(b);
        w_local_get(b, entry); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, ptr); w_i32_load(b, 4); w_local_get(b, 1); w_call(b, rt.fn_chain_lookup); w_local_tee(b, entry);
            w_i32_const(b, 1); w_i32_eq(b); w_br_if(b, 1);
            w_local_get(b, entry); w_global_get(b, rt.g_gc_end); w_i32_ge_u(b); w_br_if(b, 1);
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

// (receiver, name, value, cache address with the strict flag in bit 0).
fn emit_set_cache(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 4 object, 5 cache, 6 new shape, 7 value offset
    w_local_get(b, 3); w_i32_const(b, -2); w_i32_and(b); w_local_set(b, 5);
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 4); w_i64_load(b, 20);
        // An empty entry must not match an object without a shape.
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
        w_end(b);
        w_local_get(b, 4); w_local_get(b, 7); w_i32_add(b); w_local_get(b, 2); w_i64_store(b, 0);
        w_local_get(b, 2); w_return(b);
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
    w_end(b);
    w_local_get(b, 2);
    wm_set_func_body(wm, rt.fn_set_miss, 5, 0, 0, b[..]);
}

// (receiver, name, cache) -> value, for a name that is about to be called.
// The receiver's shape proves that no own property hides the method. The
// entry is read each time, so replacing the method needs no invalidation.
fn emit_method_cache(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 3 object, 4 entry, 5 shape
    let special = PDF_ACCESSOR | PDF_DELETED | PDF_ARGUMENTS | PDF_CALLER | PDF_LAZY | PDF_MAPPED;
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i64_load(b, 20);
        w_local_get(b, 2); w_i64_load(b, 0); w_i64_const(b, OF_RECORD); w_i64_or(b); w_i64_ne(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 4); w_local_get(b, 2); w_i32_load(b, 16); w_i32_ne(b);
        w_local_get(b, 2); w_i32_load(b, 20); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_ne(b); w_i32_or(b); w_br_if(b, 0);
        w_local_get(b, 2); w_i32_load(b, 8); w_local_tee(b, 4); w_i32_load(b, PROP_FLAGS); w_i32_const(b, special); w_i32_and(b); w_br_if(b, 0);
        w_local_get(b, 4); w_i64_load(b, 8); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_return_call(b, rt.fn_method_miss);
    wm_set_func_body(wm, rt.fn_method_get, 2, 0, 0, b[..]);

    b.clear();
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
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
        w_local_get(b, 4); w_i64_load(b, 8); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_i32_const(b, 24); w_i32_add(b);
    w_return_call(b, rt.fn_cached_get);
    wm_set_func_body(wm, rt.fn_method_miss, 3, 0, 0, b[..]);
}
