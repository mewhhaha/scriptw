// Named zones use catalogue codes starting at 1440. Fixed zones use signed
// minutes in (-1440,1440). Only query results are in seconds (including LMT).
import wasm_enc;
import rt_layout;
import zone_data;

// Here base is the static record of the lazy zone table.
fn zone_record(b: u8[>..]&, rt: const RtPlan&, base: i64, code: i64) {
    w_local_get(b, code); w_i32_const(b, 5); w_i32_shl(b);
    w_lazy_table(b, rt, base, -1440 * 32); w_i32_add(b);
}

fn emit_zone_names(wm: WasmModule&, rt: const RtPlan&, base: i64) {
    var b: u8[>..] = [];
    // Match [start,end) with ASCII case folding, retaining the spelling
    // of aliases. Only equality uses the primary identifier.
    w_local_get(b, 1); w_local_get(b, 0); w_i32_sub(b); w_local_set(b, 1);
    w_lazy_table(b, rt, base, 0); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_load(b, 4); w_local_get(b, 1); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i32_load(b, 0); w_lazy_table(b, rt, base, 0); w_i32_add(b); w_local_set(b, 3);
            w_i32_const(b, 0); w_local_set(b, 4);
            w_loop(b, WT_VOID);
                w_local_get(b, 4); w_local_get(b, 1); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 2); w_lazy_table(b, rt, base, 0); w_i32_sub(b); w_i32_const(b, 5); w_i32_shr_u(b);
                    w_i32_const(b, 1440); w_i32_add(b); w_return(b);
                w_end(b);
                for k in 2 {
                    w_local_get(b, if k == 0 { 0 } else { 3 }); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 0);
                    w_local_tee(b, 5); w_local_get(b, 5); w_i32_const(b, 65); w_i32_sub(b); w_i32_const(b, 26); w_i32_lt_u(b);
                    w_i32_const(b, 5); w_i32_shl(b); w_i32_or(b);
                }
                w_i32_ne(b); w_br_if(b, 1);
                w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 4); w_br(b, 0);
            w_end(b);
        w_end(b);
        w_local_get(b, 2); w_i32_const(b, 32); w_i32_add(b); w_local_tee(b, 2);
        w_lazy_table(b, rt, base, ZONE_COUNT * 32); w_i32_lt_u(b); w_br_if(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 0); wm_set_func_body(wm, rt.fn_zone_lookup, 4, 0, 0, b[..]);

    var name: u8[>..] = [];
    zone_record(name, rt, base, 0); w_local_tee(name, 0); w_i32_load(name, 0); w_lazy_table(name, rt, base, 0); w_i32_add(name);
    w_local_get(name, 0); w_i32_load(name, 4); w_call(name, rt.fn_str_alloc);
    wm_set_func_body(wm, rt.fn_zone_name, 0, 0, 0, name[..]);

    var primary: u8[>..] = [];
    w_local_get(primary, 0); w_i32_const(primary, 1440); w_i32_lt_s(primary);
    w_if(primary, WT_I32); w_local_get(primary, 0);
    w_else(primary); zone_record(primary, rt, base, 0); w_i32_load(primary, 8); w_end(primary);
    wm_set_func_body(wm, rt.fn_zone_primary, 0, 0, 0, primary[..]);
}

// Each transition packs signed Unix seconds above a signed 20-bit offset.
fn zone_transition_ms(b: u8[>..]&, ptr: i64) {
    w_local_get(b, ptr); w_i64_load(b, 0); w_i64_const(b, 20); w_i64_shr_s(b);
    w_f64_convert_i64_s(b); w_f64_const(b, 1000.0); w_f64_mul(b);
}

