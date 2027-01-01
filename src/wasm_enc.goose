// WebAssembly 3.0 binary encoder (Core Wasm + WASI Preview 1 + exception handling + tail calls).
import std;
import binary;

// Value & block types.
const WT_VOID: u8 = 0x40;
const WT_I32: u8 = 0x7F;
const WT_I64: u8 = 0x7E;
const WT_F32: u8 = 0x7D;
const WT_F64: u8 = 0x7C;
const WT_FUNCREF: u8 = 0x70;
const WT_EXNREF: u8 = 0x69;

// Section IDs.
const SEC_TYPE: u8 = 1;
const SEC_IMPORT: u8 = 2;
const SEC_FUNCTION: u8 = 3;
const SEC_TABLE: u8 = 4;
const SEC_MEMORY: u8 = 5;
const SEC_GLOBAL: u8 = 6;
const SEC_EXPORT: u8 = 7;
const SEC_START: u8 = 8;
const SEC_ELEMENT: u8 = 9;
const SEC_CODE: u8 = 10;
const SEC_DATA: u8 = 11;
const SEC_DATA_COUNT: u8 = 12;
const SEC_TAG: u8 = 13;

// Export / import descriptor kinds.
const DESC_FUNC: u8 = 0x00;
const DESC_TABLE: u8 = 0x01;
const DESC_MEM: u8 = 0x02;
const DESC_GLOBAL: u8 = 0x03;
const DESC_TAG: u8 = 0x04;

fn wb_u32(out: u8[>..]&, val: i64) {
    var v: u64 = (val as! u32);
    while true {
        var b: u8 = (v & 0x7F) as! u8;
        v = v >> 7;
        if v != 0 { b |= 0x80; }
        out.push(b);
        if v == 0 { break; }
    }
}

fn wb_u32_size(n: i64) -> i64 {
    if n < 128 { return 1; }
    if n < 16384 { return 2; }
    if n < 2097152 { return 3; }
    if n < 268435456 { return 4; }
    return 5;
}

