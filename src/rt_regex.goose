// RegExp objects keep their original pattern and flags in internal
// slots. Visible source and flags are prototype accessors.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_bigint;
import rt_collection;
import rt_pattern;
import rt_iterator;

fn rx_snapshot(b: u8[>..]&, pattern: i64, flags: i64, ptr: i64) {
    // Copy an existing pattern and its original flags without invoking
    // RegExp.prototype.toString, which would add literal delimiters.
    w_has_tag_local(b, pattern, TAG_OBJ);
    w_if(b, WT_VOID);
        w_local_get(b, pattern); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i32_load(b, 0); w_i32_const(b, OK_REGEXP); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, flags); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, ptr); w_i32_load(b, 36); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_local_set(b, flags);
            w_end(b);
            w_local_get(b, ptr); w_i32_load(b, 24); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_local_set(b, pattern);
        w_end(b);
    w_end(b);
}

// Only share compiled programs. A collection keeps them, see
// gc_keep_tables. Locals in regex_new: 3 entry, 4 program, 5 source, 6 candidate.
fn w_rx_program(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 9); w_i32_wrap_i64(b); w_local_set(b, 5);
    // Two candidates per hash, the last one added first. Check the flag mask
    // and the entire source.
    w_local_get(b, 9); w_call(b, rt.fn_collection_hash); w_local_get(b, 7); w_i32_xor(b);
    w_i32_const(b, RX_CACHE_SLOTS / 2 - 1); w_i32_and(b); w_i32_const(b, RX_CACHE_ENTRY * 2); w_i32_mul(b);
    w_i32_const(b, rt.rx_cache); w_i32_add(b); w_local_set(b, 3);
    w_block(b, WT_I32);
        for k in 2 {
            let at = k * RX_CACHE_ENTRY;
            w_block(b, WT_VOID);
                w_local_get(b, 3); w_i32_load(b, at); w_local_tee(b, 6); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 3); w_i32_load(b, at + 4); w_local_get(b, 7); w_i32_ne(b); w_br_if(b, 0);
                w_local_get(b, 5); w_local_get(b, 6); w_call(b, rt.fn_str_eq); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 3); w_i32_load(b, at + 8); w_br(b, 1);
            w_end(b);
        }
        // A syntax error must leave the entries untouched.
        w_local_get(b, 5); w_local_get(b, 7); w_call(b, rt.fn_rx_compile); w_local_set(b, 4);
        w_local_get(b, 3); w_local_get(b, 3); w_i64_load(b, 0); w_i64_store(b, RX_CACHE_ENTRY);
        w_local_get(b, 3); w_local_get(b, 3); w_i32_load(b, 8); w_i32_store(b, RX_CACHE_ENTRY + 8);
        rx_store(b, 3, 0, 5); rx_store(b, 3, 4, 7); rx_store(b, 3, 8, 4);
        w_local_get(b, 4);
    w_end(b);
}

// rt_regex_new(pat_val: i64, flags_val: i64) -> i64 (TAG_OBJ kind=OK_REGEXP)
fn emit_rt_regex_new(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // params: 0=pat, 1=flags; locals i32: 2=ptr, 3=fp, 4=flen, 5=i, 6=c, 7=fmask; local i64: 8=obj, 9=ps, 10=fs
    rx_snapshot(b, 0, 1, 2);
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, ""); w_local_set(b, 0); w_end(b);
    w_local_get(b, 0); rx_string(b, wm, rt, m, 9);
    w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, ""); w_local_set(b, 10);
    w_else(b); w_local_get(b, 1); rx_string(b, wm, rt, m, 10);
    w_end(b);
    w_local_get(b, 10); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_local_set(b, 4);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 3); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 6);
        w_block(b, WT_VOID);
            let flags: const u8[:] = "dgimsuvy";
            for k in 8 {
                rx_eq(b, 6, flags[k]); w_if(b, WT_VOID);
                    let mask = rx_flag_mask(k);
                    w_local_get(b, 7); w_i32_const(b, if k == 5 || k == 6 { 96 } else { mask }); w_i32_and(b);
                    w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Duplicate or incompatible RegExp flag"); w_end(b);
                    w_local_get(b, 7); w_i32_const(b, mask); w_i32_or(b); w_local_set(b, 7); w_br(b, 1);
                w_end(b);
            }
            big_error(b, wm, rt, m, 4, "Invalid RegExp flag");
        w_end(b);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
        w_br(b, 0);
    w_end(b); w_end(b);
    // Keep the input and decoded view at 48 and 52 on this instance.
    w_i32_const(b, RX_OBJECT_BYTES); w_call(b, rt.fn_alloc); w_local_tee(b, 2);
    w_global_get(b, rt.g_regex_proto); w_i32_store(b, 4);
    w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_local_set(b, 8);
    w_local_get(b, 2); w_i32_const(b, OK_REGEXP); w_i32_store(b, 0);
    w_local_get(b, 2); w_global_get(b, rt.g_regex_ctor); w_i32_store(b, 44);
    w_local_get(b, 2); w_local_get(b, 9); w_i32_wrap_i64(b); w_i32_store(b, 24);
    w_local_get(b, 2); w_local_get(b, 7); w_i32_store(b, 28);
    w_local_get(b, 2); w_i32_const(b, 0); w_i32_store(b, 32);
    w_local_get(b, 2); w_local_get(b, 10); w_i32_wrap_i64(b); w_i32_store(b, 36);
    w_local_get(b, 2); w_rx_program(b, rt); w_i32_store(b, 40);
    w_local_get(b, 2); w_push_static_str(b, wm, rt, m, "lastIndex");
    w_i64_const(b, 0); w_i32_const(b, PDF_WRITABLE); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 8);
    wm_set_func_body(wm, rt.fn_regex_new, 6, 3, 0, b[..]);
}

fn rx_field(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, owner: i64, key: const u8[:], value: i64) {
    w_local_get(b, owner); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, key);
    w_local_get(b, value); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
}

