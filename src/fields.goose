// Consecutive writes that give fields to one object.
//
// A constructor mostly stores one name after the other in `this`. When nothing
// between the writes can run other code, they wait for the last one. Then one
// comparison of the object's layout covers them all, and the object goes to
// its final layout at once.
import std;
import model;
import resolve;
import ir;
import opt;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_shape;

const FIELDS_MAX: i64 = 12;
const FIELDS_LOOKAHEAD: i64 = 48;
// Entry: {flags and layout i64 @0, offset of the first value @8, new layout
// @12, prototype @16, epoch @20, own address @24, new number of values @28}
// like a cached write. A table that all sites share has more of them. Then
// the number of attempts to fill it that failed.
const FIELDS_TRIES: i64 = 32;
const FIELDS_UNITS: i64 = 3;
const FIELDS_MAX_TRIES: i64 = 6;

const FIELD_SET: i64 = 0;
const FIELD_DEFINE: i64 = 1;
const FIELD_PRIVATE: i64 = 2;

struct FieldGroup {
    first: i64 = 0,     // offset of the first write
    last: i64 = 0,
    count: i64 = 0,
    sets: i64 = 0,      // how many follow the prototype chain
}

fn field_kind(m: const Model&, op: IrOp) -> i64 {
    if op.code == IR_DEF_PROP && op.a >= PRIVATE_KEY { return if op.b != 1 && op.c == 0 && (op.a & PRIVATE_METHOD_REF) == 0 { FIELD_PRIVATE } else { -1 }; }
    let define = op.code == IR_DEF_PROP && op.b == 2;
    if !define && (op.code != IR_PROP_SET || op.c != 0) || op.a < 0 || op.a >= PRIVATE_KEY || op.a == ATOM_LENGTH { return -1; }
    let key = model_atom_bytes(m, op.a);
    if !rt_cached_name(key) || key == "__proto__" { return -1; }
    return if define { FIELD_DEFINE } else { FIELD_SET };
}

// Operations that run no other code and cannot throw.
fn field_quiet(op: IrOp) -> bool {
    let c = op.code;
    return c == IR_NOP || (c >= IR_UNDEF && c <= IR_REGEX) || c == IR_LOCAL_GET || c == IR_LOCAL_SET || c == IR_LOCAL_TEE || c == IR_POP ||
           c == IR_THIS || c == IR_ARG_GET || c == IR_UPVAL_GET || c == IR_FAR_GET || c == IR_CELL_GET || c == IR_CLOSURE || c == IR_NEW_OBJ || c == IR_NEW_ARR ||
           c == IR_LITERAL_ARRAY || c == IR_ARR_PUSH || c == IR_DEF_PROP && op.c == 1 || c == IR_NOT || c == IR_SEQ || c == IR_SNE;
}

// The local that a receiver was read from, -2 for `this`, or -1.
fn field_receiver(ir: const IrModule&, start: i64, at: i64) -> i64 {
    var p = at;
    if ir.ops[p].code == IR_THIS { return -2; }
    if ir.ops[p].code != IR_LOCAL_GET { return -1; }
    let local = ir.ops[p].a;
    p -= 1;
    while p >= start && ir.ops[p].code == IR_NOP { p -= 1; }
    if p <= start || ir.ops[p].code != IR_LOCAL_SET || ir.ops[p].a != local { return local; }
    p -= 1;
    while p >= start && ir.ops[p].code == IR_NOP { p -= 1; }
    if p >= start && ir.ops[p].code == IR_THIS { return -2; }
    return if p >= start && ir.ops[p].code == IR_LOCAL_GET { ir.ops[p].a } else { local };
}

