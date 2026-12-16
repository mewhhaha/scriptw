// Unicode segmentation uses the root forward break tables. Indices in
// the shared boundary array are UTF-16 offsets with a word flag in bit 0.
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_collection;
import rt_bigint;
import rt_regex;
import rt_pattern;
import rt_intl;
import rt_locale;
import rt_numberformat;
import rt_iterator;
import break_data;

// (scalar buffer, starting UTF-16 index, granularity) -> end * 2 + word flag
fn seg_step(wm: WasmModule&, rt: RtPlan&) {
    var data: u8[>..] = [];
    let base = rt.data_end;
    break_data_bytes(data); wm_add_data(wm, base, data[..]); rt.data_end = rt_align8(base + data.len);
    var b: u8[>..] = [];
    let offsets: i64[3] = [BREAK_TABLE_0,BREAK_TABLE_1,BREAK_TABLE_2];
    for k in 3 {
        rx_eq(b, 2, k); w_if(b, WT_VOID); rx_const(b, 3, base + offsets[k]); w_end(b);
    }
    w_local_get(b, 3); w_i32_load8_u(b, 0); w_local_set(b, 4);
    w_local_get(b, 3); w_i32_load8_u(b, 1); w_local_set(b, 5);
    rx_step(b, 3, 2); rx_load(b, 0, 0, 6);
    w_local_get(b, 2); w_i32_const(b, 5); w_i32_mul(b); w_local_set(b, 2);
    w_local_get(b, 1); w_local_set(b, 7); rx_const(b, 8, 1);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_if(b, WT_VOID);
            rx_const(b, 9, 2); rx_const(b, 5, 0);
        w_else(b);
            w_local_get(b, 7); w_local_get(b, 6); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 14); w_br_if(b, 3); rx_const(b, 14, 1); rx_const(b, 9, 1);
            w_else(b);
                rx_at(b, 0, 7); w_i32_load(b, 4); w_local_tee(b, 10);
                w_i32_const(b, base); w_call(b, rt.fn_unicode_lookup);
                w_local_get(b, 2); w_i32_shr_u(b); w_i32_const(b, 31); w_i32_and(b); w_local_set(b, 9);
                w_local_get(b, 7); w_local_get(b, 10); w_i32_const(b, 65535); w_i32_gt_u(b);
                w_i32_add(b); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
            w_end(b);
        w_end(b);
        w_local_get(b, 3); w_local_get(b, 8); w_local_get(b, 4); w_i32_mul(b); w_i32_add(b);
        w_local_get(b, 9); w_i32_add(b); w_i32_load8_u(b, 3); w_local_tee(b, 8); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 3); w_local_get(b, 8); w_local_get(b, 4); w_i32_mul(b); w_i32_add(b); w_local_tee(b, 10);
        w_i32_load8_u(b, 0); w_local_set(b, 11);
        rx_eq(b, 11, 1); w_if(b, WT_VOID);
            w_local_get(b, 7); w_i32_const(b, 1); w_i32_shl(b); w_local_get(b, 10); w_i32_load8_u(b, 2);
            w_i32_or(b); w_local_set(b, 12);
        w_end(b);
        rx_eq(b, 11, 2); w_local_get(b, 13); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 13); w_i32_const(b, 1); w_i32_shl(b); w_return(b); w_end(b);
        w_local_get(b, 10); w_i32_load8_u(b, 1); w_if(b, WT_VOID);
            w_local_get(b, 7); w_local_set(b, 13);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 12); w_i32_const(b, 1); w_i32_shr_u(b); w_local_get(b, 1); w_i32_le_u(b);
    w_if(b, WT_VOID);
        rx_add(b, 1, 1); rx_at(b, 0, 1); w_i32_load(b, 4); w_i32_const(b, 65535); w_i32_gt_u(b); w_i32_add(b);
        w_i32_const(b, 1); w_i32_shl(b); w_return(b);
    w_end(b);
    w_local_get(b, 12); wm_set_func_body(wm, rt.fn_seg_step, 12, 0, 0, b[..]);
}

fn seg_create(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); rx_string(b, wm, rt, m, 15);
    w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_const(b, 1); w_call(b, rt.fn_rx_units); w_local_set(b, 5);
    rx_load(b, 5, 0, 6); rx_load(b, 8, 16, 7);
    rx_add(b, 6, 1); w_i32_const(b, 2); w_i32_shl(b); w_call(b, rt.fn_alloc); w_local_set(b, 10);
    rx_const(b, 11, 0); rx_const(b, 12, 0); rx_store(b, 10, 0, 11);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 11); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 1);
        rx_at(b, 10, 12); w_local_get(b, 5); w_local_get(b, 11); w_local_get(b, 7); w_call(b, rt.fn_seg_step);
        w_local_tee(b, 11); w_i32_store(b, 4); rx_step(b, 12, 1);
        w_local_get(b, 11); w_i32_const(b, 1); w_i32_shr_u(b); w_local_set(b, 11); w_br(b, 0);
    w_end(b); w_end(b);
    w_global_get(b, rt.g_segments_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
    rx_init(b, 9, 0, OK_SEGMENTS); rx_store(b, 9, 24, 5); rx_store(b, 9, 28, 12);
    w_local_get(b, 9); w_local_get(b, 15); w_i64_store(b, 32); rx_store(b, 9, 40, 10); rx_store(b, 9, 44, 7);
    w_local_get(b, 19); w_return(b);
}