fn wb_s32(out: u8[>..]&, val: i64) {
    var v: i64 = (val as! i32);
    while true {
        let b: u8 = (v & 0x7F) as! u8;
        v = v >> 7;
        let done = (v == 0 && (b & 0x40) == 0) || (v == -1 && (b & 0x40) != 0);
        if done {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
}

fn wb_s64(out: u8[>..]&, val: i64) {
    var v = val;
    while true {
        let b: u8 = (v & 0x7F) as! u8;
        v = v >> 7;
        let done = (v == 0 && (b & 0x40) == 0) || (v == -1 && (b & 0x40) != 0);
        if done {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
}

fn wb_f64(out: u8[>..]&, val: f64) {
    binary::write_f64le(out, val);
}

fn wb_name(out: u8[>..]&, s: const u8[:]) {
    wb_u32(out, s.len);
    out.append(s);
}

fn wb_sec(out: u8[>..]&, sid: u8, body: const u8[:]) {
    out.push(sid);
    wb_u32(out, body.len);
    out.append(body);
}

fn wb_op_u32(out: u8[>..]&, op: u8, val: i64) {
    out.push(op);
    var v: u64 = (val as! u32);
    while true {
        var b: u8 = (v & 0x7F) as! u8;
        v = v >> 7;
        if v != 0 { b |= 0x80; }
        out.push(b);
        if v == 0 { break; }
    }
}

fn wb_op_mem(out: u8[>..]&, op: u8, align: u8, offset: i64) {
    out.push(op);
    out.push(align);
    var v: u64 = (offset as! u32);
    while true {
        var b: u8 = (v & 0x7F) as! u8;
        v = v >> 7;
        if v != 0 { b |= 0x80; }
        out.push(b);
        if v == 0 { break; }
    }
}

fn wb_op_s32(out: u8[>..]&, op: u8, val: i64) {
    out.push(op);
    var v: i64 = (val as! i32);
    while true {
        let b: u8 = (v & 0x7F) as! u8;
        v = v >> 7;
        let done = (v == 0 && (b & 0x40) == 0) || (v == -1 && (b & 0x40) != 0);
        if done {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
}

fn wb_op_s64(out: u8[>..]&, op: u8, val: i64) {
    out.push(op);
    var v = val;
    while true {
        let b: u8 = (v & 0x7F) as! u8;
        v = v >> 7;
        let done = (v == 0 && (b & 0x40) == 0) || (v == -1 && (b & 0x40) != 0);
        if done {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
}

// Instruction emitters.
fn w_unreachable(b: u8[>..]&) { b.push(0x00); }
fn w_nop(b: u8[>..]&) { b.push(0x01); }
fn w_block(b: u8[>..]&, bt: u8) { b.push(0x02); b.push(bt); }
fn w_loop(b: u8[>..]&, bt: u8) { b.push(0x03); b.push(bt); }
fn w_if(b: u8[>..]&, bt: u8) { b.push(0x04); b.push(bt); }
fn w_else(b: u8[>..]&) { b.push(0x05); }
fn w_throw(b: u8[>..]&, tag_idx: i64) { wb_op_u32(b, 0x08, tag_idx); }
fn w_end(b: u8[>..]&) { b.push(0x0B); }
fn w_br(b: u8[>..]&, depth: i64) { wb_op_u32(b, 0x0C, depth); }
fn w_br_table(b: u8[>..]&, labels: const i64[:], other: i64) {
    b.push(0x0E);
    wb_u32(b, labels.len);
    for label in labels { wb_u32(b, label); }
    wb_u32(b, other);
}
fn w_br_if(b: u8[>..]&, depth: i64) { wb_op_u32(b, 0x0D, depth); }
fn w_return(b: u8[>..]&) { b.push(0x0F); }
fn w_call(b: u8[>..]&, func_idx: i64) { wb_op_u32(b, 0x10, func_idx); }
fn w_call_indirect(b: u8[>..]&, type_idx: i64, table_idx: i64) {
    wb_op_u32(b, 0x11, type_idx); wb_u32(b, table_idx);
}
fn w_return_call(b: u8[>..]&, func_idx: i64) { wb_op_u32(b, 0x12, func_idx); }
fn w_return_call_indirect(b: u8[>..]&, type_idx: i64, table_idx: i64) {
    wb_op_u32(b, 0x13, type_idx); wb_u32(b, table_idx);
}
fn w_try_table_catch(b: u8[>..]&, bt: u8, tag_idx: i64, label_depth: i64) {
    b.push(0x1F);
    b.push(bt);
    b.push(0x01); // 1 catch clause
    b.push(0x00); // catch (0x00)
    wb_u32(b, tag_idx);
    wb_u32(b, label_depth);
}
fn w_drop(b: u8[>..]&) { b.push(0x1A); }
fn w_select(b: u8[>..]&) { b.push(0x1B); }

fn w_local_get(b: u8[>..]&, idx: i64) { wb_op_u32(b, 0x20, idx); }
fn w_local_set(b: u8[>..]&, idx: i64) { wb_op_u32(b, 0x21, idx); }
fn w_local_tee(b: u8[>..]&, idx: i64) { wb_op_u32(b, 0x22, idx); }
fn w_global_get(b: u8[>..]&, idx: i64) { wb_op_u32(b, 0x23, idx); }
fn w_global_set(b: u8[>..]&, idx: i64) { wb_op_u32(b, 0x24, idx); }

fn w_i32_load(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x28, 2, offset); }
fn w_i64_load(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x29, 3, offset); }
fn w_i64_load32_u(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x35, 2, offset); }
fn w_f32_load(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x2A, 2, offset); }
fn w_f64_load(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x2B, 3, offset); }
fn w_i32_load8_s(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x2C, 0, offset); }
fn w_i32_load8_u(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x2D, 0, offset); }
fn w_i32_load16_s(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x2E, 1, offset); }
fn w_i32_load16_u(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x2F, 1, offset); }
fn w_i32_store(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x36, 2, offset); }
fn w_i64_store(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x37, 3, offset); }
fn w_f32_store(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x38, 2, offset); }
fn w_f64_store(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x39, 3, offset); }
fn w_i32_store8(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x3A, 0, offset); }
fn w_i32_store16(b: u8[>..]&, offset: i64) { wb_op_mem(b, 0x3B, 1, offset); }
fn w_memory_size(b: u8[>..]&) { b.push(0x3F); b.push(0x00); }
fn w_memory_grow(b: u8[>..]&) { b.push(0x40); b.push(0x00); }
fn w_memory_copy(b: u8[>..]&) { b.push(0xFC); b.push(10); b.push(0x00); b.push(0x00); }
fn w_simd(b: u8[>..]&, op: i64) { b.push(0xFD); wb_u32(b, op); }
fn w_memory_fill(b: u8[>..]&) { b.push(0xFC); b.push(11); b.push(0x00); }

// Copy from passive segment zero: (address, segment offset, size).
fn w_memory_init(b: u8[>..]&) { b.push(0xFC); b.push(8); b.push(0x00); b.push(0x00); }

fn w_i32_const(b: u8[>..]&, v: i64) { wb_op_s32(b, 0x41, v); }
fn w_i64_const(b: u8[>..]&, v: i64) { wb_op_s64(b, 0x42, v); }
fn w_f64_const(b: u8[>..]&, v: f64) { b.push(0x44); wb_f64(b, v); }

