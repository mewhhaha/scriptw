// Split already compiled functions. Only the entry owns the JS runtime,
// heap, table and exception tag. Each chunk imports the globals and
// functions it uses from that instance, keeping the original type IDs.
import std;
import os;
import model;
import ir;
import wasm_enc;
import rt_layout;

struct ChunkReloc {
    start: i64,
    end: i64,
    // Imported indices are final. Encode a local function ordinal as
    // -1-ordinal until we know how many imports precede the definitions.
    index: i64,
}

root struct ChunkRefs {
    funcs: i64[>..] = [],
    globals: i64[>..] = [],
    func_ids: i64[>..] = [],
    global_ids: i64[>..] = [],
    relocs: ChunkReloc[>..] = [],
}

fn chunk_index(map: i64[>..]&, ids: i64[>..]&, index: i64) -> i64 {
    if map[index] < 0 { map[index] = ids.len; ids.push(index); }
    return map[index];
}

// Input is the encoder's own instruction stream, never an external Wasm
// binary. For an i64 constant only the end of the LEB is needed.
fn chunk_leb(code: const u8[:], pos: i64&) -> i64 {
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

// A caller already running in this chunk can call any of its definitions
// directly. Other chunks still need the entry's lazy dispatch.
fn chunk_scan(code: const u8[:], refs: ChunkRefs&, first: i64, last: i64) -> bool {
    var pos: i64 = 0;
    let groups = chunk_leb(code, pos);
    for _ in groups { let _n = chunk_leb(code, pos); pos += 1; }
    while pos < code.len {
        let op = code[pos];
        pos += 1;
        if op == 0x10 || op == 0x12 || op == 0x23 || op == 0x24 {
            let start = pos;
            let index = chunk_leb(code, pos);
            var target: i64 = 0;
            if op >= 0x20 { target = chunk_index(refs.globals, refs.global_ids, index); }
            else if index >= first && index <= last { target = -1-(index-first); }
            else { target = chunk_index(refs.funcs, refs.func_ids, index); }
            refs.relocs.push(ChunkReloc { start: start, end: pos, index: target });
        } else if (op >= 2 && op <= 4) || op == 8 || op == 12 || op == 13 ||
                  (op >= 0x20 && op <= 0x22) || (op >= 0x3f && op <= 0x42) {
            let _arg = chunk_leb(code, pos);
        } else if op == 0x11 || op == 0x13 || (op >= 0x28 && op <= 0x3e) {
            let _a = chunk_leb(code, pos); let _b = chunk_leb(code, pos);
        } else if op == 0x0e {
            let count = chunk_leb(code, pos);
            for _ in count+1 { let _label = chunk_leb(code, pos); }
        } else if op == 0x1f {
            // w_try_table_catch emits one typed catch.
            let _block = chunk_leb(code, pos);
            if chunk_leb(code, pos) != 1 || chunk_leb(code, pos) != 0 { return false; }
            let _tag = chunk_leb(code, pos); let _label = chunk_leb(code, pos);
        } else if op == 0x44 { pos += 8; }
        else if op == 0xfc {
            let sub = chunk_leb(code, pos);
            if sub == 10 { pos += 2; }
            else if sub == 11 { pos += 1; }
            else if sub > 7 { return false; }
        } else if op != 0 && op != 1 && op != 5 && op != 11 && op != 15 &&
                  op != 0x1a && op != 0x1b && (op < 0x45 || op > 0xc4) { return false; }
    }
    return pos == code.len;
}

fn chunk_body(code: const u8[:], relocs: const ChunkReloc[:], imports: i64, out: u8[>..]&) {
    var start: i64 = 0;
    for r in relocs {
        out.append(code[start..r.start]);
        wb_u32(out, if r.index < 0 { imports-1-r.index } else { r.index });
        start = r.end;
    }
    out.append(code[start..]);
}

fn chunk_import(imports: u8[>..]&, name: const u8[:], kind: u8) {
    wb_name(imports, "entry"); wb_name(imports, name); imports.push(kind);
}

fn chunk_header(wm: WasmModule&, refs: const ChunkRefs&, exported: bool[>..]&, out: u8[>..]&) {
    out.append("\x00asm\x01\x00\x00\x00");
    var sec: u8[>..] = [];
    wb_u32(sec, wm.types.len);
    sec.append(wm.type_bytes[..]);
    wb_sec(out, SEC_TYPE, sec[..]);
    sec.clear();
    wb_u32(sec, refs.func_ids.len + refs.global_ids.len + 3);
    var name: u8[>..] = [];
    for i in refs.func_ids {
        name.clear(); format(name, "f", i);
        if !exported[i] { wm_add_export(wm, name[..], DESC_FUNC, i); exported[i] = true; }
        chunk_import(sec, name[..], DESC_FUNC);
        wb_u32(sec, if i < wm.imports.len { wm.import_types[i] } else { wm.func_types[i-wm.imports.len] });
    }
    for i in refs.global_ids {
        let g = wm.globals[i];
        let index = refs.funcs.len + i;
        name.clear(); format(name, "g", i);
        if !exported[index] { wm_add_export(wm, name[..], DESC_GLOBAL, i); exported[index] = true; }
        chunk_import(sec, name[..], DESC_GLOBAL);
        sec.push(g.valtype); sec.push(if g.mutable { 1 } else { 0 });
    }
    chunk_import(sec, "exception", DESC_TAG);
    sec.push(0); wb_u32(sec, wm.tag_types[0]);
    chunk_import(sec, "memory", DESC_MEM);
    sec.push(if wm.shared { 3 } else { 0 }); wb_u32(sec, wm.min_pages);
    if wm.shared { wb_u32(sec, 65536); }
    chunk_import(sec, "table", DESC_TABLE);
    sec.push(WT_FUNCREF); sec.push(0); wb_u32(sec, wm.table_funcs.len);
    wb_sec(out, SEC_IMPORT, sec[..]);
}

// The first call and direct calls from other modules reach this typed stub.
fn chunk_stub(wm: WasmModule&, rt: const RtPlan&, index: i64, slot: i64, unit: i64, loader: i64, message: i64) {
    let ty = wm.func_types[index-wm.imports.len];
    // JS entry types have at most six arguments (one-byte LEB arity).
    let argc = wm.type_bytes[wm.types[ty].start+1] as i64;
    var b: u8[>..] = [];
    w_i32_const(b, slot);
    b.push(0x25); wb_u32(b, 0); b.push(0xd1); // table.get 0, ref.is_null
    w_if(b, WT_VOID);
        w_i32_const(b, unit); w_call(b, loader); w_drop(b);
        w_i32_const(b, slot); b.push(0x25); wb_u32(b, 0); b.push(0xd1);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_i64_const(b, message); w_call(b, rt.fn_throw_err);
        w_end(b);
    w_end(b);
    for i in argc { w_local_get(b, i); }
    w_i32_const(b, slot); w_return_call_indirect(b, ty, 0);
    wm_set_func_body(wm, index, 0, 0, 0, b[..]);
}

fn emit_chunks(wm: WasmModule&, rt: const RtPlan&, ir: const IrModule&, m: const Model&, directory: const u8[:], sources: const WasmDataSeg[:], loader: i64, message: i64) -> bool {
    wm_add_export(wm, "table", DESC_TABLE, 0);
    wm_add_export(wm, "exception", DESC_TAG, 0);
    var refs = ChunkRefs {};
    refs.funcs.resize(wm.imports.len + wm.func_types.len, -1);
    refs.globals.resize(wm.globals.len, -1);
    var exported: bool[>..] = [];
    exported.resize(refs.funcs.len + refs.globals.len, false);
    var offsets: i64[>..] = [];
    var code: u8[>..] = [];
    var body: u8[>..] = [];
    var out: u8[>..] = [];
    var sec: u8[>..] = [];
    var path: u8[>..] = [];
    for k in ir.chunks.len {
        let chunk = ir.chunks[k];
        // The generic and optional fast entries are reserved contiguously.
        let first = rt.js_wasm_funcs[chunk.first];
        let last = max(rt.js_wasm_funcs[chunk.last], rt.js_fast_funcs[chunk.last]);
        let count = last-first+1;
        let slot = wm.table_funcs.len + wm.table_extra;
        for i in refs.func_ids { refs.funcs[i] = -1; }
        for i in refs.global_ids { refs.globals[i] = -1; }
        refs.func_ids.clear(); refs.global_ids.clear();
        refs.relocs.clear();
        offsets.clear(); offsets.push(0);
        for i in count {
            let sp = wm.code_spans[first+i-wm.imports.len];
            if !chunk_scan(wm.code_bytes[sp.start..sp.start+sp.len], refs, first, last) { return false; }
            offsets.push(refs.relocs.len);
        }
        code.clear(); wb_u32(code, count);
        for i in count {
            let sp = wm.code_spans[first+i-wm.imports.len];
            body.clear();
            chunk_body(wm.code_bytes[sp.start..sp.start+sp.len], refs.relocs[offsets[i]..offsets[i+1]], refs.func_ids.len, body);
            wb_u32(code, body.len); code.append(body[..]);
            chunk_stub(wm, rt, first+i, slot+i, chunk.unit, loader, message);
        }
        out.clear(); chunk_header(wm, refs, exported, out);
        sec.clear(); wb_u32(sec, count);
        for i in count { wb_u32(sec, wm.func_types[first+i-wm.imports.len]); }
        wb_sec(out, SEC_FUNCTION, sec[..]);
        sec.clear(); wb_u32(sec, 2); sec.push(0);
        w_i32_const(sec, slot); w_end(sec); wb_u32(sec, count);
        for i in count { wb_u32(sec, refs.func_ids.len + i); }
        // Existing closures store a stable table slot. Install the generic
        // definitions in those slots too, bypassing the stub after loading.
        sec.push(0);
        w_i32_const(sec, rt.js_table_slots[chunk.first]); w_end(sec);
        wb_u32(sec, chunk.last-chunk.first+1);
        for i in chunk.last-chunk.first+1 {
            wb_u32(sec, refs.func_ids.len + rt.js_wasm_funcs[chunk.first+i] - first);
        }
        wb_sec(out, SEC_ELEMENT, sec[..]);
        wb_sec(out, SEC_CODE, code[..]);
        let source = sources[k];
        if source.len > 0 {
            sec.clear(); wb_u32(sec, 1); sec.push(0); w_i32_const(sec, source.offset); w_end(sec);
            wb_u32(sec, source.len); sec.append(m.src[source.start..source.start+source.len]);
            wb_sec(out, SEC_DATA, sec[..]);
        }
        wm.table_extra += count;
        path.clear(); path.append(directory); format(path, "/", chunk.unit, ".wasm");
        if !write_file(path[..], out[..]) { return false; }
    }
    return true;
}