// Populate captures and /d indices in source order. A nonparticipating
// duplicate name must not overwrite an earlier matching alternative.
fn rx_captures(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, indices: bool) {
    let dst = if indices { 16 } else { 15 };
    w_local_get(b, 3); w_i32_load(b, 4); w_i32_const(b, 1); w_i32_add(b); w_call(b, rt.fn_new_arr); w_local_set(b, dst);
    w_i64_const(b, JS_UNDEF); w_local_set(b, 17);
    rx_load(b, 3, 8, 8);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 8); w_i32_load(b, 20); w_i32_add(b); w_local_set(b, 9);
        rx_load(b, 9, 0, 10); rx_load(b, 9, 4, 11);
        rx_eq(b, 11, -1);
        w_if(b, WT_I64); w_i64_const(b, JS_UNDEF);
        w_else(b);
            if indices {
                w_i32_const(b, 2); w_call(b, rt.fn_new_arr);
                for k in 2 {
                    w_local_get(b, 10 + k); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_arr_push);
                }
            } else {
                w_local_get(b, 10); w_i32_eqz(b);
                w_local_get(b, 11); rx_view_len(b, 4); w_i32_eq(b); w_i32_and(b);
                w_if(b, WT_I64); w_local_get(b, 14);
                w_else(b); w_local_get(b, 4); w_local_get(b, 10); w_local_get(b, 11); w_call(b, rt.fn_rx_slice); w_end(b);
            }
        w_end(b); w_local_set(b, 18);
        // The array was made with room for every capture.
        w_local_get(b, dst); w_i32_wrap_i64(b); w_local_tee(b, 13);
        w_local_get(b, 13); w_i32_load(b, 24); w_local_tee(b, 12); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 24);
        w_local_get(b, 13); w_i32_load(b, 32); w_local_get(b, 12); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
        w_local_get(b, 18); w_i64_store(b, 0);
        w_local_get(b, 8); w_i32_load(b, 48); w_local_tee(b, 12);
        w_if(b, WT_VOID);
            w_local_get(b, 17); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_set(b, 17); w_end(b);
            w_local_get(b, 12); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_local_set(b, 19);
            w_local_get(b, 17); w_i32_wrap_i64(b); w_local_get(b, 19); w_call(b, rt.fn_prop_find_own); w_i32_eqz(b);
            w_local_get(b, 18); w_i64_const(b, JS_UNDEF); w_i64_ne(b); w_i32_or(b);
            w_if(b, WT_VOID);
                w_local_get(b, 17); w_i32_wrap_i64(b); w_local_get(b, 19); w_local_get(b, 18);
                w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_end(b);
        w_end(b);
        w_local_get(b, 8); w_local_get(b, 3); w_i32_load(b, 8); w_i32_eq(b);
        w_if(b, WT_VOID); rx_load(b, 3, 12, 8); w_else(b); rx_load(b, 8, 52, 8); w_end(b);
        w_local_get(b, 8); w_br_if(b, 0);
    w_end(b); w_end(b);
    if !indices {
        // A table for the three properties below and for "indices".
        w_local_get(b, dst); w_i32_wrap_i64(b); w_local_tee(b, 13);
        w_i32_const(b, 4 * PROP_ENTRY_SIZE); w_call(b, rt.fn_alloc); w_local_tee(b, 12); w_i32_store(b, 8);
        rx_init(b, 13, 12, 3); rx_init(b, 13, 16, 4);
        w_local_get(b, 5); w_i32_load(b, 16); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, 18);
        let keys: const u8[:][3] = ["index", "input", "groups"];
        let values: i64[3] = [18, 14, 17];
        for i in 3 {
            let entry = i * PROP_ENTRY_SIZE;
            w_local_get(b, 12); w_push_static_str(b, wm, rt, m, keys[i]); w_i64_store(b, entry);
            w_local_get(b, 12); w_local_get(b, values[i]); w_i64_store(b, entry + 8);
            w_local_get(b, 12); w_i64_const(b, PDF_DEFAULT); w_i64_store(b, entry + PROP_FLAGS);
        }
    } else {
        rx_field(b, wm, rt, m, dst, "groups", 17);
    }
}

// Look for a byte that can start a match. Without one the input needs no
// UTF-16 view. Leaves the enclosing block two levels up on a miss.
fn rx_reject(b: u8[>..]&, rt: const RtPlan&) {
    // 3 pattern, 7 index, 8 screen, 9 cursor, 10 end, 11 byte, 14 string
    rx_screen(b, rt, 3, 8, 9);
    w_local_get(b, 14); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 10);
    w_local_get(b, 8); w_i32_const(b, RX_SCREEN_START); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 7); w_br_if(b, 2);
        w_local_get(b, 10); w_i32_eqz(b); w_i32_eqz(b); w_local_set(b, 10);
    w_end(b);
    w_local_get(b, 8); w_i32_const(b, RX_SCREEN_SET); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 10); w_local_get(b, 9); w_i32_add(b); w_local_set(b, 10);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 9); w_local_get(b, 10); w_i32_ge_u(b); w_br_if(b, 4);
            w_local_get(b, 9); w_i32_load8_u(b, 8); w_local_tee(b, 11); w_i32_const(b, 128); w_i32_lt_u(b);
            w_if(b, WT_I32); rx_bit(b, 3, RX_SCREEN_BITS, 11);
            w_else(b); w_local_get(b, 8); w_i32_const(b, RX_SCREEN_WIDE); w_i32_and(b); w_end(b);
            w_br_if(b, 1);
            rx_step(b, 9, 1); w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
}

// The matcher state for the first match at or after an index, or zero.
fn emit_rx_find(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 regexp, 1 string, 2 index, 3 pattern, 4 view, 5 flags, 7 index, 8..13 scratch, 14 string
    w_local_get(b, 1); w_local_set(b, 14); w_local_get(b, 2); w_local_set(b, 7);
    rx_load(b, 0, 40, 3); rx_load(b, 0, 28, 5);
    w_block(b, WT_VOID);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 12);
        w_local_get(b, 3); w_i32_load(b, RX_NATIVE);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_local_get(b, 12); w_local_get(b, 2); w_call(b, rt.fn_rx_native);
            w_local_tee(b, 8); w_i32_const(b, -1); w_i32_ne(b);
            w_if(b, WT_VOID);
                rx_store(b, 0, 48, 12); w_local_get(b, 0); rx_add(b, 12, 1); w_i32_store(b, 52);
                w_local_get(b, 8); w_return(b);
            w_end(b);
        w_end(b);
        // Reuse the UTF-16 view on consecutive global matches. Input strings
        // are immutable and each RegExp owns a single cached view.
        w_local_get(b, 12); w_local_get(b, 0); w_i32_load(b, 48); w_i32_ne(b);
        w_local_get(b, 0); w_i32_load(b, 52); w_i32_const(b, 1); w_i32_and(b); w_i32_or(b);
        w_if(b, WT_VOID);
            // Screen new inputs before allocating a UTF-16 view.
            w_local_get(b, 3); w_i32_load(b, 48);
            w_if(b, WT_VOID);
                w_local_get(b, 12); rx_add(b, 3, 48); w_i32_const(b, 0);
                w_call(b, rt.fn_str_index_of); w_i32_const(b, -1); w_i32_eq(b); w_br_if(b, 2);
            w_end(b);
            rx_reject(b, rt);
            // Several expressions often look at the same string in turn.
            w_local_get(b, 5); w_i32_const(b, 96); w_i32_and(b); w_i32_eqz(b); w_local_set(b, 13);
            w_local_get(b, 12); w_global_get(b, rt.g_rx_text); w_i32_eq(b);
            w_local_get(b, 13); w_global_get(b, rt.g_rx_mode); w_i32_eq(b); w_i32_and(b);
            w_if(b, WT_VOID); w_global_get(b, rt.g_rx_view); w_local_set(b, 4);
            w_else(b);
                w_local_get(b, 12); w_local_get(b, 13); w_i32_eqz(b); w_call(b, rt.fn_rx_units); w_local_tee(b, 4);
                w_global_set(b, rt.g_rx_view);
                w_local_get(b, 13); w_global_set(b, rt.g_rx_mode); w_local_get(b, 12); w_global_set(b, rt.g_rx_text);
            w_end(b);
            rx_store(b, 0, 52, 4); rx_store(b, 0, 48, 12);
        w_else(b); rx_load(b, 0, 52, 4); w_end(b);
        w_local_get(b, 3); w_local_get(b, 4); w_local_get(b, 7); w_return_call(b, rt.fn_rx_run);
    w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_rx_find, 11, 1, 0, b[..]);
}

// Match from lastIndex and update it, without building a result. That
// property is the first one of every RegExp and can't be reconfigured.
fn emit_rx_step(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 regexp, 1 string, 2 entry, 3 flags, 4 index, 5 state, 6 regexp value, 7 lastIndex
    w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_local_set(b, 6);
    rx_load(b, 0, 8, 2); w_local_get(b, 2); w_i64_load(b, 8); w_local_set(b, 7);
    w_is_num_local(b, 7);
    w_if(b, WT_F64); w_local_get(b, 7); w_f64_reinterpret_i64(b);
    w_else(b); w_local_get(b, 7); w_call(b, rt.fn_to_num); w_end(b);
    w_i32_trunc_sat_f64_u(b); w_local_set(b, 4);
    // ToLength can recompile the receiver, changing both slots.
    w_local_get(b, 0); w_i32_load(b, 28); w_i32_const(b, 129); w_i32_and(b); w_local_tee(b, 3); w_i32_eqz(b);
    w_if(b, WT_VOID); rx_const(b, 4, 0); w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 4); w_call(b, rt.fn_rx_find); w_local_set(b, 5);
    w_local_get(b, 3);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_if(b, WT_I32); w_local_get(b, 5); w_i32_load(b, 20); w_else(b); w_i32_const(b, 0); w_end(b);
        w_local_set(b, 4);
        rx_load(b, 0, 8, 2);
        w_local_get(b, 2); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_WRITABLE); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 2); w_local_get(b, 4); w_f64_convert_i32_u(b); w_f64_store(b, 8);
        w_else(b); rx_set_index(b, wm, rt, m, 6, 4); w_end(b);
    w_end(b);
    w_local_get(b, 5);
    w_if(b, WT_VOID); w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 5); w_call(b, rt.fn_rx_record); w_drop(b); w_end(b);
    w_local_get(b, 5);
    wm_set_func_body(wm, rt.fn_rx_step, 4, 2, 0, b[..]);
}