// i32 comparisons & arithmetic.
fn w_i32_eqz(b: u8[>..]&) { b.push(0x45); }
fn w_i32_eq(b: u8[>..]&) { b.push(0x46); }
fn w_i32_ne(b: u8[>..]&) { b.push(0x47); }
fn w_i32_lt_s(b: u8[>..]&) { b.push(0x48); }
fn w_i32_lt_u(b: u8[>..]&) { b.push(0x49); }
fn w_i32_gt_s(b: u8[>..]&) { b.push(0x4A); }
fn w_i32_gt_u(b: u8[>..]&) { b.push(0x4B); }
fn w_i32_le_s(b: u8[>..]&) { b.push(0x4C); }
fn w_i32_le_u(b: u8[>..]&) { b.push(0x4D); }
fn w_i32_ge_s(b: u8[>..]&) { b.push(0x4E); }
fn w_i32_ge_u(b: u8[>..]&) { b.push(0x4F); }

fn w_i64_eqz(b: u8[>..]&) { b.push(0x50); }
fn w_i64_eq(b: u8[>..]&) { b.push(0x51); }
fn w_i64_ne(b: u8[>..]&) { b.push(0x52); }
fn w_i64_lt_s(b: u8[>..]&) { b.push(0x53); }
fn w_i64_lt_u(b: u8[>..]&) { b.push(0x54); }
fn w_i64_gt_s(b: u8[>..]&) { b.push(0x55); }
fn w_i64_gt_u(b: u8[>..]&) { b.push(0x56); }
fn w_i64_le_s(b: u8[>..]&) { b.push(0x57); }
fn w_i64_le_u(b: u8[>..]&) { b.push(0x58); }
fn w_i64_ge_s(b: u8[>..]&) { b.push(0x59); }
fn w_i64_ge_u(b: u8[>..]&) { b.push(0x5A); }

fn w_f64_eq(b: u8[>..]&) { b.push(0x61); }
fn w_f64_ne(b: u8[>..]&) { b.push(0x62); }
fn w_f64_lt(b: u8[>..]&) { b.push(0x63); }
fn w_f64_gt(b: u8[>..]&) { b.push(0x64); }
fn w_f64_le(b: u8[>..]&) { b.push(0x65); }
fn w_f64_ge(b: u8[>..]&) { b.push(0x66); }

fn w_i32_clz(b: u8[>..]&) { b.push(0x67); }
fn w_i32_popcnt(b: u8[>..]&) { b.push(0x69); }
fn w_i32_add(b: u8[>..]&) { b.push(0x6A); }
fn w_i32_sub(b: u8[>..]&) { b.push(0x6B); }
fn w_i32_mul(b: u8[>..]&) { b.push(0x6C); }
fn w_i32_div_s(b: u8[>..]&) { b.push(0x6D); }
fn w_i32_div_u(b: u8[>..]&) { b.push(0x6E); }
fn w_i32_rem_s(b: u8[>..]&) { b.push(0x6F); }
fn w_i32_rem_u(b: u8[>..]&) { b.push(0x70); }
fn w_i32_and(b: u8[>..]&) { b.push(0x71); }
fn w_i32_or(b: u8[>..]&) { b.push(0x72); }
fn w_i32_xor(b: u8[>..]&) { b.push(0x73); }
fn w_i32_shl(b: u8[>..]&) { b.push(0x74); }
fn w_i32_shr_s(b: u8[>..]&) { b.push(0x75); }
fn w_i32_shr_u(b: u8[>..]&) { b.push(0x76); }

fn w_i64_ctz(b: u8[>..]&) { b.push(0x7A); }
fn w_i64_popcnt(b: u8[>..]&) { b.push(0x7B); }
fn w_i64_add(b: u8[>..]&) { b.push(0x7C); }
fn w_i64_sub(b: u8[>..]&) { b.push(0x7D); }
fn w_i64_mul(b: u8[>..]&) { b.push(0x7E); }
fn w_i64_div_s(b: u8[>..]&) { b.push(0x7F); }
fn w_i64_div_u(b: u8[>..]&) { b.push(0x80); }
fn w_i64_rem_s(b: u8[>..]&) { b.push(0x81); }
fn w_i64_rem_u(b: u8[>..]&) { b.push(0x82); }
fn w_i64_and(b: u8[>..]&) { b.push(0x83); }
fn w_i64_or(b: u8[>..]&) { b.push(0x84); }
fn w_i64_xor(b: u8[>..]&) { b.push(0x85); }
fn w_i64_shl(b: u8[>..]&) { b.push(0x86); }
fn w_i64_shr_s(b: u8[>..]&) { b.push(0x87); }
fn w_i64_shr_u(b: u8[>..]&) { b.push(0x88); }

fn w_f64_abs(b: u8[>..]&) { b.push(0x99); }
fn w_f64_neg(b: u8[>..]&) { b.push(0x9A); }
fn w_f64_ceil(b: u8[>..]&) { b.push(0x9B); }
fn w_f64_floor(b: u8[>..]&) { b.push(0x9C); }
fn w_f64_trunc(b: u8[>..]&) { b.push(0x9D); }
fn w_f64_nearest(b: u8[>..]&) { b.push(0x9E); }
fn w_f64_sqrt(b: u8[>..]&) { b.push(0x9F); }
fn w_f64_add(b: u8[>..]&) { b.push(0xA0); }
fn w_f64_sub(b: u8[>..]&) { b.push(0xA1); }
fn w_f64_mul(b: u8[>..]&) { b.push(0xA2); }
fn w_f64_div(b: u8[>..]&) { b.push(0xA3); }
fn w_f64_min(b: u8[>..]&) { b.push(0xA4); }
fn w_f64_max(b: u8[>..]&) { b.push(0xA5); }
fn w_f64_copysign(b: u8[>..]&) { b.push(0xA6); }

