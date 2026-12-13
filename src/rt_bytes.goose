// Uint8Array codecs. Decode directly into the view, committing only
// validated chunks. ASCII input keeps byte and UTF-16 read counts equal.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_bigint;
import rt_buffer;
import rt_typed;

fn bytes_invalid(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid encoded byte string"); w_end(b);
}

fn bytes_alphabet(kind: i64) -> const u8[:] {
    if kind == 0 { return "0123456789abcdef"; }
    if kind == 1 { return "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"; }
    return "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
}

// Params 0 string pointer, 1 destination, 2 capacity, 3 alphabet (low
// bits), strict (4) or stop-before-partial (8). Return written:read.
fn emit_byte_decode(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    var table: u8[>..] = [];
    table.resize(768, 255);
    for kind in 3 {
        let alphabet = bytes_alphabet(kind);
        for i in alphabet.len { table[kind * 256 + (alphabet[i] as i64)] = i as u8; }
        if kind == 0 {
            for i in 6 { table[65 + i] = (10 + i) as u8; }
        } else {
            let space: i64[5] = [9, 10, 12, 13, 32];
            for ch in space { table[kind * 256 + ch] = 64; }
            table[kind * 256 + 61] = 65;
        }
    }
    let base = rt.data_end; wm_add_data(wm, base, table[..]); rt.data_end += table.len;
    // 4 input length, 5 cursor, 6 written, 7 committed read, 8 alphabet
    // table, 9 accumulator, 10 digits, 11 digit, 12 padding, 13 scratch.
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 4);
    w_local_get(b, 3); w_i32_const(b, 3); w_i32_and(b); w_i32_const(b, 8); w_i32_shl(b); w_local_set(b, 8);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 6); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 5); w_local_get(b, 4); w_i32_eq(b);
        w_if(b, WT_VOID);
            // End of input. A complete unpadded group is already committed.
            w_local_get(b, 10); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 5); w_local_set(b, 7); w_br(b, 3); w_end(b);
            w_local_get(b, 10); w_local_get(b, 12); w_i32_add(b); w_i32_const(b, 4); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_const(b, 8); w_i32_and(b); w_br_if(b, 3);
                w_local_get(b, 3); w_i32_const(b, 4); w_i32_and(b); w_local_get(b, 12); w_i32_or(b);
                w_local_get(b, 10); w_i32_const(b, 2); w_i32_lt_u(b); w_i32_or(b); bytes_invalid(b, wm, rt, m);
            w_end(b);
            // Two or three digits leave four or two unused low bits.
            w_i32_const(b, 8); w_local_get(b, 10); w_i32_const(b, 2); w_i32_mul(b); w_i32_sub(b); w_local_set(b, 13);
            w_local_get(b, 3); w_i32_const(b, 4); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i32_const(b, 1); w_local_get(b, 13); w_i32_shl(b);
                w_i32_const(b, 1); w_i32_sub(b); w_i32_and(b); bytes_invalid(b, wm, rt, m);
            w_end(b);
            w_local_get(b, 9); w_local_get(b, 13); w_i32_shr_u(b); w_local_set(b, 9);
            w_local_get(b, 10); w_i32_const(b, 3); w_i32_eq(b);
            w_if(b, WT_VOID); bytes_store(b, 8); w_end(b);
            bytes_store(b, 0);
            w_local_get(b, 5); w_local_set(b, 7); w_br(b, 2);
        w_end(b);
        w_local_get(b, 8); w_local_get(b, 0); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8);
        w_i32_add(b); w_i32_load8_u(b, base); w_local_set(b, 11);
        big_step(b, 5, 1);
        w_local_get(b, 11); w_i32_const(b, 64); w_i32_eq(b); w_br_if(b, 0);
        w_local_get(b, 11); w_i32_const(b, 65); w_i32_eq(b);
        w_if(b, WT_VOID);
            big_step(b, 12, 1);
            w_local_get(b, 10); w_i32_const(b, 2); w_i32_lt_u(b);
            w_local_get(b, 10); w_local_get(b, 12); w_i32_add(b); w_i32_const(b, 4); w_i32_gt_u(b);
            w_i32_or(b); bytes_invalid(b, wm, rt, m);
            w_br(b, 1);
        w_end(b);
        w_local_get(b, 12); w_local_get(b, 11); w_i32_const(b, 63); w_i32_gt_u(b); w_i32_or(b);
        bytes_invalid(b, wm, rt, m);
        w_local_get(b, 8); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_const(b, 4); w_i32_shl(b); w_local_get(b, 11); w_i32_or(b); w_local_set(b, 9);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_and(b); w_br_if(b, 1);
            bytes_store(b, 0);
        w_else(b);
            // If another digit requires more space, leave the entire
            // incomplete group unconsumed.
            w_local_get(b, 10); w_local_get(b, 2); w_local_get(b, 6); w_i32_sub(b); w_i32_gt_u(b); w_br_if(b, 2);
            w_local_get(b, 9); w_i32_const(b, 6); w_i32_shl(b); w_local_get(b, 11); w_i32_or(b); w_local_set(b, 9);
            big_step(b, 10, 1);
            w_local_get(b, 10); w_i32_const(b, 4); w_i32_lt_u(b); w_br_if(b, 1);
            bytes_store(b, 16); bytes_store(b, 8); bytes_store(b, 0);
            w_i32_const(b, 0); w_local_set(b, 10);
        w_end(b);
        w_local_get(b, 5); w_local_set(b, 7); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 6); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b);
    w_local_get(b, 7); w_i64_extend_i32_u(b); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_byte_decode, 10, 0, 0, b[..]);
}