fn emit_rt_regex_exec(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 receiver, 1 argument, 2 object, 3 pattern, 4 input, 5 state,
    // 6..13 scratch, 14 string, 15 result, 16 indices
    w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected RegExp receiver"); w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_REGEXP); w_i32_ne(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected RegExp receiver"); w_end(b);
    w_local_get(b, 1); rx_string(b, wm, rt, m, 14);
    w_local_get(b, 2); w_local_get(b, 14); w_call(b, rt.fn_rx_step); w_local_tee(b, 5); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_NULL); w_return(b); w_end(b);
    rx_load(b, 2, 40, 3); rx_load(b, 2, 52, 4);
    rx_captures(b, wm, rt, m, false);
    w_local_get(b, 2); w_i32_load(b, 28); w_i32_const(b, 16); w_i32_and(b);
    w_if(b, WT_VOID); rx_captures(b, wm, rt, m, true); rx_field(b, wm, rt, m, 15, "indices", 16); w_end(b);
    w_local_get(b, 15);
    wm_set_func_body(wm, rt.fn_regex_exec, 12, 6, 0, b[..]);
}

// Push whether v is a RegExp whose methods and properties are all the
// original ones, so that no lookup on it can be observed.
fn rx_plain(b: u8[>..]&, rt: const RtPlan&, v: i64, tmp: i64) {
    w_has_tag_local(b, v, TAG_OBJ);
    w_if(b, WT_I32);
        w_local_get(b, v); w_i32_wrap_i64(b); w_local_tee(b, tmp); w_i32_load(b, 0); w_i32_const(b, OK_REGEXP); w_i32_eq(b);
        w_local_get(b, tmp); w_i32_load(b, 4); w_global_get(b, rt.g_regex_proto); w_i32_eq(b); w_i32_and(b);
        w_local_get(b, tmp); w_i32_load(b, 12); w_i32_const(b, 1); w_i32_eq(b); w_i32_and(b);
        w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_I32);
            // The only own property is lastIndex, a number that can change.
            w_local_get(b, tmp); w_i32_load(b, 8); w_local_tee(b, tmp); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_WRITABLE); w_i32_and(b);
            w_local_get(b, tmp); w_i64_load(b, 8); w_i64_const(b, TAG_PRIM); w_i64_lt_u(b); w_i32_and(b);
        w_else(b); w_i32_const(b, 0); w_end(b);
    w_else(b); w_i32_const(b, 0); w_end(b);
}

fn rx_out(b: u8[>..]&, c: i64) {
    w_local_get(b, 4); w_i32_const(b, c); w_i32_store8(b, 0);
    w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 4);
}

fn rx_hex(b: u8[>..]&, digits: i64) {
    rx_out(b, if digits == 2 { 120 } else { 117 });
    for k in digits {
        w_local_get(b, 4); w_local_get(b, 5); w_i32_const(b, (digits - k - 1) * 4); w_i32_shr_u(b);
        w_i32_const(b, 15); w_i32_and(b); w_local_tee(b, 6);
        w_i32_const(b, 48); w_i32_const(b, 87); w_local_get(b, 6); w_i32_const(b, 10); w_i32_lt_u(b);
        w_select(b); w_i32_add(b); w_i32_store8(b, 0);
        w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 4);
    }
}

// Mode 0 escapes a pattern for .source, mode 1 quotes literal text for
// RegExp.escape. Decode once so a surrogate pair stays a single scalar.
fn emit_rt_regex_escape(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 string, 1 mode, 2 byte length, 3 offset, 4 output cursor, 5
    // scalar, 6/7 scratch, 8 base, 9 previous backslash, 10 in class
    w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 2); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_if(b, WT_I64); w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY);
        w_else(b); w_push_static_str(b, wm, rt, m, "(?:)"); w_end(b); w_return(b);
    w_end(b);
    w_local_get(b, 2); w_i32_const(b, 357913941); w_i32_gt_u(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "RegExp string too long"); w_end(b);
    w_local_get(b, 2); w_i32_const(b, 6); w_i32_mul(b); w_call(b, rt.fn_alloc);
    w_local_tee(b, 8); w_local_set(b, 4);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_read_wtf8(b);
        rx_eq(b, 5, 10); rx_eq(b, 5, 13); w_i32_or(b); rx_between(b, 5, 8232, 8233); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_eqz(b); w_if(b, WT_VOID); rx_out(b, 92); w_end(b);
            w_i32_const(b, 0); w_local_set(b, 9);
            rx_eq(b, 5, 10); w_if(b, WT_VOID); rx_out(b, 110); w_br(b, 2); w_end(b);
            rx_eq(b, 5, 13); w_if(b, WT_VOID); rx_out(b, 114); w_br(b, 2); w_end(b);
            rx_hex(b, 4); w_br(b, 1);
        w_end(b);
        w_local_get(b, 1);
        w_if(b, WT_VOID);
            let controls: i64[3] = [9, 11, 12];
            let codes: i64[3] = [116, 118, 102];
            for k in 3 {
                rx_eq(b, 5, controls[k]); w_if(b, WT_VOID);
                    rx_out(b, 92); rx_out(b, codes[k]); w_br(b, 2);
                w_end(b);
            }
            rx_between(b, 5, 48, 57); rx_between(b, 5, 65, 90); w_i32_or(b);
            rx_between(b, 5, 97, 122); w_i32_or(b); rx_eq(b, 3, 1); w_i32_and(b);
            let punct: i64[18] = [44,45,61,60,62,35,38,33,37,58,59,64,126,39,96,34,32,160];
            for v in punct { rx_eq(b, 5, v); w_i32_or(b); }
            w_if(b, WT_VOID); rx_out(b, 92); rx_hex(b, 2); w_br(b, 2); w_end(b);
            rx_between(b, 5, 8192, 8202); rx_between(b, 5, 55296, 57343); w_i32_or(b);
            let space: i64[5] = [5760,8239,8287,12288,65279];
            for v in space { rx_eq(b, 5, v); w_i32_or(b); }
            w_if(b, WT_VOID); rx_out(b, 92); rx_hex(b, 4); w_br(b, 2); w_end(b);
            let syntax: i64[14] = [94,36,92,46,42,43,63,40,41,91,93,123,125,124];
            rx_eq(b, 5, 47);
            for v in syntax { rx_eq(b, 5, v); w_i32_or(b); }
            w_if(b, WT_VOID); rx_out(b, 92); w_end(b);
        w_else(b);
            w_local_get(b, 9); w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 9);
            w_else(b);
                rx_eq(b, 5, 92); w_local_set(b, 9);
                rx_eq(b, 5, 91); w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 10); w_end(b);
                rx_eq(b, 5, 93); w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 10); w_end(b);
                rx_eq(b, 5, 47); w_local_get(b, 10); w_i32_eqz(b); w_i32_and(b);
                w_if(b, WT_VOID); rx_out(b, 92); w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 4); w_local_get(b, 5); w_call(b, rt.fn_encode_point); w_local_set(b, 4);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 8); w_local_get(b, 4); w_local_get(b, 8); w_i32_sub(b); w_call(b, rt.fn_str_alloc);
    wm_set_func_body(wm, rt.fn_regex_escape, 9, 0, 0, b[..]);
}