fn w_i32_wrap_i64(b: u8[>..]&) { b.push(0xA7); }
fn w_i64_extend_i32_s(b: u8[>..]&) { b.push(0xAC); }
fn w_i64_extend_i32_u(b: u8[>..]&) { b.push(0xAD); }
fn w_f32_demote_f64(b: u8[>..]&) { b.push(0xB6); }
fn w_f64_convert_i32_s(b: u8[>..]&) { b.push(0xB7); }
fn w_f64_convert_i32_u(b: u8[>..]&) { b.push(0xB8); }
fn w_f64_convert_i64_s(b: u8[>..]&) { b.push(0xB9); }
fn w_f64_convert_i64_u(b: u8[>..]&) { b.push(0xBA); }
fn w_f64_promote_f32(b: u8[>..]&) { b.push(0xBB); }
fn w_i64_reinterpret_f64(b: u8[>..]&) { b.push(0xBD); }
fn w_f64_reinterpret_i64(b: u8[>..]&) { b.push(0xBF); }
fn w_i32_trunc_sat_f64_s(b: u8[>..]&) { b.push(0xFC); b.push(2); }
fn w_i32_trunc_sat_f64_u(b: u8[>..]&) { b.push(0xFC); b.push(3); }
fn w_i64_trunc_f64_s(b: u8[>..]&) { b.push(0xB0); }
fn w_i64_trunc_sat_f64_s(b: u8[>..]&) { b.push(0xFC); b.push(6); }
fn w_i64_trunc_sat_f64_u(b: u8[>..]&) { b.push(0xFC); b.push(7); }

// Structured module builder.
struct WasmSpan {
    start: i64 = 0,
    len: i64 = 0,
}

struct WasmDataSeg {
    offset: i64 = 0,
    start: i64 = 0,
    len: i64 = 0,
    strings: bool = false,
}

struct WasmGlobalDef {
    valtype: u8 = WT_I32,
    mutable: bool = true,
    init_i32: i64 = 0,
    init_i64: i64 = 0,
}

struct WasmExportDef {
    name_start: i64 = 0,
    name_len: i64 = 0,
    kind: u8 = DESC_FUNC,
    idx: i64 = 0,
}

root struct WasmModule {
    // Type section entries.
    type_bytes: u8[>..] = [],
    types: WasmSpan[>..] = [],
    // Import section entries (all function imports).
    import_bytes: u8[>..] = [],
    imports: WasmSpan[>..] = [],
    import_types: i64[>..] = [],
    // Defined functions: type index & encoded body bytes.
    func_types: i64[>..] = [],
    code_bytes: u8[>..] = [],
    code_spans: WasmSpan[>..] = [],
    // Globals.
    globals: WasmGlobalDef[>..] = [],
    // Tags (tag type indices).
    tag_types: i64[>..] = [],
    // Indirect call table function indices (active elem at offset 0).
    table_funcs: i64[>..] = [],
    table_extra: i64 = 0, // Null slots populated by lazy code chunks.
    // Exports.
    export_names: u8[>..] = [],
    exports: WasmExportDef[>..] = [],
    // Data segments.
    data_bytes: u8[>..] = [],
    data_segs: WasmDataSeg[>..] = [],
    // One passive segment at index zero holds every table that is only
    // copied into memory on demand. Offsets into it are stable.
    passive_bytes: u8[>..] = [],
    // Memory initial pages.
    shared: bool = false,
    min_pages: i64 = 1,
    // How deep JavaScript calls are. A throw leaves it as it was where it
    // happened, so whoever catches restores it.
    g_depth: i64 = -1,
    own_depth: bool = false, // The next body restores it on its own.
    unread: i64 = 0,         // bodies with a handler that wb_skip can't read
}

// State the Wasm32 ceiling explicitly. Without a maximum, standalone
// wtime can stop memory.grow at 64 MiB even on a larger host.
fn wb_memory_type(out: u8[>..]&, wm: const WasmModule&) {
    out.push(if wm.shared { 0x03 } else { 0x01 });
    wb_u32(out, wm.min_pages);
    wb_u32(out, 65536);
}

fn wm_add_type(wm: WasmModule&, params: const u8[:], results: const u8[:]) -> i64 {
    var tmp: u8[>..] = [];
    tmp.push(0x60);
    wb_u32(tmp, params.len);
    tmp.append(params);
    wb_u32(tmp, results.len);
    tmp.append(results);
    // Deduplicate identical function types!
    for i in wm.types.len {
        let sp = wm.types[i];
        if sp.len == tmp.len && wm.type_bytes[sp.start..sp.start + sp.len] == tmp[..] {
            return i;
        }
    }
    let idx = wm.types.len;
    let start = wm.type_bytes.len;
    wm.type_bytes.append(tmp[..]);
    wm.types.push(WasmSpan { start: start, len: tmp.len });
    return idx;
}