// Decode a shared transition stream once, when a zone first needs it.
// The stream starts with a zero cache pointer and an absolute record.
fn emit_zone_table(wm: WasmModule&, rt: const RtPlan&, base: i64) {
    var b: u8[>..] = [];
    w_local_get(b, 1); w_i32_eqz(b); w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 2);
    w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_i32_const(b, 3); w_i32_shl(b); w_call(b, rt.fn_alloc);
    w_local_tee(b, 2); w_i32_store(b, 0);
    w_gc_kind(b, 2, GC_CACHED);
    if rt.g_gc_idx_dirty >= 0 { w_i32_const(b, 1); w_global_set(b, rt.g_gc_idx_dirty); }
    w_local_get(b, 2); w_local_set(b, 3);
    w_local_get(b, 0); w_i32_const(b, 4); w_i32_add(b); w_local_set(b, 0);
    w_loop(b, WT_VOID);
        w_local_get(b, 0); w_i32_load8_u(b, 0); w_local_tee(b, 4); w_i32_const(b, 255); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i64_load(b, 1); w_local_set(b, 5);
            w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 0);
        w_else(b);
            w_local_get(b, 5); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b);
            w_lazy_table(b, rt, base, ZONE_DICTIONARY); w_i32_add(b); w_i64_load(b, 0); w_i64_add(b); w_local_set(b, 5);
        w_end(b);
        w_local_get(b, 3); w_local_get(b, 5); w_i64_store(b, 0);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 3);
        w_local_get(b, 0); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 0);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 1); w_br_if(b, 0);
    w_end(b);
    w_local_get(b, 2); wm_set_func_body(wm, rt.fn_zone_table, 3, 1, 0, b[..]);
}

fn zone_table(b: u8[>..]&, rt: const RtPlan&, base: i64, field: i64) {
    w_local_get(b, 3); w_i32_load(b, field); w_lazy_table(b, rt, base, 0); w_i32_add(b);
    w_local_get(b, 3); w_i32_load(b, field + 4); w_call(b, rt.fn_zone_table); w_local_tee(b, 4);
    w_local_get(b, 3); w_i32_load(b, field + 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 5);
}

// (zone, integral epoch milliseconds, direction) -> offset seconds (0),
// strictly previous (-1) or next (+1) transition in epoch milliseconds.
fn emit_zone_query(wm: WasmModule&, rt: const RtPlan&, base: i64) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_const(b, 1440); w_i32_le_s(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
        w_i32_const(b, 0); w_local_get(b, 0); w_local_get(b, 0); w_i32_const(b, 1440); w_i32_eq(b); w_select(b);
        w_f64_convert_i32_s(b); w_f64_const(b, 60.0); w_f64_mul(b); w_return(b);
    w_end(b);
    zone_record(b, rt, base, 0); w_local_set(b, 3);
    w_local_get(b, 2); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_local_get(b, 1); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 1); w_end(b);
    w_local_get(b, 1); w_f64_const(b, 4102444800000.0); w_f64_ge(b);
    w_local_get(b, 3); w_i32_load(b, 28); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b); w_local_tee(b, 9);
    w_if(b, WT_VOID);
        zone_table(b, rt, base, 24);
        w_local_get(b, 1); w_local_get(b, 1); w_f64_const(b, 4102444800000.0); w_f64_sub(b);
        w_f64_const(b, 12622780800000.0); w_f64_div(b); w_f64_floor(b); w_f64_const(b, 12622780800000.0);
        w_f64_mul(b); w_local_tee(b, 10); w_f64_sub(b); w_local_set(b, 1);
    w_else(b); zone_table(b, rt, base, 16); w_end(b);
    w_local_get(b, 4); w_local_set(b, 6); w_local_get(b, 5); w_local_set(b, 7);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 6); w_local_get(b, 7); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 6); w_local_get(b, 7); w_local_get(b, 6); w_i32_sub(b); w_i32_const(b, 1); w_i32_shr_u(b);
        w_i32_const(b, -8); w_i32_and(b); w_i32_add(b); w_local_set(b, 8);
        zone_transition_ms(b, 8); w_local_get(b, 1); w_f64_le(b);
        w_if(b, WT_VOID); w_local_get(b, 8); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 6);
        w_else(b); w_local_get(b, 8); w_local_set(b, 7); w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 2); w_i32_const(b, 1); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 6); w_local_get(b, 5); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_load(b, 28); w_i32_eqz(b);
            w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
            w_local_get(b, 9); w_if(b, WT_VOID);
                w_local_get(b, 10); w_f64_const(b, 12622780800000.0); w_f64_add(b); w_local_set(b, 10);
            w_end(b);
            zone_table(b, rt, base, 24); w_local_get(b, 4); w_local_set(b, 6);
        w_end(b);
    w_else(b);
        w_local_get(b, 6); w_local_get(b, 4); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9);
            w_if(b, WT_VOID);
                w_local_get(b, 10); w_f64_const(b, 0.0); w_f64_eq(b);
                w_if(b, WT_VOID); zone_table(b, rt, base, 16);
                w_else(b); w_local_get(b, 10); w_f64_const(b, 12622780800000.0); w_f64_sub(b); w_local_set(b, 10); w_end(b);
                w_local_get(b, 5); w_local_set(b, 6);
            w_else(b);
                w_local_get(b, 2); w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
                w_local_get(b, 3); w_i32_load(b, 12); w_f64_convert_i32_s(b); w_return(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 6); w_i32_const(b, 8); w_i32_sub(b); w_local_set(b, 6);
        w_local_get(b, 2); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_i32_load(b, 0); w_i32_const(b, 12); w_i32_shl(b); w_i32_const(b, 12); w_i32_shr_s(b);
            w_f64_convert_i32_s(b); w_return(b);
        w_end(b);
    w_end(b);
    zone_transition_ms(b, 6); w_local_get(b, 10); w_f64_add(b);
    wm_set_func_body(wm, rt.fn_zone_query, 7, 0, 1, b[..]);
}