// Keep the existing g/i/m/s bits used by the matcher while exposing
// properties in the order required by RegExp.prototype.flags.
fn rx_flag_mask(k: i64) -> i64 {
    let bits: i64[8] = [16,1,2,4,8,32,64,128];
    return bits[k];
}

fn rx_flag_name(k: i64) -> const u8[:] {
    let keys: const u8[:][8] = ["hasIndices","global","ignoreCase","multiline","dotAll","unicode","unicodeSets","sticky"];
    return keys[k];
}

fn w_regex_accessors(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_REGEX_ESCAPE);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "RegExp.escape requires a string"); w_end(b);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_const(b, 1); w_call(b, rt.fn_regex_escape); w_return(b);
    w_end(b);
    w_is_objlike_local(b, 1); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected RegExp object"); w_end(b);
    w_bi_case(b, BI_REGEX_FLAGS);
        // Keep the result in a local across observable getter calls.
        w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_local_set(b, 15);
        let flags: const u8[:] = "dgimsuvy";
        for k in 8 {
            w_local_get(b, 1); w_push_static_str(b, wm, rt, m, rx_flag_name(k)); w_call(b, rt.fn_prop_get);
            w_call(b, rt.fn_to_bool); w_if(b, WT_VOID);
                w_local_get(b, 15); w_push_static_str(b, wm, rt, m, flags[k..k + 1]);
                w_call(b, rt.fn_str_concat); w_local_set(b, 15);
            w_end(b);
        }
        w_local_get(b, 15); w_return(b);
    w_end(b);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_global_get(b, rt.g_regex_proto); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_bi_case(b, BI_REGEX_SOURCE); w_push_static_str(b, wm, rt, m, "(?:)"); w_return(b); w_end(b);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    w_local_get(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_REGEXP); w_i32_ne(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Incompatible RegExp receiver"); w_end(b);
    w_bi_case(b, BI_REGEX_SOURCE);
        w_local_get(b, 9); w_i32_load(b, 24); w_i32_const(b, 0); w_call(b, rt.fn_regex_escape); w_return(b);
    w_end(b);
    for k in 8 {
        w_bi_case(b, BI_REGEX_FLAG + k);
            w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE);
            w_local_get(b, 9); w_i32_load(b, 28); w_i32_const(b, rx_flag_mask(k)); w_i32_and(b); w_select(b); w_return(b);
        w_end(b);
    }
}

// RegExp algorithms use abstract ToString, including the error when
// conversion of an object returns a Symbol.
fn rx_string(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, dst: i64) {
    w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, dst);
    w_has_tag_local(b, dst, TAG_SYM);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot convert symbol to string"); w_end(b);
    w_local_get(b, dst); w_call(b, rt.fn_to_str); w_local_set(b, dst);
}

fn rx_last_key(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, obj: i64) {
    w_local_get(b, obj); w_push_static_str(b, wm, rt, m, "lastIndex");
}

fn rx_set_index(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, obj: i64, pos: i64) {
    rx_last_key(b, wm, rt, m, obj);
    if pos < 0 { w_i64_const(b, 0); }
    else { w_local_get(b, pos); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); }
    w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
}

fn rx_invoke(b: u8[>..]&, rt: const RtPlan&, receiver: i64, arg: i64, sp: i64) {
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, sp); w_local_get(b, arg); w_i64_store(b, 0);
    w_local_get(b, sp); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, receiver); w_local_get(b, sp); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call); w_local_get(b, sp); w_global_set(b, rt.g_arg_sp);
}

// RegExpExec re-reads exec for every match, including custom matchers.
fn emit_rt_regex_dispatch(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    rx_plain(b, rt, 0, 2);
    w_if(b, WT_VOID); w_local_get(b, 0); w_local_get(b, 1); w_return_call(b, rt.fn_regex_exec); w_end(b);
    w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "exec"); w_call(b, rt.fn_prop_get); w_local_set(b, 3);
    w_has_tag_local(b, 3, TAG_FN);
    w_if(b, WT_VOID);
        w_local_get(b, 3); rx_invoke(b, rt, 0, 1, 2); w_local_set(b, 3);
        w_is_objlike_local(b, 3); w_local_get(b, 3); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_local_get(b, 3); w_return(b); w_end(b);
        w_type_error(b, wm, rt, m, "RegExp exec must return an object or null");
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_regex_exec);
    wm_set_func_body(wm, rt.fn_regex_dispatch, 1, 1, 0, b[..]);
}

fn rx_contains(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, flags: i64, flag: const u8[:]) {
    w_local_get(b, flags); w_i32_wrap_i64(b); w_i32_const(b, rt_static_str(wm, rt, m, flag));
    w_i32_const(b, 0); w_call(b, rt.fn_str_index_of); w_i32_const(b, -1); w_i32_ne(b);
}

// String.prototype.match with an unmodified RegExp: (regexp, string) -> result.
fn emit_rx_match(wm: WasmModule&, rt: RtPlan&) {
    var b: u8[>..] = [];
    // 2 regexp address, 3 state, 4 position, 5 unicode, 6 scratch, 7 matches
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 28); w_i32_const(b, 1); w_i32_and(b); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_local_get(b, 1); w_return_call(b, rt.fn_regex_exec); w_end(b);
    w_local_get(b, 2); w_i32_load(b, 28); w_i32_const(b, 96); w_i32_and(b); w_local_set(b, 5);
    w_local_get(b, 2); w_i32_load(b, 8); w_i64_const(b, 0); w_i64_store(b, 8);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 1); w_call(b, rt.fn_rx_step); w_local_tee(b, 3); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 7); w_i64_eqz(b); w_if(b, WT_VOID); w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 7); w_end(b);
        w_local_get(b, 7); w_local_get(b, 2); w_i32_load(b, 52); w_local_get(b, 3); w_i32_load(b, 16); w_local_get(b, 3); w_i32_load(b, 20); w_local_tee(b, 4);
        w_call(b, rt.fn_rx_slice); w_call(b, rt.fn_arr_push); w_drop(b);
        // Step over an empty match.
        w_local_get(b, 4); w_local_get(b, 3); w_i32_load(b, 16); w_i32_ne(b); w_br_if(b, 0);
        rx_advance(b, rt, 1, 4, 5, 6);
        w_local_get(b, 2); w_i32_load(b, 8); w_local_get(b, 4); w_f64_convert_i32_u(b); w_f64_store(b, 8); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 7); w_i64_const(b, JS_NULL); w_local_get(b, 7); w_i64_eqz(b); w_i32_eqz(b); w_select(b);
    wm_set_func_body(wm, rt.fn_rx_match, 5, 1, 0, b[..]);
}