fn wm_add_import_func(wm: WasmModule&, mod_name: const u8[:], field_name: const u8[:], type_idx: i64) -> i64 {
    let idx = wm.imports.len;
    wm.import_types.push(type_idx);
    let start = wm.import_bytes.len;
    wb_name(wm.import_bytes, mod_name);
    wb_name(wm.import_bytes, field_name);
    wm.import_bytes.push(DESC_FUNC);
    wb_u32(wm.import_bytes, type_idx);
    wm.imports.push(WasmSpan { start: start, len: wm.import_bytes.len - start });
    return idx;
}

fn wm_reserve_func(wm: WasmModule&, type_idx: i64) -> i64 {
    let fidx = wm.imports.len + wm.func_types.len;
    wm.func_types.push(type_idx);
    wm.code_spans.push(WasmSpan { start: 0, len: 0 });
    return fidx;
}

// Number of parameters of a defined function.
fn wm_params(wm: const WasmModule&, def_idx: i64) -> i64 {
    var pos = wm.types[wm.func_types[def_idx]].start + 1;
    return wb_leb(wm.type_bytes[..], pos);
}

// Save the depth of calls at the start of a body and restore it where a
// handler starts, behind the block that the try_table names.
fn wb_restore_depth(wm: WasmModule&, body: const u8[:], mark: i64, out: u8[>..]&) -> bool {
    var maybe = false;
    for c in body { if c == 0x1f { maybe = true; break; } }
    if !maybe { return false; }
    w_global_get(out, wm.g_depth); w_local_set(out, mark);
    var open: bool[>..] = []; // whether a handler follows the block
    var found = false;
    var copied: i64 = 0;
    var pos: i64 = 0;
    while pos < body.len {
        let op = body[pos];
        let arg = wb_skip(body, pos);
        if arg < 0 || op == 11 && open.len == 0 || op == 0x1f && arg >= open.len { wm.unread += 1; return false; }
        if op == 0x1f { open[open.len - 1 - arg] = true; found = true; }
        if (op >= 2 && op <= 4) || op == 0x1f { open.push(false); }
        else if op == 11 {
            if open[open.len - 1] {
                out.append(body[copied..pos]);
                copied = pos;
                w_local_get(out, mark); w_global_set(out, wm.g_depth);
            }
            open.pop();
        }
    }
    out.append(body[copied..]);
    return found;
}

fn wm_set_func_body(wm: WasmModule&, fidx: i64, locals_i32: i64, locals_i64: i64, locals_f64: i64, body: const u8[:]) {
    let def_idx = fidx - wm.imports.len;
    let start = wm.code_bytes.len;
    let mark = wm_params(wm, def_idx) + locals_i32 + locals_i64 + locals_f64;
    var restored: u8[>..] = [];
    let catches = wm.g_depth >= 0 && !wm.own_depth && wb_restore_depth(wm, body, mark, restored);
    wm.own_depth = false;
    var groups: i64 = if catches { 1 } else { 0 };
    if locals_i32 > 0 { groups += 1; }
    if locals_i64 > 0 { groups += 1; }
    if locals_f64 > 0 { groups += 1; }
    wb_u32(wm.code_bytes, groups);
    if locals_i32 > 0 { wb_u32(wm.code_bytes, locals_i32); wm.code_bytes.push(WT_I32); }
    if locals_i64 > 0 { wb_u32(wm.code_bytes, locals_i64); wm.code_bytes.push(WT_I64); }
    if locals_f64 > 0 { wb_u32(wm.code_bytes, locals_f64); wm.code_bytes.push(WT_F64); }
    if catches { wm.code_bytes.push(0x01); wm.code_bytes.push(WT_I32); }
    wm.code_bytes.append(if catches { restored[..] } else { body });
    wm.code_bytes.push(0x0B); // end function
    wm.code_spans[def_idx] = WasmSpan { start: start, len: wm.code_bytes.len - start };
}

fn wm_add_global_i32(wm: WasmModule&, mutable: bool, init: i64) -> i64 {
    let idx = wm.globals.len;
    wm.globals.push(WasmGlobalDef { valtype: WT_I32, mutable: mutable, init_i32: init, init_i64: 0 });
    return idx;
}

fn wm_add_global_i64(wm: WasmModule&, mutable: bool, init: i64) -> i64 {
    let idx = wm.globals.len;
    wm.globals.push(WasmGlobalDef { valtype: WT_I64, mutable: mutable, init_i32: 0, init_i64: init });
    return idx;
}

fn wm_add_tag(wm: WasmModule&, type_idx: i64) -> i64 {
    let idx = wm.tag_types.len;
    wm.tag_types.push(type_idx);
    return idx;
}