fn field_groups(m: const Model&, ir: const IrModule&, f: IrFunc, groups: FieldGroup[>..]&) {
    groups.clear();
    let start = f.ops_start;
    let end = start + f.ops_len;
    var writes: i64 = 0;
    for p in f.ops_len { if field_kind(m, ir.ops[start + p]) >= 0 { writes += 1; } }
    if writes < 2 { return; }
    // For each write the operation that reads its receiver.
    var readers: i64[>..] = [];
    readers.resize(f.ops_len, -1);
    for p in f.ops_len {
        let op = ir.ops[start + p];
        if op.code != IR_THIS && op.code != IR_LOCAL_GET { continue; }
        var depth: i64 = 0;
        for k in FIELDS_LOOKAHEAD {
            let at = p + 1 + k;
            if at >= f.ops_len { break; }
            let next = ir.ops[start + at];
            if depth == 1 && field_kind(m, next) >= 0 {
                if at + 1 < f.ops_len && ir.ops[start + at + 1].code == IR_POP { readers[at] = p; }
                break;
            }
            if next.code == IR_NEW && depth > next.a { depth -= next.a; continue; }
            if next.code == IR_LOCAL_SET && depth > 0 { depth -= 1; continue; }
            depth = opt_expr_depth(next, depth);
            if depth < 0 { break; }
        }
    }
    var group = FieldGroup {};
    var receiver: i64 = -1;
    var names: i64[>..] = [];
    for p in f.ops_len {
        let op = ir.ops[start + p];
        let kind = if readers[p] >= 0 { field_kind(m, op) } else { -1 };
        if kind < 0 {
            if field_quiet(op) && !((op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a == receiver) { continue; }
            if group.count > 1 { groups.push(group); }
            group.count = 0;
            continue;
        }
        let from = field_receiver(ir, start, start + readers[p]);
        var again = from != receiver || group.count >= FIELDS_MAX;
        for name in names { if name == op.a { again = true; break; } }
        if again || group.count == 0 {
            if group.count > 1 { groups.push(group); }
            group = FieldGroup {}; group.first = p;
            receiver = from; names.clear();
        }
        names.push(op.a);
        group.count += 1; group.last = p;
        if kind == FIELD_SET { group.sets += 1; }
    }
    if group.count > 1 { groups.push(group); }
}

// Leave the object's pointer in `ptr` and the entry for its layout in `entry`,
// or leave the block around this.
fn w_fields_entry(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, site: i64, sets: bool, receiver: i64, ptr: i64, entry: i64) {
    w_has_tag_local(b, receiver, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, receiver); w_i32_wrap_i64(b); w_local_set(b, ptr);
    w_block(b, WT_VOID);
        w_block(b, WT_VOID);
            w_i32_const(b, site); w_local_set(b, entry);
            w_local_get(b, ptr); w_i64_load(b, 20); w_i32_const(b, site); w_i64_load(b, 0); w_i64_const(b, OF_RECORD); w_i64_or(b); w_i64_ne(b); w_br_if(b, 0);
            if sets {
                w_local_get(b, ptr); w_i32_load(b, 4); w_i32_const(b, site); w_i32_load(b, 16); w_i32_ne(b); w_br_if(b, 0);
                w_i32_const(b, site); w_i32_load(b, 20); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_ne(b); w_br_if(b, 0);
            }
            w_local_get(b, ptr); w_i32_load(b, 16); w_i32_const(b, site); w_i32_load(b, 28); w_i32_ge_u(b); w_br_if(b, 1);
        w_end(b);
        w_local_get(b, ptr); w_i32_const(b, site); w_call(b, fields_find(wm, rt)); w_local_tee(b, entry); w_i32_eqz(b); w_br_if(b, 1);
    w_end(b);
}

fn w_fields_slot(b: u8[>..]&, rt: const RtPlan&, object: i64, shape: i64) {
    w_local_get(b, shape); w_local_get(b, 1); w_i32_xor(b); w_local_get(b, object); w_i32_load(b, 4); w_i32_xor(b);
    w_i32_const(b, -1640531527); w_i32_mul(b); w_i32_const(b, 32 - SET_CACHE_BITS); w_i32_shr_u(b);
    w_i32_const(b, 5); w_i32_shl(b); w_i32_const(b, rt.read_cache + READ_CACHE_BYTES); w_i32_add(b);
}

// (object, site) -> an entry of the shared table that fits, or 0.
fn fields_find(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_fields_find >= 0 { return rt.fn_fields_find; }
    let params: u8[2] = [WT_I32, WT_I32];
    let result: u8[1] = [WT_I32];
    rt.fn_fields_find = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    var b: u8[>..] = [];
    // 2 layout, 3 entry
    w_block(b, WT_VOID);
        w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_load(b, 24); w_local_set(b, 2);
        w_fields_slot(b, rt, 0, 2); w_local_tee(b, 3); w_i32_load(b, 24); w_local_get(b, 1); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 4); w_local_get(b, 2); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 16); w_local_get(b, 0); w_i32_load(b, 4); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 20); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_load(b, 16); w_local_get(b, 3); w_i32_load(b, 28); w_i32_lt_u(b); w_br_if(b, 0);
        w_local_get(b, 3); w_return(b);
    w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_fields_find, 2, 0, 0, b[..]);
    return rt.fn_fields_find;
}