fn bytes_store(b: u8[>..]&, shift: i64) {
    w_local_get(b, 1); w_local_get(b, 6); w_i32_add(b); w_local_get(b, 9);
    if shift != 0 { w_i32_const(b, shift); w_i32_shr_u(b); }
    w_i32_store8(b, 0); big_step(b, 6, 1);
}

// Params 0 data pointer, 1 length, 2 alphabet, 3 omitPadding.
// 4 output buffer, 5 read, 6 written, 7 alphabet pointer, 8 bit width,
// 9 accumulator, 10 number of pending bits.
fn emit_byte_encode(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    let base = rt.data_end;
    for kind in 3 { wm_add_data(wm, base + 64 * kind, bytes_alphabet(kind)); }
    rt.data_end += 192;
    w_local_get(b, 1); w_i32_const(b, 1073741820); w_i32_gt_u(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Byte string too large"); w_end(b);
    w_local_get(b, 1); w_i32_const(b, 2); w_i32_mul(b); w_i32_const(b, 4); w_i32_add(b);
    w_call(b, rt.fn_alloc); w_local_set(b, 4);
    w_local_get(b, 2); w_i32_const(b, 6); w_i32_shl(b); w_local_set(b, 7);
    w_i32_const(b, 6); w_i32_const(b, 4); w_local_get(b, 2); w_select(b); w_local_set(b, 8);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 10); w_local_get(b, 8); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_const(b, 8); w_i32_shl(b); w_local_set(b, 9);
            w_local_get(b, 5); w_local_get(b, 1); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 0); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 0);
                w_i32_or(b); w_local_set(b, 9); big_step(b, 5, 1);
            w_else(b);
                w_local_get(b, 10); w_i32_eqz(b); w_br_if(b, 3); big_step(b, 5, 1);
            w_end(b);
            big_step(b, 10, 8);
        w_end(b);
        w_local_get(b, 10); w_local_get(b, 8); w_i32_sub(b); w_local_set(b, 10);
        w_local_get(b, 4); w_local_get(b, 6); w_i32_add(b);
        w_local_get(b, 7); w_local_get(b, 9); w_local_get(b, 10); w_i32_shr_u(b);
        w_i32_const(b, 63); w_i32_const(b, 15); w_local_get(b, 2); w_select(b); w_i32_and(b);
        w_i32_add(b); w_i32_load8_u(b, base); w_i32_store8(b, 0); big_step(b, 6, 1);
        w_local_get(b, 5); w_local_get(b, 1); w_i32_gt_u(b); w_br_if(b, 1);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 2); w_i32_eqz(b); w_local_get(b, 3); w_i32_or(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 6); w_i32_const(b, 3); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 4); w_local_get(b, 6); w_i32_add(b); w_i32_const(b, 61); w_i32_store8(b, 0);
            big_step(b, 6, 1); w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
    w_local_get(b, 4); w_local_get(b, 6); w_call(b, rt.fn_str_alloc);
    wm_set_func_body(wm, rt.fn_byte_encode, 7, 0, 0, b[..]);
}