fn wm_add_table_func(wm: WasmModule&, fidx: i64) -> i64 {
    let slot = wm.table_funcs.len;
    wm.table_funcs.push(fidx);
    return slot;
}

fn wm_add_export(wm: WasmModule&, name: const u8[:], kind: u8, idx: i64) {
    let start = wm.export_names.len;
    wm.export_names.append(name);
    wm.exports.push(WasmExportDef { name_start: start, name_len: name.len, kind: kind, idx: idx });
}

// Consecutive string records own the padding up to the next aligned
// header. Only include those zeros when cheaper than another segment.
// Never fill gaps between unrelated or out-of-order data segments.
fn wm_add_string(wm: WasmModule&, offset: i64, hash: u64, bytes: const u8[:], inline_bytes: bool) {
    var start = wm.data_bytes.len;
    if wm.data_segs.len > 0 {
        let last = wm.data_segs.len - 1;
        let seg = wm.data_segs[last];
        let gap = offset - seg.offset - seg.len;
        if seg.strings && gap >= 0 && gap <= 5 {
            wm.data_bytes.resize(start + gap, 0);
            start = seg.start;
        }
    }
    if start == wm.data_bytes.len {
        wm.data_segs.push(WasmDataSeg { offset: offset, start: start, strings: true });
    }
    for i in 4 { wm.data_bytes.push(((bytes.len >> (8*i)) & 255) as! u8); }
    for i in 4 { wm.data_bytes.push(((hash >> (8*i)) & 255) as! u8); }
    if inline_bytes { wm.data_bytes.append(bytes); }
    wm.data_segs[wm.data_segs.len - 1].len = wm.data_bytes.len - start;
}

fn wm_add_data(wm: WasmModule&, offset: i64, bytes: const u8[:]) {
    if bytes.len == 0 { return; }
    let start = wm.data_bytes.len;
    wm.data_bytes.append(bytes);
    wm.data_segs.push(WasmDataSeg { offset: offset, start: start, len: bytes.len });
}

fn wm_emit(wm: const WasmModule&, out: u8[>..]&) {
    // Magic + version 1.
    out.append("\x00asm\x01\x00\x00\x00");
    var sec: u8[>..] = [];

    // 1. Type section.
    if wm.types.len > 0 {
        sec.clear();
        wb_u32(sec, wm.types.len);
        sec.append(wm.type_bytes[..]);
        wb_sec(out, SEC_TYPE, sec[..]);
    }
    // 2. Import section.
    if wm.imports.len > 0 {
        sec.clear();
        wb_u32(sec, wm.imports.len);
        sec.append(wm.import_bytes[..]);
        wb_sec(out, SEC_IMPORT, sec[..]);
    }
    // 3. Function section.
    if wm.func_types.len > 0 {
        sec.clear();
        wb_u32(sec, wm.func_types.len);
        for ti in wm.func_types { wb_u32(sec, ti); }
        wb_sec(out, SEC_FUNCTION, sec[..]);
    }
    // 4. Table section (funcref indirect table if needed).
    if wm.table_funcs.len > 0 {
        sec.clear();
        wb_u32(sec, 1);
        sec.push(WT_FUNCREF);
        sec.push(0x00); // min only
        wb_u32(sec, wm.table_funcs.len + wm.table_extra);
        wb_sec(out, SEC_TABLE, sec[..]);
    }
    // 5. Memory section.
    sec.clear();
    wb_u32(sec, 1);
    wb_memory_type(sec, wm);
    wb_sec(out, SEC_MEMORY, sec[..]);

    // 13. Tag section (must appear before Global/Export/Code in Wasm binary order: between Memory and Global!).
    if wm.tag_types.len > 0 {
        sec.clear();
        wb_u32(sec, wm.tag_types.len);
        for ti in wm.tag_types {
            sec.push(0x00); // exception attribute
            wb_u32(sec, ti);
        }
        wb_sec(out, SEC_TAG, sec[..]);
    }

    // 6. Global section.
    if wm.globals.len > 0 {
        sec.clear();
        wb_u32(sec, wm.globals.len);
        for g in wm.globals {
            sec.push(g.valtype);
            sec.push(if g.mutable { 1 } else { 0 });
            if g.valtype == WT_I32 {
                w_i32_const(sec, g.init_i32);
            } else {
                w_i64_const(sec, g.init_i64);
            }
            w_end(sec);
        }
        wb_sec(out, SEC_GLOBAL, sec[..]);
    }

    // 7. Export section.
    if wm.exports.len > 0 {
        sec.clear();
        wb_u32(sec, wm.exports.len);
        for e in wm.exports {
            wb_name(sec, wm.export_names[e.name_start..e.name_start + e.name_len]);
            sec.push(e.kind);
            wb_u32(sec, e.idx);
        }
        wb_sec(out, SEC_EXPORT, sec[..]);
    }

    // 9. Element section.
    if wm.table_funcs.len > 0 {
        sec.clear();
        wb_u32(sec, 1);
        sec.push(0x00); // active segment, table 0
        w_i32_const(sec, 0);
        w_end(sec);
        wb_u32(sec, wm.table_funcs.len);
        for fi in wm.table_funcs { wb_u32(sec, fi); }
        wb_sec(out, SEC_ELEMENT, sec[..]);
    }

    // memory.init needs the segment count before the code section.
    let passive = if wm.passive_bytes.len > 0 { 1 } else { 0 };
    if passive > 0 {
        sec.clear();
        wb_u32(sec, wm.data_segs.len + 1);
        wb_sec(out, SEC_DATA_COUNT, sec[..]);
    }

    // Function bodies dominate large bundles. Measure their prefixes
    // first so we can write directly into the final module.
    if wm.code_spans.len > 0 {
        var size = wb_u32_size(wm.code_spans.len);
        for sp in wm.code_spans { size += wb_u32_size(sp.len) + sp.len; }
        out.push(SEC_CODE);
        wb_u32(out, size);
        wb_u32(out, wm.code_spans.len);
        for sp in wm.code_spans {
            wb_u32(out, sp.len);
            out.append(wm.code_bytes[sp.start..sp.start + sp.len]);
        }
    }

    // Measure active segments so the payload only travels from data_bytes
    // to the output. The signed LEB width of an i32 offset equals the
    // unsigned width after folding its sign into the low bit.
    if wm.data_segs.len + passive > 0 {
        var size = wb_u32_size(wm.data_segs.len + passive);
        if passive > 0 { size += 1 + wb_u32_size(wm.passive_bytes.len) + wm.passive_bytes.len; }
        for ds in wm.data_segs {
            let offset: i64 = ds.offset as! i32;
            let folded = if offset < 0 { -2 * offset - 1 } else { 2 * offset };
            // Memory zero, i32.const, end, and the two immediates.
            size += 3 + wb_u32_size(folded) + wb_u32_size(ds.len) + ds.len;
        }
        out.push(SEC_DATA);
        wb_u32(out, size);
        wb_u32(out, wm.data_segs.len + passive);
        if passive > 0 {
            out.push(0x01);
            wb_u32(out, wm.passive_bytes.len);
            out.append(wm.passive_bytes[..]);
        }
        for ds in wm.data_segs {
            out.push(0x00); // active memory 0
            w_i32_const(out, ds.offset);
            w_end(out);
            wb_u32(out, ds.len);
            out.append(wm.data_bytes[ds.start..ds.start + ds.len]);
        }
    }
}