fn zone_offset_ms(b: u8[>..]&, rt: const RtPlan&, zone: i64, ms: i64) {
    w_local_get(b, zone); w_local_get(b, ms); w_i32_const(b, 0); w_call(b, rt.fn_zone_query);
    w_f64_const(b, 1000.0); w_f64_mul(b);
}

// Round-trip both offsets around a wall time. One match is unique, two
// indicate a fold, none indicate a gap. 0 compatible, 1 earlier, 2 later,
// 3 reject, 4 first instant of the local date.
fn emit_zone_wall(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    for k in 2 {
        w_local_get(b, 0); w_local_get(b, 1); w_f64_const(b, if k == 0 { -86400000.0 } else { 86400000.0 }); w_f64_add(b);
        w_i32_const(b, 0); w_call(b, rt.fn_zone_query); w_f64_const(b, 1000.0); w_f64_mul(b); w_local_set(b, 5 + k);
        w_local_get(b, 1); w_local_get(b, 5 + k); w_f64_sub(b); w_local_set(b, 7 + k);
        if k == 0 {
            w_local_get(b, 0); w_i32_const(b, 1440); w_i32_le_s(b);
            w_if(b, WT_VOID); w_local_get(b, 7); w_return(b); w_end(b);
        }
    }
    w_local_get(b, 7); w_local_get(b, 8); w_f64_eq(b);
    w_if(b, WT_VOID); w_local_get(b, 7); w_return(b); w_end(b);
    for k in 2 {
        zone_offset_ms(b, rt, 0, 7 + k); w_local_get(b, 5 + k); w_f64_eq(b); w_local_set(b, 3 + k);
    }
    w_local_get(b, 3); w_local_get(b, 4); w_i32_ne(b);
    w_if(b, WT_VOID); w_local_get(b, 7); w_local_get(b, 8); w_local_get(b, 3); w_select(b); w_return(b); w_end(b);
    w_local_get(b, 2); w_i32_const(b, 3); w_i32_eq(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 2); w_i32_const(b, 4); w_i32_eq(b); w_local_get(b, 3); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_local_get(b, 8); w_i32_const(b, 1); w_call(b, rt.fn_zone_query); w_return(b); w_end(b);
    w_local_get(b, 8); w_local_get(b, 7);
    w_local_get(b, 2); w_i32_const(b, 1); w_local_get(b, 3); w_i32_add(b); w_i32_eq(b); w_select(b);
    wm_set_func_body(wm, rt.fn_zone_wall, 2, 0, 4, b[..]);
}

fn emit_timezone(wm: WasmModule&, rt: RtPlan&) {
    var bytes: u8[>..] = [];
    zone_data(bytes);
    let base = rt_lazy_table(wm, rt, bytes[..]);
    emit_zone_table(wm, rt, base); emit_zone_names(wm, rt, base); emit_zone_query(wm, rt, base); emit_zone_wall(wm, rt);
}