// String.prototype.split without a limit, by an unmodified RegExp that is
// not sticky: (regexp, string) -> parts. The specified loop tries a sticky
// match at each position in turn. A plain search finds the same matches.
fn emit_rx_split(wm: WasmModule&, rt: RtPlan&) {
    var b: u8[>..] = [];
    // 2 regexp address, 3 state, 4 view, 5 part start, 6 position, 7 match start,
    // 8 match end, 9 group, 10 slot, 11 unicode, 12 scratch, 13 parts, 14 capture
    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 13);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 28); w_i32_const(b, 96); w_i32_and(b); w_local_set(b, 11);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 1); w_local_get(b, 6); w_call(b, rt.fn_rx_find); w_local_tee(b, 3); w_i32_eqz(b); w_br_if(b, 1);
        rx_load(b, 2, 52, 4); rx_load(b, 3, 16, 7); rx_load(b, 3, 20, 8);
        // Only an empty string is tried at its end, and then it has no parts.
        w_local_get(b, 7); rx_view_len(b, 4); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            rx_view_len(b, 4); w_br_if(b, 2);
            w_local_get(b, 2); w_local_get(b, 1); w_local_get(b, 3); w_call(b, rt.fn_rx_record); w_drop(b);
            w_local_get(b, 13); w_return(b);
        w_end(b);
        w_local_get(b, 2); w_local_get(b, 1); w_local_get(b, 3); w_call(b, rt.fn_rx_record); w_drop(b);
        w_local_get(b, 8); w_local_get(b, 5); w_i32_eq(b);
        w_if(b, WT_VOID); rx_advance(b, rt, 1, 6, 11, 12);
        w_else(b);
            w_local_get(b, 13); w_local_get(b, 4); w_local_get(b, 5); w_local_get(b, 7); w_call(b, rt.fn_rx_slice); w_call(b, rt.fn_arr_push); w_drop(b);
            w_local_get(b, 2); w_i32_load(b, 40); w_i32_load(b, 12); w_local_set(b, 9);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 9); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 3); w_local_get(b, 9); w_i32_load(b, 20); w_i32_add(b); w_local_set(b, 10);
                w_local_get(b, 13);
                rx_peek(b, 10, 4, -1);
                w_if(b, WT_I64); w_i64_const(b, JS_UNDEF);
                w_else(b); w_local_get(b, 4); w_local_get(b, 10); w_i32_load(b, 0); w_local_get(b, 10); w_i32_load(b, 4); w_call(b, rt.fn_rx_slice); w_end(b);
                w_call(b, rt.fn_arr_push); w_drop(b);
                rx_load(b, 9, 52, 9); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 8); w_local_tee(b, 5); w_local_set(b, 6);
        w_end(b);
        w_local_get(b, 6); rx_view_len(b, 4); w_i32_lt_u(b); w_br_if(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 13);
    w_local_get(b, 5); w_i32_eqz(b);
    w_if(b, WT_I64); w_local_get(b, 1);
    w_else(b); rx_load(b, 2, 52, 4); w_local_get(b, 4); w_local_get(b, 5); rx_view_len(b, 4); w_call(b, rt.fn_rx_slice); w_end(b);
    w_call(b, rt.fn_arr_push);
    wm_set_func_body(wm, rt.fn_rx_split, 11, 2, 0, b[..]);
}

// Advance by one UTF-16 code unit, or by a full surrogate pair in u/v mode.
fn rx_advance(b: u8[>..]&, rt: const RtPlan&, str: i64, pos: i64, unicode: i64, tmp: i64) {
    w_local_get(b, unicode);
    w_if(b, WT_VOID);
        w_local_get(b, str); w_i32_wrap_i64(b); w_local_get(b, pos); w_call(b, rt.fn_utf16_at); w_local_set(b, tmp);
        rx_between(b, tmp, 0xd800, 0xdbff);
        w_if(b, WT_VOID);
            w_local_get(b, str); w_i32_wrap_i64(b); w_local_get(b, pos); w_i32_const(b, 1); w_i32_add(b);
            w_call(b, rt.fn_utf16_at); w_local_set(b, tmp);
            rx_between(b, tmp, 0xdc00, 0xdfff);
            w_if(b, WT_VOID); w_local_get(b, pos); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, pos); w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, pos); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, pos);
}

fn w_regex_match_search(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_is_objlike_local(b, 1); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "RegExp receiver must be an object"); w_end(b);
    w_bi_arg(b, 0); rx_string(b, wm, rt, m, 15);
    w_bi_case(b, BI_REGEX_TEST);
        rx_plain(b, rt, 1, 11);
        w_if(b, WT_VOID);
            w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_get(b, 15); w_call(b, rt.fn_rx_step); w_select(b); w_return(b);
        w_end(b);
        w_local_get(b, 1); w_local_get(b, 15); w_call(b, rt.fn_regex_dispatch); w_i64_const(b, JS_NULL); w_i64_eq(b);
        w_if(b, WT_I64); w_i64_const(b, JS_FALSE); w_else(b); w_i64_const(b, JS_TRUE); w_end(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_REGEX_SEARCH);
        rx_last_key(b, wm, rt, m, 1); w_call(b, rt.fn_prop_get); w_local_tee(b, 16); w_i64_const(b, 0); w_i64_ne(b);
        w_if(b, WT_VOID); rx_set_index(b, wm, rt, m, 1, -1); w_end(b);
        w_local_get(b, 1); w_local_get(b, 15); w_call(b, rt.fn_regex_dispatch); w_local_set(b, 17);
        rx_last_key(b, wm, rt, m, 1); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
        w_builtin_pair(b, rt, BI_OBJ_IS, 16, 18, 11); w_i64_const(b, JS_TRUE); w_i64_ne(b);
        w_if(b, WT_VOID);
            rx_last_key(b, wm, rt, m, 1); w_local_get(b, 16); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
        w_end(b);
        w_local_get(b, 17); w_i64_const(b, JS_NULL); w_i64_eq(b);
        w_if(b, WT_VOID); w_f64_const(b, -1.0); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "index"); w_call(b, rt.fn_prop_get); w_return(b);
    w_end(b);
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "flags"); w_call(b, rt.fn_prop_get); rx_string(b, wm, rt, m, 16);
    rx_contains(b, wm, rt, m, 16, "g"); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 1); w_local_get(b, 15); w_call(b, rt.fn_regex_dispatch); w_return(b); w_end(b);
    rx_contains(b, wm, rt, m, 16, "u"); rx_contains(b, wm, rt, m, 16, "v"); w_i32_or(b); w_local_set(b, 5);
    rx_set_index(b, wm, rt, m, 1, -1);
    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 1); w_local_get(b, 15); w_call(b, rt.fn_regex_dispatch); w_local_tee(b, 17);
        w_i64_const(b, JS_NULL); w_i64_eq(b); w_br_if(b, 1);
        w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "0"); w_call(b, rt.fn_prop_get); rx_string(b, wm, rt, m, 18);
        w_local_get(b, 19); w_local_get(b, 18); w_call(b, rt.fn_arr_push); w_drop(b);
        w_local_get(b, 18); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_eqz(b);
        w_if(b, WT_VOID);
            rx_last_key(b, wm, rt, m, 1); w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_u(b); w_local_set(b, 6);
            rx_advance(b, rt, 15, 6, 5, 7); rx_set_index(b, wm, rt, m, 1, 6);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 19); w_i64_const(b, JS_NULL); w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 24); w_select(b); w_return(b);
}

fn w_string_pattern(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, sym: i64) {
    w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected string receiver"); w_end(b);
    w_bi_arg(b, 0); w_local_set(b, 15);
    if sym == SYM_MATCH && rt.regex {
        w_has_tag_local(b, 1, TAG_STR); rx_plain(b, rt, 15, 11); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 15); w_local_get(b, 1); w_call(b, rt.fn_rx_match); w_return(b); w_end(b);
    }
    w_is_objlike_local(b, 15);
    w_if(b, WT_VOID);
        w_local_get(b, 15); w_i64_const(b, TAG_SYM | sym); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
        w_has_method(b, wm, rt, m, 16);
        w_if(b, WT_VOID); w_local_get(b, 16); rx_invoke(b, rt, 15, 1, 11); w_return(b); w_end(b);
    w_end(b);
    w_local_get(b, 1); rx_string(b, wm, rt, m, 17);
    w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_regex_new); w_local_tee(b, 15);
    w_i64_const(b, TAG_SYM | sym); w_call(b, rt.fn_prop_get); rx_invoke(b, rt, 15, 17, 11); w_return(b);
}