// Input is the encoder's own instruction stream, never an external Wasm
// binary. For an i64 constant only the end of the LEB is needed.
fn wb_leb(code: const u8[:], pos: i64&) -> i64 {
    var value: i64 = 0;
    var shift: i64 = 0;
    while pos < code.len {
        let byte = code[pos];
        pos += 1;
        if shift < 32 { value |= ((byte & 127) as i64) << shift; }
        if byte < 128 { break; }
        shift += 7;
    }
    return value;
}

// Read one instruction from an encoder-owned body. Return the immediate
// for single-operand instructions, the catch depth for try_table, or the
// outermost label of a br_table.
// Bail out on any instruction outside the emitted subset.
fn wb_next(code: const u8[:], pos: i64&) -> i64 {
    let op = code[pos];
    pos += 1;
    if op == 0x10 || op == 0x12 || (op >= 0x20 && op <= 0x24) ||
       (op >= 2 && op <= 4) || op == 8 || op == 12 || op == 13 || (op >= 0x3f && op <= 0x42) {
        return wb_leb(code, pos);
    } else if op == 0x11 || op == 0x13 || (op >= 0x28 && op <= 0x3e) {
        let _a = wb_leb(code, pos); let _b = wb_leb(code, pos);
    } else if op == 0x0e {
        let count = wb_leb(code, pos);
        var furthest: i64 = 0;
        for _ in count+1 { furthest = max(furthest, wb_leb(code, pos)); }
        return furthest;
    } else if op == 0x1f {
        // w_try_table_catch emits one typed catch.
        let _block = wb_leb(code, pos);
        if wb_leb(code, pos) != 1 || wb_leb(code, pos) != 0 { return -1; }
        let _tag = wb_leb(code, pos); return wb_leb(code, pos);
    } else if op == 0x44 { pos += 8; }
    else if op == 0xfc {
        let sub = wb_leb(code, pos);
        if sub == 8 || sub == 10 { pos += 2; }
        else if sub == 11 { pos += 1; }
        else if sub > 7 { return -1; }
    } else if op != 0 && op != 1 && op != 5 && op != 11 && op != 15 &&
              op != 0x1a && op != 0x1b && (op < 0x45 || op > 0xc4) { return -1; }
    return 0;
}