// (object, site, names, flags and layout before the writes). Describe writes
// that were carried out one by one, if each of them added its name.
// Names: {count, one bit per name that follows the prototype chain, one bit
// per private name, 0, names i64}.
fn fields_fill(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_fields_fill >= 0 { return rt.fn_fields_fill; }
    let params: u8[4] = [WT_I64, WT_I32, WT_I32, WT_I64];
    rt.fn_fields_fill = wm_reserve_func(wm, wm_add_type(wm, params[..], []));
    var b: u8[>..] = [];
    // 4 object, 5 old layout, 6 new layout, 7 old count, 8 index, 9 count
    w_local_get(b, 1); w_i32_load(b, FIELDS_TRIES); w_i32_const(b, FIELDS_MAX_TRIES); w_i32_ge_u(b); w_if(b, WT_VOID); w_return(b); w_end(b);
    w_local_get(b, 1); w_local_get(b, 1); w_i32_load(b, FIELDS_TRIES); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, FIELDS_TRIES);
    w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_if(b, WT_VOID); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 4);
    w_local_get(b, 3); w_i32_wrap_i64(b); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_if(b, WT_VOID); w_return(b); w_end(b);
    w_exact_shape(b, 4, 6); w_i32_eqz(b); w_if(b, WT_VOID); w_return(b); w_end(b);
    w_local_get(b, 6); w_i32_const(b, rt.shape_arena); w_i32_sub(b); w_i32_const(b, SHAPE_ARENA_BYTES); w_i32_ge_u(b); w_if(b, WT_VOID); w_return(b); w_end(b);
    w_local_get(b, 2); w_i32_load(b, 0); w_local_set(b, 9);
    w_local_get(b, 3); w_i64_const(b, 32); w_i64_shr_u(b); w_i32_wrap_i64(b); w_local_set(b, 5);
    w_local_get(b, 4); w_i32_load(b, 12); w_local_get(b, 9); w_i32_sub(b); w_local_set(b, 7);
    // Writes to fields that the object already had keep its layout.
    w_local_get(b, 5); w_local_get(b, 6); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i32_load(b, 4); w_i32_popcnt(b); w_local_get(b, 9); w_i32_ne(b); w_if(b, WT_VOID); w_return(b); w_end(b);
        w_local_get(b, 4); w_local_get(b, 2); w_i64_load(b, 16); w_call(b, rt.fn_record_slot); w_local_tee(b, 7); w_i32_eqz(b); w_if(b, WT_VOID); w_return(b); w_end(b);
        w_local_get(b, 7); w_local_get(b, 4); w_i32_sub(b); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_sub(b); w_i32_const(b, 3); w_i32_shr_u(b); w_local_set(b, 7);
    w_else(b);
        w_local_get(b, 5); w_i32_load(b, 0); w_local_get(b, 7); w_i32_ne(b); w_if(b, WT_VOID); w_return(b); w_end(b);
    w_end(b);
    w_loop(b, WT_VOID);
        w_local_get(b, 7); w_local_get(b, 8); w_i32_add(b); w_local_get(b, 6); w_i32_load(b, 0); w_i32_ge_u(b); w_if(b, WT_VOID); w_return(b); w_end(b);
        w_local_get(b, 6); w_local_get(b, 7); w_local_get(b, 8); w_i32_add(b); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 8); w_local_set(b, 10);
        w_local_get(b, 2); w_i32_load(b, 8); w_local_get(b, 8); w_i32_shr_u(b); w_i32_const(b, 1); w_i32_and(b);
        w_if(b, WT_I32); if rt.fn_define_private >= 0 { w_private_key(b, 10); } else { w_i32_const(b, 0); }
        w_else(b); w_local_get(b, 2); w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 16); w_local_get(b, 10); w_i64_eq(b); w_end(b);
        w_i32_eqz(b); w_if(b, WT_VOID); w_return(b); w_end(b);
        w_local_get(b, 2); w_i32_load(b, 4); w_local_get(b, 8); w_i32_shr_u(b); w_i32_const(b, 1); w_i32_and(b);
        w_local_get(b, 5); w_local_get(b, 6); w_i32_ne(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i32_load(b, 4); w_local_get(b, 10); w_call(b, rt.fn_chain_lookup); w_if(b, WT_VOID); w_return(b); w_end(b);
        w_end(b);
        w_local_get(b, 8); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 8); w_local_get(b, 9); w_i32_lt_u(b); w_br_if(b, 0);
    w_end(b);
    w_local_get(b, 1); w_local_get(b, 3); w_i64_store(b, 0);
    w_local_get(b, 1); w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, RECORD_VALUE_OFFSET); w_i32_add(b); w_i32_store(b, 8);
    w_local_get(b, 1); w_local_get(b, 6); w_i32_store(b, 12);
    w_local_get(b, 1); w_local_get(b, 4); w_i32_load(b, 4); w_i32_store(b, 16);
    w_local_get(b, 1); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_store(b, 20);
    w_local_get(b, 1); w_local_get(b, 1); w_i32_store(b, 24);
    w_local_get(b, 1); w_local_get(b, 6); w_i32_load(b, 0); w_i32_store(b, 28);
    w_local_get(b, 1); w_i32_const(b, 0); w_i32_store(b, FIELDS_TRIES);
    w_fields_slot(b, rt, 4, 5);
    w_local_get(b, 1); w_i32_const(b, 32); w_memory_copy(b);
    wm_set_func_body(wm, rt.fn_fields_fill, 6, 1, 0, b[..]);
    return rt.fn_fields_fill;
}