// IsRegExp observes @@match before using the internal brand. Receiver
// must be in an object slot. The result is a Wasm boolean.
fn rx_is_regexp(b: u8[>..]&, rt: const RtPlan&, receiver: i64) {
    w_local_get(b, receiver); w_i64_const(b, TAG_SYM | SYM_MATCH); w_call(b, rt.fn_prop_get);
    w_local_tee(b, 23); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_I32); w_local_get(b, receiver); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_REGEXP); w_i32_eq(b);
    w_else(b); w_local_get(b, 23); w_call(b, rt.fn_to_bool); w_end(b);
}

fn rx_constructor(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); w_local_set(b, 15); w_bi_arg(b, 1); w_local_set(b, 16);
    w_is_objlike_local(b, 15);
    w_if(b, WT_VOID);
        rx_is_regexp(b, rt, 15);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 15); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR); w_call(b, rt.fn_prop_get);
                w_global_get(b, rt.g_regex_ctor); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_i64_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
            w_end(b);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_REGEXP); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "source"); w_call(b, rt.fn_prop_get); w_local_set(b, 17);
                w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "flags"); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
                w_end(b);
                w_local_get(b, 17); w_local_set(b, 15);
            w_end(b);
        w_end(b);
    w_end(b);
    // Read a RegExp argument's internal slots before the newTarget
    // prototype getter has an opportunity to mutate that argument.
    rx_snapshot(b, 15, 16, 9);
    w_has_tag_local(b, 4, TAG_FN);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_call(b, rt.fn_prototype_get); w_local_set(b, 18);
        w_is_objlike_local(b, 18); w_i32_eqz(b); w_if(b, WT_VOID);
            w_default_prototype(b, rt, 4, rt.g_regex_proto); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_local_set(b, 18);
        w_end(b);
    w_end(b);
    w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_regex_new); w_local_set(b, 19);
    w_has_tag_local(b, 4, TAG_FN);
    w_local_get(b, 4); w_i32_wrap_i64(b); w_global_get(b, rt.g_regex_ctor); w_i32_ne(b); w_i32_and(b);
    w_if(b, WT_VOID); w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_const(b, 0); w_i32_store(b, 44); w_end(b);
    w_is_objlike_local(b, 18);
    w_if(b, WT_VOID); w_local_get(b, 19); w_i32_wrap_i64(b); w_local_get(b, 18); w_i32_wrap_i64(b); w_i32_store(b, 4); w_end(b);
    w_local_get(b, 19); w_return(b);
}

// The String methods dispatch before converting the input to a string.
fn rx_string_delegate(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, sym: i64, all: bool) {
    w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b); w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_i32_or(b); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected string receiver"); w_end(b);
    w_bi_arg(b, 0); w_local_set(b, 16);
    w_is_objlike_local(b, 16);
    w_if(b, WT_VOID);
        if all {
            rx_is_regexp(b, rt, 16);
            w_if(b, WT_VOID);
                w_local_get(b, 16); w_push_static_str(b, wm, rt, m, "flags"); w_call(b, rt.fn_prop_get);
                rx_string(b, wm, rt, m, 17); rx_contains(b, wm, rt, m, 17, "g"); w_i32_eqz(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a global regular expression"); w_end(b);
            w_end(b);
        }
        w_local_get(b, 16); w_i64_const(b, TAG_SYM | sym); w_call(b, rt.fn_prop_get); w_local_set(b, 17);
        w_has_method(b, wm, rt, m, 17);
        w_if(b, WT_VOID);
            w_local_get(b, 17);
            if sym == SYM_MATCH_ALL { rx_invoke(b, rt, 16, 1, 11); }
            else {
                w_local_get(b, 11); w_local_get(b, 1); w_i64_store(b, 0);
                w_local_get(b, 11); w_bi_arg(b, 1); w_i64_store(b, 8);
                rx_add(b, 11, 16); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 16); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            }
            w_return(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 1); rx_string(b, wm, rt, m, 15);
}

// Construct the species with the original receiver and a string of
// flags. A splitter always uses sticky matching, including custom species.
fn rx_species(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_is_objlike_local(b, 1); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected RegExp object"); w_end(b);
    w_bi_arg(b, 0); rx_string(b, wm, rt, m, 15);
    w_species_constructor(b, wm, rt, m, rt.g_regex_ctor);
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "flags"); w_call(b, rt.fn_prop_get); rx_string(b, wm, rt, m, 16);
    rx_contains(b, wm, rt, m, 16, "u"); rx_contains(b, wm, rt, m, 16, "v"); w_i32_or(b); w_local_set(b, 12);
    rx_contains(b, wm, rt, m, 16, "g"); w_local_set(b, 13);
    w_bi_case(b, BI_REGEX_SPLIT);
        rx_contains(b, wm, rt, m, 16, "y"); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 16); w_push_static_str(b, wm, rt, m, "y"); w_call(b, rt.fn_str_concat); w_local_set(b, 16); w_end(b);
    w_end(b);
    w_local_get(b, 11); w_local_get(b, 1); w_i64_store(b, 0);
    w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8); rx_add(b, 11, 16); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 18); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 2); w_local_get(b, 18);
    w_call(b, rt.fn_new); w_local_set(b, 17); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
}

fn rx_match_iterator(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_last_key(b, wm, rt, m, 1); w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_set(b, 26);
    w_local_get(b, 26); w_f64_const(b, 0.0); w_f64_gt(b); w_i32_eqz(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0); w_local_set(b, 26); w_end(b);
    rx_last_key(b, wm, rt, m, 17); w_local_get(b, 26); w_f64_const(b, 9007199254740991.0); w_f64_min(b);
    w_call(b, rt.fn_box_f64); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
    w_global_get(b, rt.g_regex_iter_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
    rx_init(b, 9, 0, OK_REGEX_ITER); rx_store(b, 9, 24, 13); rx_store(b, 9, 28, 12);
    w_local_get(b, 9); w_local_get(b, 17); w_i64_store(b, 32);
    w_local_get(b, 9); w_local_get(b, 15); w_i64_store(b, 40);
    w_local_get(b, 19); w_return(b);
}

fn rx_iterator_next(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_has_tag_local(b, 1, TAG_OBJ); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected RegExp String Iterator"); w_end(b);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 9); rx_peek(b, 9, 0, OK_REGEX_ITER); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected RegExp String Iterator"); w_end(b);
    w_block(b, WT_VOID);
        rx_peek(b, 9, 24, -1); w_br_if(b, 0);
        w_local_get(b, 9); w_i64_load(b, 40); w_local_set(b, 15);
        w_local_get(b, 9); w_i64_load(b, 32); w_local_tee(b, 16); w_local_get(b, 15); w_call(b, rt.fn_regex_dispatch);
        w_local_tee(b, 17); w_i64_const(b, JS_NULL); w_i64_eq(b); w_br_if(b, 0);
        rx_peek(b, 9, 24, 0);
        w_if(b, WT_VOID); rx_init(b, 9, 24, -1);
        w_else(b);
            w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "0"); w_call(b, rt.fn_prop_get); rx_string(b, wm, rt, m, 18);
            w_local_get(b, 18); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_eqz(b);
            w_if(b, WT_VOID);
                rx_last_key(b, wm, rt, m, 16); w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_u(b); w_local_set(b, 6);
                rx_load(b, 9, 28, 12); rx_advance(b, rt, 15, 6, 12, 7); rx_set_index(b, wm, rt, m, 16, 6);
            w_end(b);
        w_end(b);
        w_i64_const(b, JS_FALSE); w_local_set(b, 18); w_iterator_result(b, wm, rt, m);
    w_end(b);
    rx_init(b, 9, 24, -1); w_i64_const(b, JS_TRUE); w_local_set(b, 18); w_i64_const(b, JS_UNDEF); w_local_set(b, 17);
    w_iterator_result(b, wm, rt, m);
}