fn seg_record(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_load(b, 9, 40, 6);
    rx_at(b, 6, 5); w_local_tee(b, 10); w_i32_load(b, 0); w_i32_const(b, 1); w_i32_shr_u(b); w_local_set(b, 7);
    rx_load(b, 10, 4, 8);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
    w_local_get(b, 9); w_i32_load(b, 24); w_local_get(b, 7); w_local_get(b, 8); w_i32_const(b, 1); w_i32_shr_u(b);
    w_call(b, rt.fn_rx_slice); w_local_set(b, 18); loc_data_field(b, wm, rt, m, "segment", 18);
    w_local_get(b, 7); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_local_set(b, 18);
    loc_data_field(b, wm, rt, m, "index", 18);
    w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 18); loc_data_field(b, wm, rt, m, "input", 18);
    rx_peek(b, 9, 44, 1); w_if(b, WT_VOID);
        w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE); w_local_get(b, 8); w_i32_const(b, 1); w_i32_and(b); w_select(b);
        w_local_set(b, 18); loc_data_field(b, wm, rt, m, "isWordLike", 18);
    w_end(b);
}

fn seg_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_SEG_ITER);
        w_collection_brand(b, wm, rt, m, OK_SEGMENTS);
        w_global_get(b, rt.g_seg_iter_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
        rx_init(b, 10, 0, OK_SEG_ITER); rx_store(b, 10, 24, 9); rx_init(b, 10, 28, 0);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_SEG_NEXT);
        w_collection_brand(b, wm, rt, m, OK_SEG_ITER);
        rx_load(b, 9, 28, 5); rx_load(b, 9, 24, 6);
        w_local_get(b, 5); w_local_get(b, 6); w_i32_load(b, 28); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_i64_const(b, JS_UNDEF); w_local_set(b, 17); w_i64_const(b, JS_TRUE); w_local_set(b, 18);
        w_else(b);
            w_local_get(b, 9); rx_add(b, 5, 1); w_i32_store(b, 28);
            w_local_get(b, 6); w_local_set(b, 9); seg_record(b, wm, rt, m);
            w_local_get(b, 19); w_local_set(b, 17); w_i64_const(b, JS_FALSE); w_local_set(b, 18);
        w_end(b);
        w_iterator_result(b, wm, rt, m);
    w_end(b);
    w_bi_case(b, BI_SEG_CONTAIN);
        w_collection_brand(b, wm, rt, m, OK_SEGMENTS);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_s(b); w_local_set(b, 7);
        w_local_get(b, 7); w_local_get(b, 9); w_i32_load(b, 24); w_i32_load(b, 0); w_i32_ge_u(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        rx_const(b, 5, 0); rx_load(b, 9, 28, 6); rx_load(b, 9, 40, 8);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_add(b); w_i32_const(b, 1); w_i32_shr_u(b); w_local_set(b, 10);
            rx_at(b, 8, 10); w_i32_load(b, 4); w_i32_const(b, 1); w_i32_shr_u(b); w_local_get(b, 7); w_i32_le_u(b);
            w_if(b, WT_VOID); rx_add(b, 10, 1); w_local_set(b, 5);
            w_else(b); w_local_get(b, 10); w_local_set(b, 6); w_end(b);
            w_br(b, 0);
        w_end(b); w_end(b);
        seg_record(b, wm, rt, m); w_local_get(b, 19); w_return(b);
    w_end(b);
}

fn emit_segmenter(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    seg_step(wm, rt);
    var b: u8[>..] = [];
    let modes: const u8[:][3] = ["grapheme","word","sentence"];
    let fields: const u8[:][2] = ["locale","granularity"];
    seg_methods(b, wm, rt, m);
    intl_service(b, wm, rt, m, BI_SEG_CTOR, rt.g_seg_proto, OK_SEG, 24, 10);
        intl_choice(b, wm, rt, m, "granularity", modes[..], 20);
        intl_default(b, wm, rt, m, 20, "grapheme");
        w_local_get(b, 8); w_local_get(b, 20); w_i64_store(b, 8);
        for k in 3 {
            loc_match(b, wm, rt, m, 20, modes[k]); w_if(b, WT_VOID); rx_init(b, 8, 16, k); w_end(b);
        }
    intl_resolve(b, wm, rt, m, BI_SEG_CTOR, OK_SEG, fields[..]);
    seg_create(b, wm, rt, m); w_i64_const(b, JS_UNDEF);
    wm_set_func_body(wm, rt.fn_seg, 10, 6, 0, b[..]);
}