fn byte_option(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, name: const u8[:], choices: const u8[:][:], slot: i64) {
    w_local_get(b, 16); w_push_static_str(b, wm, rt, m, name); w_call(b, rt.fn_prop_get);
    w_local_tee(b, 17); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_block(b, WT_VOID);
            w_has_tag_local(b, 17, TAG_STR);
            w_if(b, WT_VOID);
                for i in choices.len {
                    w_local_get(b, 17); w_push_static_str(b, wm, rt, m, choices[i]); w_call(b, rt.fn_seq);
                    w_if(b, WT_VOID); w_i32_const(b, if slot == 13 { 1 + i } else { i * 4 }); w_local_set(b, slot); w_br(b, 2); w_end(b);
                }
            w_end(b);
            w_type_error(b, wm, rt, m, "Invalid Base64 option");
        w_end(b);
    w_end(b);
}

// Even IDs are hex and odd IDs are Base64. 13 holds the alphabet and
// 14 the last-chunk policy (decode) or the padding flag (encode).
fn emit_byte_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_typed_range(b, BI_FROM_HEX, BI_TO_BASE64);
    w_local_get(b, 0); w_i32_const(b, BI_FROM_HEX); w_i32_sub(b); w_i32_const(b, 1); w_i32_and(b); w_local_set(b, 13);
    w_local_get(b, 0); w_i32_const(b, BI_SET_HEX); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        buffer_brand(b, wm, rt, m, 1, 9, OK_TARR);
        w_local_get(b, 9); w_i32_load(b, 28); w_i32_const(b, TAK_U8); w_i32_ne(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected Uint8Array"); w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_TO_HEX); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 40); w_i32_load(b, 20); w_i32_const(b, OF_IMMUTABLE); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Immutable Uint8Array"); w_end(b);
        w_end(b);
    w_end(b);
    w_bi_arg(b, 0); w_local_set(b, 15);
    w_local_get(b, 0); w_i32_const(b, BI_TO_HEX); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a string"); w_end(b);
        w_bi_arg(b, 1); w_local_set(b, 16);
    w_else(b); w_local_get(b, 15); w_local_set(b, 16); w_end(b);
    w_local_get(b, 13); w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected options object"); w_end(b);
        let alphabets: const u8[:][2] = ["base64", "base64url"];
        byte_option(b, wm, rt, m, "alphabet", alphabets[..], 13);
        w_bi_case(b, BI_TO_BASE64);
            w_local_get(b, 16); w_push_static_str(b, wm, rt, m, "omitPadding"); w_call(b, rt.fn_prop_get);
            w_call(b, rt.fn_to_bool); w_local_set(b, 14);
        w_else(b);
            let policies: const u8[:][3] = ["loose", "strict", "stop-before-partial"];
            byte_option(b, wm, rt, m, "lastChunkHandling", policies[..], 14);
        w_end(b);
    w_end(b);
    // Option getters can detach or resize the backing buffer.
    w_local_get(b, 0); w_i32_const(b, BI_SET_HEX); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_typed_validate(b, wm, rt, m);
        w_local_get(b, 9); w_i32_load(b, 32); w_local_set(b, 10);
        w_local_get(b, 0); w_i32_const(b, BI_TO_HEX); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_local_get(b, 8); w_local_get(b, 13); w_local_get(b, 14); w_call(b, rt.fn_byte_encode); w_return(b);
        w_end(b);
    w_else(b);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_tee(b, 8);
        w_call(b, rt.fn_alloc); w_local_set(b, 10);
    w_end(b);
    w_local_get(b, 13); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_string_length(b, rt, 15); w_i32_const(b, 1); w_i32_and(b); bytes_invalid(b, wm, rt, m);
    w_end(b);
    w_local_get(b, 15); w_i32_wrap_i64(b); w_local_get(b, 10); w_local_get(b, 8);
    w_local_get(b, 13); w_local_get(b, 14); w_i32_or(b); w_call(b, rt.fn_byte_decode);
    w_local_tee(b, 18); w_i64_const(b, 32); w_i64_shr_u(b); w_i32_wrap_i64(b); w_local_set(b, 8);
    w_local_get(b, 0); w_i32_const(b, BI_SET_HEX); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_i32_const(b, TAK_U8); w_local_set(b, 12); w_typed_new_like(b, rt);
        w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 32);
        w_local_get(b, 10); w_local_get(b, 8); w_memory_copy(b);
    w_else(b);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        for i in 2 {
            w_local_get(b, 19); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, if i == 0 { "read" } else { "written" });
            if i == 0 { w_local_get(b, 18); w_i32_wrap_i64(b); } else { w_local_get(b, 8); }
            w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        }
    w_end(b);
    w_local_get(b, 19); w_return(b);
    w_end(b);
}