fn rx_split_limit(b: u8[>..]&, rt: const RtPlan&) {
    rx_const(b, 6, -1);
    w_bi_arg(b, 1); w_local_tee(b, 20); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_local_get(b, 20); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_f64_const(b, 4294967296.0);
        w_call(b, rt.fn_fmod_f64); w_i64_trunc_sat_f64_s(b); w_i32_wrap_i64(b); w_local_set(b, 6);
    w_end(b);
    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
}

fn rx_split_full(b: u8[>..]&) {
    w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_get(b, 6); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
}

// Append [start, end) using byte offsets or UTF-16 units as appropriate.
fn rx_append_slice(b: u8[>..]&, rt: const RtPlan&, slice_fn: i64, end: i64) {
    w_local_get(b, 19); w_local_get(b, 10); w_local_get(b, 8); w_local_get(b, end);
    w_call(b, slice_fn); w_call(b, rt.fn_arr_push); w_drop(b); rx_split_full(b);
}

// A nonempty ASCII separator matches only at complete WTF-8 boundaries.
// Search from the end of the last match and slice the original bytes.
// Leave oversized inputs to rx_units for the existing RangeError.
fn rx_split_bytes(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 13); w_i32_load(b, 0); w_local_set(b, 11);
    rx_between(b, 11, 1, RX_MAX_INPUT_BYTES);
    w_if(b, WT_VOID);
        rx_split_full(b);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i32_load(b, 0); w_local_set(b, 5);
        rx_const(b, 8, 0);
        rx_eq(b, 11, 1);
        w_if(b, WT_VOID);
            // Avoid a search call per field for dense one-byte delimiters.
            w_local_get(b, 13); w_i32_load8_u(b, 8); w_local_set(b, 11);
            rx_const(b, 7, 0);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 7); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 10); w_local_get(b, 7); w_i32_add(b); w_i32_load8_u(b, 8);
                w_local_get(b, 11); w_i32_eq(b);
                w_if(b, WT_VOID);
                    rx_append_slice(b, rt, rt.fn_str_slice, 7);
                    rx_add(b, 7, 1); w_local_set(b, 8);
                w_end(b);
                rx_step(b, 7, 1); w_br(b, 0);
            w_end(b); w_end(b);
        w_else(b);
            w_local_get(b, 5); w_i32_const(b, RX_MAX_INPUT_BYTES); w_i32_gt_u(b); w_br_if(b, 1);
            w_local_get(b, 13); w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 1);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 10); w_local_get(b, 13); w_local_get(b, 8);
                w_call(b, rt.fn_str_index_of); w_local_tee(b, 7); w_i32_const(b, -1); w_i32_eq(b); w_br_if(b, 1);
                rx_append_slice(b, rt, rt.fn_str_slice, 7);
                w_local_get(b, 7); w_local_get(b, 11); w_i32_add(b); w_local_set(b, 8); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
        w_local_get(b, 19);
        w_local_get(b, 8); w_if(b, WT_I64);
            w_local_get(b, 10); w_local_get(b, 8); w_local_get(b, 5); w_call(b, rt.fn_str_slice);
        w_else(b); w_local_get(b, 15); w_end(b);
        w_call(b, rt.fn_arr_push); w_return(b);
    w_end(b);
}

// Empty and non-ASCII separators can split a surrogate pair. Search
// them as UTF-16 units. RegExp split advances by code point for u or v.
fn rx_split(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_split_limit(b, rt);
    w_bi_case(b, BI_STR_SPLIT);
        w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); rx_split_full(b); w_local_get(b, 19); w_local_get(b, 15); w_call(b, rt.fn_arr_push); w_return(b); w_end(b);
        w_local_get(b, 16); rx_string(b, wm, rt, m, 16);
        // Without a limit, an empty separator yields every character.
        w_local_get(b, 6); w_i32_const(b, -1); w_i32_eq(b); w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_const(b, 0); w_call(b, rt.fn_ascii_chars); w_local_tee(b, 18); w_i64_eqz(b); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 18); w_return(b); w_end(b);
        w_end(b);
        rx_split_bytes(b, rt);
        w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_const(b, 0); w_call(b, rt.fn_rx_units); w_local_set(b, 13);
        rx_load(b, 13, 0, 11);
    w_end(b);
    rx_split_full(b);
    w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_const(b, 0); w_call(b, rt.fn_rx_units); w_local_set(b, 10);
    rx_load(b, 10, 0, 5);
    w_local_get(b, 5); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_bi_case(b, BI_REGEX_SPLIT);
            w_local_get(b, 17); w_local_get(b, 15); w_call(b, rt.fn_regex_dispatch); w_i64_const(b, JS_NULL); w_i64_ne(b);
            w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
        w_else(b);
            w_local_get(b, 11); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
        w_end(b);
        w_local_get(b, 19); w_local_get(b, 15); w_call(b, rt.fn_arr_push); w_return(b);
    w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 7); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
        w_block(b, WT_VOID);
            w_bi_case(b, BI_REGEX_SPLIT);
                rx_set_index(b, wm, rt, m, 17, 7);
                w_local_get(b, 17); w_local_get(b, 15); w_call(b, rt.fn_regex_dispatch); w_local_tee(b, 18);
                w_i64_const(b, JS_NULL); w_i64_eq(b); w_br_if(b, 1);
                rx_last_key(b, wm, rt, m, 17); w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_num);
                w_i32_trunc_sat_f64_u(b); w_local_tee(b, 9); w_local_get(b, 5); w_i32_gt_u(b);
                w_if(b, WT_VOID); w_local_get(b, 5); w_local_set(b, 9); w_end(b);
            w_else(b);
                w_local_get(b, 7); w_local_get(b, 11); w_i32_add(b); w_local_tee(b, 9);
                w_local_get(b, 5); w_i32_gt_u(b); w_br_if(b, 3);
                rx_const(b, 14, 0);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 14); w_local_get(b, 11); w_i32_ge_u(b); w_br_if(b, 1);
                    rx_at(b, 10, 7); w_local_get(b, 14); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b); w_i32_load(b, 4);
                    rx_at(b, 13, 14); w_i32_load(b, 4); w_i32_ne(b); w_br_if(b, 3);
                    rx_step(b, 14, 1); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
            w_local_get(b, 9); w_local_get(b, 8); w_i32_eq(b); w_br_if(b, 0);
            rx_append_slice(b, rt, rt.fn_rx_slice, 7);
            w_local_get(b, 9); w_local_set(b, 8);
            w_bi_case(b, BI_REGEX_SPLIT);
                w_arraylike_length(b, wm, rt, m, 18); w_local_set(b, 11); rx_const(b, 14, 1);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 14); w_local_get(b, 11); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 19); w_local_get(b, 18); w_local_get(b, 14); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
                    w_call(b, rt.fn_prop_get); w_call(b, rt.fn_arr_push); w_drop(b); rx_split_full(b);
                    rx_step(b, 14, 1); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
            w_local_get(b, 8); w_local_set(b, 7); w_br(b, 1);
        w_end(b);
        rx_advance(b, rt, 15, 7, 12, 14); w_br(b, 0);
    w_end(b); w_end(b);
    rx_append_slice(b, rt, rt.fn_rx_slice, 5); w_local_get(b, 19); w_return(b);
}