// wb_next for any body of the runtime, which also uses shared memory and
// vectors.
fn wb_skip(code: const u8[:], pos: i64&) -> i64 {
    let op = code[pos];
    if op != 0xfd && op != 0xfe { return wb_next(code, pos); }
    pos += 1;
    let sub = wb_leb(code, pos);
    if op == 0xfe {
        if sub == 3 { pos += 1; return 0; } // fence
    } else {
        if sub == 12 || sub == 13 { pos += 16; return 0; }
        if sub >= 21 && sub <= 34 { pos += 1; return 0; }
        if sub > 11 && (sub < 84 || sub > 93) { return 0; }
    }
    let _align = wb_leb(code, pos); let _offset = wb_leb(code, pos);
    if op == 0xfd && sub >= 84 && sub <= 91 { pos += 1; }
    return 0;
}

struct StackLabel {
    height: i64 = 0,
    results: i64 = 0,
}

// Operand count change of one instruction without control flow.
fn wm_stack_delta(wm: const WasmModule&, op: u8, arg: i64) -> i64 {
    if op == 0x10 {
        let ty = if arg < wm.imports.len { wm.import_types[arg] } else { wm.func_types[arg - wm.imports.len] };
        return wm_type_delta(wm, ty);
    }
    if op == 0x20 || op == 0x23 || op == 0x3f || (op >= 0x41 && op <= 0x44) { return 1; }
    if op == 0x21 || op == 0x24 || op == 0x1a || op == 0x0d { return -1; }
    if op == 0x1b || (op >= 0x36 && op <= 0x3e) { return -2; }
    // Comparisons and binary arithmetic. The gaps are unary.
    if (op >= 0x46 && op <= 0x4f) || (op >= 0x51 && op <= 0x66) ||
       (op >= 0x6a && op <= 0x78) || (op >= 0x7c && op <= 0x8a) ||
       (op >= 0x92 && op <= 0x98) || (op >= 0xa0 && op <= 0xa6) { return -1; }
    return 0;
}

fn wm_type_delta(wm: const WasmModule&, ty: i64) -> i64 {
    var pos = wm.types[ty].start + 1;
    let params = wb_leb(wm.type_bytes[..], pos);
    pos += params;
    return wb_leb(wm.type_bytes[..], pos) - params;
}

// Report for each span whether the operand stack is empty where it starts.
// Spans must be in order and leave the stack as they found it. An unknown
// instruction leaves the rest unproven.
fn wm_empty_stack(wm: const WasmModule&, code: const u8[:], spans: const WasmSpan[:], empty: bool[>..]&) {
    empty.clear();
    empty.resize(spans.len, false);
    var labels: StackLabel[>..] = [];
    var height: i64 = 0;
    var next: i64 = 0;
    var pos: i64 = 0;
    while next < spans.len && pos < code.len {
        if pos == spans[next].start {
            empty[next] = height == 0;
            pos += spans[next].len;
            next += 1;
            continue;
        }
        let at = pos;
        let op = code[pos];
        let arg = wb_next(code, pos);
        if arg < 0 { return; }
        if (op >= 2 && op <= 4) || op == 0x1f {
            if op == 4 { height -= 1; }
            // Encoder-owned blocks have no parameters and at most one result.
            let bt = code[at + 1] as! i64;
            if bt < 0x40 { return; }
            labels.push(StackLabel { height: height, results: if bt == WT_VOID { 0 } else { 1 } });
        } else if op == 5 {
            if labels.len == 0 { return; }
            height = labels[labels.len - 1].height;
        } else if op == 11 {
            // A resumable body gets its outermost void blocks later.
            if labels.len == 0 { height = 0; continue; }
            height = labels[labels.len - 1].height + labels[labels.len - 1].results;
            labels.pop();
        } else if op == 0x11 {
            var imm = at + 1;
            height += wm_type_delta(wm, wb_leb(code, imm)) - 1;
        } else if op == 0xfc {
            // Only the saturating conversions keep their operand count.
            if code[at + 1] >= 8 { height -= 3; }
        } else {
            // Code after a jump is unreachable up to the next label end,
            // which sets the height again.
            height += wm_stack_delta(wm, op, arg);
        }
    }
}

// Remove the marked spans. With `keep_size`, only blank them, because
// other tables already refer to offsets in this body.
fn wb_drop_spans(code: u8[>..]&, spans: WasmSpan[>..]&, keep: const bool[:], keep_size: bool) {
    var out: u8[>..] = [];
    var left: WasmSpan[>..] = [];
    var pos: i64 = 0;
    for i in spans.len {
        let span = spans[i];
        out.append(code[pos..span.start]);
        if keep[i] {
            left.push(WasmSpan { start: out.len, len: span.len });
            out.append(code[span.start..span.start + span.len]);
        } else if keep_size {
            for _ in span.len { w_nop(out); }
        }
        pos = span.start + span.len;
    }
    out.append(code[pos..]);
    code.clear();
    code.append(out[..]);
    spans.clear();
    spans.append(left[..]);
}