fn emit_rt_regex_methods(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 5 length, 6 limit, 7 position, 8 start, 9 end, 10 units,
    // 11 sp, 12 fullUnicode, 13 global, 14 counter, 15 input JSVal,
    // 16 separator/flags, 17 matcher, 18 result, 19 output, 20 limit.
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
    if rt.regex {
        w_bi_case(b, BI_REGEX_CTOR); rx_constructor(b, wm, rt, m); w_end(b);
        w_bi_case(b, BI_REGEX_NEXT); rx_iterator_next(b, wm, rt, m); w_end(b);
        w_bi_case(b, BI_STR_MATCH_ALL);
            rx_string_delegate(b, wm, rt, m, SYM_MATCH_ALL, true);
            w_local_get(b, 16); w_push_static_str(b, wm, rt, m, "g"); w_call(b, rt.fn_regex_new); w_local_tee(b, 17);
            w_i64_const(b, TAG_SYM | SYM_MATCH_ALL); w_call(b, rt.fn_prop_get); rx_invoke(b, rt, 17, 15, 11); w_return(b);
        w_end(b);
        w_bi_case(b, BI_STR_SPLIT);
            w_bi_arg(b, 0); w_local_set(b, 16);
            w_has_tag_local(b, 1, TAG_STR); rx_plain(b, rt, 16, 14); w_i32_and(b);
            w_bi_arg(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 28); w_i32_const(b, 128); w_i32_and(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_local_get(b, 16); w_local_get(b, 1); w_call(b, rt.fn_rx_split); w_return(b); w_end(b);
            w_end(b);
            rx_string_delegate(b, wm, rt, m, SYM_SPLIT, false);
        w_else(b);
            rx_species(b, wm, rt, m);
            w_bi_case(b, BI_REGEX_MATCH_ALL); rx_match_iterator(b, wm, rt, m); w_end(b);
        w_end(b);
    } else {
        rx_string_delegate(b, wm, rt, m, SYM_SPLIT, false);
    }
    rx_split(b, wm, rt, m); w_unreachable(b);
    wm_set_func_body(wm, rt.fn_regex_methods, 10, 11, 1, b[..]);
}

// Annex B legacy state belongs to the constructor's realm. Save input,
// match and captures independently of the mutable result array. Slice
// contexts lazily from the immutable UTF-16 view, even after input is set.
// Captures are only cut out when something asks for them.
fn emit_rx_record(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 regexp, 1 string, 2 state, 3 legacy state, 4 constructor
    w_global_get(b, rt.g_regex_state); w_local_set(b, 3);
    rx_load(b, 0, 44, 4);
    w_local_get(b, 4); w_global_get(b, rt.g_regex_ctor); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 1); w_i64_store(b, 0);
        w_local_get(b, 3); w_local_get(b, 0); w_i32_load(b, 52); w_i32_store(b, 96);
        w_local_get(b, 3); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_store(b, 116); // the view of an ASCII text
        w_local_get(b, 3); w_local_get(b, 2); w_i64_load(b, 16); w_i64_store(b, 100);
        rx_init(b, 3, 108, 2);
        rx_store(b, 3, 112, 2);
        w_local_get(b, 3); w_local_get(b, 0); w_i32_load(b, 40); w_i32_store(b, 120);
    w_else(b);
        w_local_get(b, 4); w_i32_eqz(b); w_if(b, WT_VOID); rx_init(b, 3, 108, 1); w_end(b);
    w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_rx_record, 2, 0, 0, b[..]);
}

// Slots 1 to 9 hold the first captures, 10 and 11 the match and the last capture.
fn rx_materialize(b: u8[>..]&, rt: const RtPlan&) {
    // 9 legacy state, 5 matcher state, 6 group, 7 number, 8 slot, 10 view, 13 pattern, 16 text
    rx_peek(b, 9, 108, 2);
    w_if(b, WT_VOID);
        rx_init(b, 9, 108, 0);
        rx_add(b, 9, 8); w_i32_const(b, 0); w_i32_const(b, 88); w_memory_fill(b);
        rx_load(b, 9, 112, 5); rx_load(b, 9, 120, 13); rx_load(b, 9, 96, 10);
        rx_load(b, 13, 8, 6); rx_const(b, 7, 0);
        w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_load(b, 20); w_i32_add(b); w_local_set(b, 8);
            w_i64_const(b, 0); w_local_set(b, 16);
            rx_peek(b, 8, 4, -1); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 10); w_local_get(b, 8); w_i32_load(b, 0); w_local_get(b, 8); w_i32_load(b, 4);
                w_call(b, rt.fn_rx_slice); w_local_set(b, 16);
            w_end(b);
            w_local_get(b, 7); w_i32_const(b, 10); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_get(b, 16); w_i64_store(b, 8);
            w_end(b);
            w_local_get(b, 7); w_if(b, WT_VOID); w_local_get(b, 9); w_local_get(b, 16); w_i64_store(b, 88); w_end(b);
            rx_step(b, 7, 1);
            w_local_get(b, 6); w_local_get(b, 13); w_i32_load(b, 8); w_i32_eq(b);
            w_if(b, WT_VOID); rx_load(b, 13, 12, 6); w_else(b); rx_load(b, 6, 52, 6); w_end(b);
            w_local_get(b, 6); w_br_if(b, 0);
        w_end(b);
    w_end(b);
}

fn rx_legacy(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_REGEX_COMPILE);
        w_has_tag_local(b, 1, TAG_OBJ); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a RegExp"); w_end(b);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_REGEXP); w_i32_ne(b);
        w_local_get(b, 9); w_i32_load(b, 44); w_global_get(b, rt.g_regex_ctor); w_i32_ne(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "RegExp.compile requires a local RegExp instance"); w_end(b);
        w_bi_arg(b, 0); w_local_set(b, 15); w_bi_arg(b, 1); w_local_set(b, 16);
        w_has_tag_local(b, 15, TAG_OBJ);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_REGEXP); w_i32_eq(b);
            w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Flags supplied with a RegExp pattern"); w_end(b);
        w_end(b);
        // Validate first. A failing lastIndex assignment leaves the new
        // pattern installed, whereas a parsing error leaves the old one.
        rx_add(b, 9, 24);
        w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_regex_new); w_i32_wrap_i64(b);
        w_i32_const(b, 24); w_i32_add(b); w_i32_const(b, 32); w_memory_copy(b);
        rx_set_index(b, wm, rt, m, 1, -1); w_local_get(b, 1); w_return(b);
    w_end(b);
    rx_between(b, 0, BI_REGEX_STAT, BI_REGEX_STAT + 14);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_global_get(b, rt.g_regex_ctor); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_i64_ne(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected RegExp constructor"); w_end(b);
        w_global_get(b, rt.g_regex_state); w_local_set(b, 9);
        rx_peek(b, 9, 108, 1);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "RegExp legacy state is invalid"); w_end(b);
        rx_materialize(b, rt);
        rx_step(b, 0, -BI_REGEX_STAT);
        rx_eq(b, 0, 14); w_if(b, WT_VOID);
            w_bi_arg(b, 0); rx_string(b, wm, rt, m, 15);
            w_local_get(b, 9); w_local_get(b, 15); w_i64_store(b, 0); w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
        rx_between(b, 0, 12, 13); w_if(b, WT_VOID);
            rx_load(b, 9, 96, 10);
            w_local_get(b, 10); w_if(b, WT_VOID);
                rx_eq(b, 0, 12); w_if(b, WT_I64);
                    w_local_get(b, 10); w_i32_const(b, 0); w_local_get(b, 9); w_i32_load(b, 100); w_call(b, rt.fn_rx_slice);
                w_else(b);
                    w_local_get(b, 10); w_local_get(b, 9); w_i32_load(b, 104); rx_view_len(b, 10); w_call(b, rt.fn_rx_slice);
                w_end(b); w_return(b);
            w_end(b);
        w_else(b);
            w_local_get(b, 9); w_local_get(b, 0); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0); w_local_set(b, 15);
            w_has_tag_local(b, 15, TAG_STR); w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
        w_end(b);
        w_push_static_str(b, wm, rt, m, ""); w_return(b);
    w_end(b);
}
