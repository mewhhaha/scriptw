// String prototype methods share the dispatcher's locals. Convert the
// receiver before arguments and keep substring indices in UTF-16 units.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_regex;
import rt_bigint;
import rt_collection;

fn string_receiver(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected string receiver"); w_end(b);
    w_local_get(b, 1); rx_string(b, wm, rt, m, 15);
}

// Only ASCII has one byte per UTF-16 code unit. Read complete words
// first and never probe past the end of the string. Zero inner `w_if`!
fn emit_ascii(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 ptr, 1 len, 2 acc, 3 orig_ptr, 4 orig_len
    w_local_get(b, 0); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
    w_if(b, WT_VOID); w_i32_const(b, 1); w_return(b); w_end(b);
    w_local_get(b, 0); w_local_set(b, 3);
    w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 1); w_local_set(b, 4);
    w_block(b, WT_VOID); // br 0 -> non-ASCII
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 1); w_i32_const(b, 8); w_i32_lt_u(b); w_br_if(b, 1);
            w_local_get(b, 0); w_i64_load(b, 8); w_i64_const(b, -9187201950435737472); w_i64_and(b);
            w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, 2);
            w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 0);
            w_local_get(b, 1); w_i32_const(b, 8); w_i32_sub(b); w_local_set(b, 1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 1); w_i32_const(b, 4); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_load(b, 8); w_i32_const(b, -2139062144); w_i32_and(b); w_br_if(b, 1);
            w_local_get(b, 0); w_i32_const(b, 4); w_i32_add(b); w_local_set(b, 0);
            w_local_get(b, 1); w_i32_const(b, 4); w_i32_sub(b); w_local_set(b, 1);
        w_end(b);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 1); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 1); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 1);
            w_local_get(b, 0); w_i32_add(b); w_i32_load8_u(b, 8);
            w_local_get(b, 2); w_i32_or(b); w_local_set(b, 2);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 2); w_i32_const(b, 128); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            // Memoize STR_FLAG_ASCII (+ packed UTF-16 length) directly into string header [orig_ptr + 4]!
            w_local_get(b, 3);
            w_local_get(b, 3); w_i32_load(b, 4); w_i32_const(b, 3); w_i32_and(b);
            w_i32_const(b, STR_FLAG_ASCII); w_i32_or(b);
            w_local_get(b, 4); w_i32_const(b, 536870912); w_i32_lt_u(b);
            w_if(b, WT_I32);
                w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b);
                w_i32_const(b, STR_FLAG_UTF16_LEN); w_i32_or(b);
            w_else(b); w_i32_const(b, 0); w_end(b);
            w_i32_or(b); w_i32_store(b, 4);
            w_i32_const(b, 1); w_return(b);
        w_end(b);
    w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_ascii, 4, 0, 0, b[..]);
}

// (value, 1 for upper case) -> text, or 0 when the value is not a string or
// needs the full tables. ASCII goes by words, Latin-1 letters by pairs.
fn emit_latin_case(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 2 source, 3 length, 4 position, 5 output, 6 address, 7 byte, 8 pair,
    // 9 word, 10 letters, 11 and 12 bounds
    let high: i64 = -9187201950435737472;
    w_has_tag_local(b, 0, TAG_STR); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_local_set(b, 3);
    // Adding these to a byte sets its high bit from the first letter on, and
    // after the last one.
    w_i64_const(b, 0x1F1F1F1F1F1F1F1F); w_i64_const(b, 0x3F3F3F3F3F3F3F3F); w_local_get(b, 1); w_select(b); w_local_set(b, 11);
    w_i64_const(b, 0x0505050505050505); w_i64_const(b, 0x2525252525252525); w_local_get(b, 1); w_select(b); w_local_set(b, 12);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 4); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 2); w_local_get(b, 4); w_i32_add(b); w_local_set(b, 6);
        w_block(b, WT_VOID);
            // Payloads are padded to whole words.
            w_local_get(b, 4); w_i32_const(b, 7); w_i32_and(b); w_br_if(b, 0);
            w_local_get(b, 6); w_i64_load(b, 8); w_local_set(b, 9);
            w_local_get(b, 3); w_local_get(b, 4); w_i32_sub(b); w_local_tee(b, 7); w_i32_const(b, 8); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i64_const(b, -1); w_i32_const(b, 8); w_local_get(b, 7); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
                w_i64_extend_i32_u(b); w_i64_shr_u(b); w_i64_and(b); w_local_set(b, 9);
            w_end(b);
            w_local_get(b, 9); w_i64_const(b, high); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, 0);
            w_local_get(b, 9); w_local_get(b, 11); w_i64_add(b);
            w_local_get(b, 9); w_local_get(b, 12); w_i64_add(b); w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
            w_i64_const(b, high); w_i64_and(b); w_local_tee(b, 10); w_i64_const(b, 0); w_i64_ne(b);
            latin_case_output(b, rt);
            w_local_get(b, 5);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 4); w_i32_add(b);
                w_local_get(b, 9); w_local_get(b, 10); w_i64_const(b, 2); w_i64_shr_u(b); w_i64_xor(b); w_i64_store(b, 8);
            w_end(b);
            latin_case_step(b, 8); w_br(b, 1);
        w_end(b);
        w_local_get(b, 6); w_i32_load8_u(b, 8); w_local_tee(b, 7); w_i32_const(b, 128); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_i32_const(b, 97); w_i32_const(b, 65); w_local_get(b, 1); w_select(b); w_i32_sub(b); w_i32_const(b, 26); w_i32_lt_u(b);
            w_local_tee(b, 8);
            latin_case_output(b, rt);
            w_local_get(b, 5);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 4); w_i32_add(b);
                w_local_get(b, 7); w_local_get(b, 8); w_i32_const(b, 5); w_i32_shl(b); w_i32_xor(b); w_i32_store8(b, 8);
            w_end(b);
            latin_case_step(b, 1); w_br(b, 1);
        w_end(b);
        // U+0080 to U+00FF. Upper case of the micro sign, sharp s and
        // y with diaeresis is outside of this range.
        w_local_get(b, 7); w_i32_const(b, 0xC2); w_i32_sub(b); w_i32_const(b, 1); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        w_local_get(b, 6); w_i32_load16_u(b, 8); w_local_set(b, 8);
        w_local_get(b, 1);
        w_if(b, WT_VOID);
            for two in [0xB5C2, 0x9FC3, 0xBFC3] { w_local_get(b, 8); w_i32_const(b, two); w_i32_eq(b); }
            w_i32_or(b); w_i32_or(b);
            w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        w_end(b);
        // Letters are C3 80 to 9E and A0 to BE, without the two signs.
        w_local_get(b, 7); w_i32_const(b, 0xC3); w_i32_eq(b);
        w_local_get(b, 8); w_i32_const(b, 8); w_i32_shr_u(b); w_i32_const(b, 0xA0); w_i32_const(b, 0x80); w_local_get(b, 1); w_select(b); w_i32_sub(b); w_local_tee(b, 7);
        w_i32_const(b, 31); w_i32_lt_u(b); w_i32_and(b);
        w_local_get(b, 7); w_i32_const(b, 23); w_i32_ne(b); w_i32_and(b); w_local_tee(b, 7);
        latin_case_output(b, rt);
        w_local_get(b, 5);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 4); w_i32_add(b);
            w_local_get(b, 8); w_local_get(b, 7); w_i32_const(b, 13); w_i32_shl(b); w_i32_xor(b); w_i32_store16(b, 8);
        w_end(b);
        latin_case_step(b, 2); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 5); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    // All known facts about the text stay true.
    w_local_get(b, 5); w_local_get(b, 3); w_i32_store(b, 0);
    w_local_get(b, 5); w_local_get(b, 2); w_i32_load(b, 4); w_i32_store(b, 4);
    w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_latin_case, 7, 4, 0, b[..]);
}

// Whether a letter changes is on the stack. Start the output at the first one.
fn latin_case_output(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 5); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 5); w_i32_const(b, 8); w_i32_add(b);
        w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 4); w_memory_copy(b);
    w_end(b);
}

fn latin_case_step(b: u8[>..]&, bytes: i64) {
    w_local_get(b, 4); w_i32_const(b, bytes); w_i32_add(b); w_local_set(b, 4);
}

fn string_slices(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_is_op(b, BI_STR_SLICE); w_is_op(b, BI_STR_SUBSTRING); w_i32_or(b);
    w_is_op(b, BI_STR_SUBSTR); w_i32_or(b);
    w_if(b, WT_VOID);
        string_receiver(b, wm, rt, m);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9);
        w_i32_const(b, -1); w_local_get(b, 9); w_i32_load(b, 0); w_call(b, rt.fn_str_offset); w_local_set(b, 8);
        for k in 2 {
            let idx = 5 + k;
            w_bi_arg(b, k); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_I32);
                if k == 0 { w_i32_const(b, 0); } else { w_local_get(b, 8); }
            w_else(b); w_local_get(b, 16); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_s(b); w_end(b);
            w_local_tee(b, idx); w_i32_const(b, 0); w_i32_lt_s(b);
            w_if(b, WT_VOID);
                w_is_op(b, BI_STR_SLICE);
                if k == 0 { w_is_op(b, BI_STR_SUBSTR); w_i32_or(b); }
                w_if(b, WT_VOID);
                    w_local_get(b, idx); w_local_get(b, 8); w_i32_add(b); w_local_set(b, idx);
                w_end(b);
                w_local_get(b, idx); w_i32_const(b, 0); w_i32_lt_s(b);
                w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, idx); w_end(b);
            w_end(b);
            w_local_get(b, idx); w_local_get(b, 8); w_i32_gt_u(b);
            w_if(b, WT_VOID); w_local_get(b, 8); w_local_set(b, idx); w_end(b);
        }
        w_bi_case(b, BI_STR_SUBSTR);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 6);
        w_end(b);
        w_is_op(b, BI_STR_SUBSTRING); w_local_get(b, 5); w_local_get(b, 6); w_i32_gt_u(b); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 5); w_local_get(b, 6); w_local_set(b, 5); w_local_set(b, 6); w_end(b);
        // A complete scalar range can be copied straight from the original.
        w_local_get(b, 9); w_i32_load(b, 0); w_local_tee(b, 10); w_local_get(b, 8); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_local_get(b, 5); w_local_get(b, 6); w_call(b, rt.fn_str_slice); w_return(b);
        w_end(b);
        // A bound in the middle of a pair needs the pair, and then its half.
        for k in 2 {
            w_local_get(b, 5 + k); w_local_get(b, 8); w_i32_ge_u(b);
            w_if(b, WT_I32); w_local_get(b, 10);
            w_else(b);
                w_local_get(b, 9); w_local_get(b, 5 + k); w_i32_const(b, -1); w_call(b, rt.fn_str_offset);
            w_end(b); w_local_tee(b, 11 + k); w_i32_const(b, 0); w_i32_lt_s(b); w_local_tee(b, 13 + k);
            w_if(b, WT_VOID); w_i32_const(b, if k == 0 { -1 } else { 3 }); w_local_get(b, 11 + k); w_i32_sub(b); w_local_set(b, 11 + k); w_end(b);
        }
        w_local_get(b, 9); w_local_get(b, 11); w_local_get(b, 12); w_call(b, rt.fn_str_slice); w_local_set(b, 15);
        w_local_get(b, 13); w_local_get(b, 14); w_i32_or(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_const(b, 0); w_call(b, rt.fn_rx_units);
        w_local_get(b, 13); w_local_get(b, 13); w_local_get(b, 6); w_i32_add(b); w_local_get(b, 5); w_i32_sub(b); w_call(b, rt.fn_rx_slice); w_return(b);
    w_end(b);
}

// CreateHTML escapes double quotes only in the attribute, preserving
// every code unit of the content. Count first for an exact allocation.
fn html_attribute(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); rx_string(b, wm, rt, m, 16);
    w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 8);
    w_local_get(b, 8); w_local_set(b, 7);
    for pass in 2 {
        if pass == 1 {
            w_local_get(b, 7); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 10);
            w_local_get(b, 7); w_i32_store(b, 0);
            w_local_get(b, 10); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 6);
        }
        w_i32_const(b, 0); w_local_set(b, 5);
        big_loop(b, 5, 8);
            w_local_get(b, 9); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 12);
            w_i32_const(b, 34); w_i32_eq(b);
            w_if(b, WT_VOID);
            if pass == 0 {
                big_step(b, 7, 5);
                w_local_get(b, 7); w_i32_const(b, 0x7ffffff0); w_i32_gt_u(b);
                w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "String too large"); w_end(b);
            } else {
                let entity: const u8[:] = "&quot;";
                for i in entity.len { w_local_get(b, 6); w_i32_const(b, entity[i]); w_i32_store8(b, i); }
                big_step(b, 6, 6);
                w_else(b); w_local_get(b, 6); w_local_get(b, 12); w_i32_store8(b, 0); big_step(b, 6, 1);
            }
            w_end(b);
        big_next(b, 5);
    }
    w_local_get(b, 10); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
}

fn string_html(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let tags: const u8[:][13] = ["a","font","font","a","big","blink","b","tt","i","small","strike","sub","sup"];
    let attrs: const u8[:][4] = ["name","color","size","href"];
    w_local_get(b, 0); w_i32_const(b, BI_STR_HTML); w_i32_sub(b); w_i32_const(b, tags.len); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        string_receiver(b, wm, rt, m);
        for i in tags.len {
            var start: u8[>..] = []; start.append("<"); start.append(tags[i]);
            if i < attrs.len { start.append(" "); start.append(attrs[i]); start.append("=\""); }
            else { start.append(">"); }
            var end: u8[>..] = []; end.append("</"); end.append(tags[i]); end.append(">");
            w_bi_case(b, BI_STR_HTML + i);
                w_push_static_str(b, wm, rt, m, start[..]); w_local_set(b, 17);
                w_push_static_str(b, wm, rt, m, end[..]); w_local_set(b, 18);
            w_end(b);
        }
        w_local_get(b, 0); w_i32_const(b, BI_STR_HTML + attrs.len); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 17); html_attribute(b, wm, rt, m); w_call(b, rt.fn_str_concat);
            w_push_static_str(b, wm, rt, m, "\">"); w_call(b, rt.fn_str_concat); w_local_set(b, 17);
        w_end(b);
        w_local_get(b, 17); w_local_get(b, 15); w_call(b, rt.fn_str_concat);
        w_local_get(b, 18); w_call(b, rt.fn_str_concat); w_return(b);
    w_end(b);
}

// Do not gather substitutions eagerly. Element access and conversion
// alternate, including when raw is an arbitrary array-like object.
fn string_raw(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_STR_RAW);
        w_bi_arg(b, 0); w_local_set(b, 16); w_to_object(b, wm, rt, m, 16, 11);
        w_local_get(b, 16); w_push_static_str(b, wm, rt, m, "raw"); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
        w_to_object(b, wm, rt, m, 16, 11);
        w_arraylike_length(b, wm, rt, m, 16); w_local_set(b, 8);
        w_push_static_str(b, wm, rt, m, ""); w_local_set(b, 18);
        w_i32_const(b, 0); w_local_set(b, 5);
        big_loop(b, 5, 8);
            w_local_get(b, 5); w_i32_const(b, 0); w_i32_gt_u(b);
            w_local_get(b, 5); w_local_get(b, 3); w_i32_lt_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
                rx_string(b, wm, rt, m, 17);
                w_local_get(b, 18); w_local_get(b, 17); w_call(b, rt.fn_str_concat); w_local_set(b, 18);
            w_end(b);
            w_local_get(b, 16); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
            w_call(b, rt.fn_prop_get); rx_string(b, wm, rt, m, 17);
            w_local_get(b, 18); w_local_get(b, 17); w_call(b, rt.fn_str_concat); w_local_set(b, 18);
        big_next(b, 5);
        w_local_get(b, 18); w_return(b);
    w_end(b);
}

// The position argument as a unit of the text with 8 units, in 5.
fn string_search_start(b: u8[>..]&) {
        w_is_op(b, BI_STR_LAST_INDEX_OF); w_local_get(b, 21); w_local_get(b, 21); w_f64_ne(b); w_i32_and(b);
        w_is_op(b, BI_STR_ENDS_WITH); w_local_get(b, 17); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_and(b); w_i32_or(b);
        w_if(b, WT_I32); w_local_get(b, 8);
        w_else(b); w_local_get(b, 21); w_i32_trunc_sat_f64_u(b); w_end(b); w_local_tee(b, 5);
        w_local_get(b, 8); w_i32_gt_u(b); w_if(b, WT_VOID); w_local_get(b, 8); w_local_set(b, 5); w_end(b);
}

// Search on UTF-16 indices, including positions in the middle of pairs.
// Convert the receiver, check @@match, then convert needle and position.
fn string_search(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_between(b, 0, BI_STR_INDEX_OF, BI_STR_ENDS_WITH);
    w_if(b, WT_VOID);
        string_receiver(b, wm, rt, m);
        w_bi_arg(b, 0); w_local_set(b, 16);
        rx_between(b, 0, BI_STR_INCLUDES, BI_STR_ENDS_WITH); w_local_tee(b, 14); w_is_objlike_local(b, 16); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 16); w_i64_const(b, TAG_SYM | SYM_MATCH); w_call(b, rt.fn_prop_get);
            w_local_tee(b, 17); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_I32); w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_REGEXP); w_i32_eq(b);
            w_else(b); w_local_get(b, 17); w_call(b, rt.fn_to_bool); w_end(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "RegExp is not a valid search string"); w_end(b);
        w_end(b);
        w_local_get(b, 16); rx_string(b, wm, rt, m, 16);
        w_bi_arg(b, 1); w_local_tee(b, 17); w_call(b, rt.fn_to_num); w_local_set(b, 21);
        // Bytes match where units do, unless the needle starts or ends with
        // half a pair, which can match inside of a whole one.
        w_block(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_set(b, 9);
            w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i32_load(b, 0); w_local_set(b, 7);
            w_local_get(b, 10); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b); w_i32_eqz(b);
            w_local_get(b, 7); w_i32_const(b, 3); w_i32_ge_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 10); w_i32_load16_u(b, 8); w_i32_const(b, 0xf0ff); w_i32_and(b); w_i32_const(b, 0xb0ed); w_i32_eq(b); w_br_if(b, 1);
                w_local_get(b, 10); w_local_get(b, 7); w_i32_add(b); w_i32_load16_u(b, 5); w_i32_const(b, 0xf0ff); w_i32_and(b); w_i32_const(b, 0xa0ed); w_i32_eq(b); w_br_if(b, 1);
            w_end(b);
            w_string_length(b, rt, 15); w_local_set(b, 8);
            string_search_start(b);
            w_local_get(b, 9); w_local_get(b, 5); w_i32_const(b, -1); w_call(b, rt.fn_str_offset); w_local_tee(b, 5);
            w_i32_const(b, 0); w_i32_lt_s(b); w_br_if(b, 0);
            w_i32_const(b, -1); w_local_set(b, 13);
            w_local_get(b, 9); w_i32_load(b, 0); w_local_get(b, 7); w_i32_sub(b); w_local_set(b, 11);
            w_is_op(b, BI_STR_INDEX_OF); w_is_op(b, BI_STR_INCLUDES); w_i32_or(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 10); w_local_get(b, 5); w_call(b, rt.fn_str_index_of); w_local_set(b, 13);
            w_else(b);
                w_bi_case(b, BI_STR_ENDS_WITH); w_local_get(b, 5); w_local_get(b, 7); w_i32_sub(b); w_local_set(b, 5); w_end(b);
                w_is_op(b, BI_STR_LAST_INDEX_OF); w_local_get(b, 5); w_local_get(b, 11); w_i32_gt_s(b); w_i32_and(b);
                w_if(b, WT_VOID); w_local_get(b, 11); w_local_set(b, 5); w_end(b);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    // A start before the text is a large number here.
                    w_local_get(b, 5); w_local_get(b, 11); w_i32_const(b, 0); w_local_get(b, 11); w_i32_const(b, 0); w_i32_gt_s(b); w_select(b); w_i32_gt_u(b);
                    w_local_get(b, 11); w_i32_const(b, 0); w_i32_lt_s(b); w_i32_or(b); w_br_if(b, 1);
                    w_local_get(b, 9); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_local_get(b, 10); w_i32_load8_u(b, 8); w_i32_eq(b);
                    w_local_get(b, 7); w_i32_eqz(b); w_i32_or(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 9); w_local_get(b, 5); w_local_get(b, 10); w_call(b, rt.fn_text_at);
                        w_if(b, WT_VOID); w_local_get(b, 5); w_local_set(b, 13); w_br(b, 3); w_end(b);
                    w_end(b);
                    big_step(b, 5, -1);
                    w_is_op(b, BI_STR_LAST_INDEX_OF); w_br_if(b, 0);
                w_end(b); w_end(b);
            w_end(b);
            w_local_get(b, 14); w_if(b, WT_VOID);
                w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE); w_local_get(b, 13); w_i32_const(b, -1); w_i32_ne(b);
                w_select(b); w_return(b);
            w_end(b);
            w_local_get(b, 13); w_i32_const(b, -1); w_i32_ne(b);
            w_if(b, WT_VOID); w_local_get(b, 9); w_i32_const(b, -1); w_local_get(b, 13); w_call(b, rt.fn_str_offset); w_local_set(b, 13); w_end(b);
            w_local_get(b, 13); w_f64_convert_i32_s(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        for k in 2 {
            w_local_get(b, 15 + k); w_i32_wrap_i64(b); w_i32_const(b, 0); w_call(b, rt.fn_rx_units);
            w_local_tee(b, 9 + k); w_i32_load(b, 0); w_local_set(b, 8 - k);
        }
        string_search_start(b);
        w_local_get(b, 8); w_local_get(b, 7); w_i32_sub(b); w_local_set(b, 11);
        w_i32_const(b, -1); w_local_set(b, 13);
        w_block(b, WT_VOID);
            w_local_get(b, 7); w_local_get(b, 8); w_i32_gt_u(b); w_br_if(b, 0);
            w_bi_case(b, BI_STR_ENDS_WITH);
                w_local_get(b, 5); w_local_get(b, 7); w_i32_sub(b); w_local_set(b, 5);
            w_end(b);
            w_is_op(b, BI_STR_LAST_INDEX_OF); w_local_get(b, 5); w_local_get(b, 11); w_i32_gt_u(b); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 11); w_local_set(b, 5); w_end(b);
            w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 11); w_i32_gt_u(b); w_br_if(b, 1);
                rx_at(b, 9, 5); w_local_set(b, 12);
                w_i32_const(b, 0); w_local_set(b, 6);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 6); w_local_get(b, 7); w_i32_eq(b);
                    w_if(b, WT_VOID); w_local_get(b, 5); w_local_set(b, 13); w_br(b, 4); w_end(b);
                    rx_at(b, 12, 6); w_i32_load(b, 4); rx_at(b, 10, 6); w_i32_load(b, 4); w_i32_ne(b); w_br_if(b, 1);
                    big_step(b, 6, 1); w_br(b, 0);
                w_end(b); w_end(b);
                rx_between(b, 0, BI_STR_STARTS_WITH, BI_STR_ENDS_WITH); w_br_if(b, 1);
                w_local_get(b, 5); w_i32_const(b, -1); w_i32_const(b, 1); w_is_op(b, BI_STR_LAST_INDEX_OF);
                w_select(b); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
            w_end(b);
        w_end(b);
        w_local_get(b, 14); w_if(b, WT_VOID);
            w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE); w_local_get(b, 13); w_i32_const(b, -1); w_i32_ne(b);
            w_select(b); w_return(b);
        w_end(b);
        w_local_get(b, 13); w_f64_convert_i32_s(b); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
}

// Repeat the bytes themselves where that is right: any text that does not
// start with half a pair, and a filler of plain characters. Leave the units
// of the result in 7, and take the long way for the rest.
fn string_fill_bytes(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_block(b, WT_VOID);
        w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_tee(b, 5); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 7); w_i32_const(b, 268435440); w_i32_gt_u(b); w_br_if(b, 0);
        w_local_get(b, 7); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 7); w_local_set(b, 11);
        w_local_get(b, 9); w_i32_load(b, 4); w_local_tee(b, 12); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_is_op(b, BI_STR_REPEAT); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 9); w_i32_load8_u(b, 8); w_i32_const(b, 237); w_i32_eq(b); w_br_if(b, 1);
            w_local_get(b, 21); w_i32_trunc_sat_f64_u(b); w_local_get(b, 5); w_i32_mul(b); w_local_set(b, 11);
            w_local_get(b, 12); w_i32_const(b, STR_FLAG_JSON_CLEAN); w_i32_and(b); w_i32_const(b, STR_FLAG_UTF16_LEN); w_i32_or(b);
            w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b); w_i32_or(b); w_local_set(b, 12);
        w_else(b); w_local_get(b, 12); w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_and(b); w_local_set(b, 12); w_end(b);
        // 11 is the size of the result in bytes, 5 the bytes written.
        w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 10); w_local_get(b, 11); w_i32_store(b, 0);
        w_local_get(b, 10); w_local_get(b, 12); w_i32_store(b, 4);
        w_local_get(b, 5); w_local_get(b, 11); w_i32_gt_u(b); w_if(b, WT_VOID); w_local_get(b, 11); w_local_set(b, 5); w_end(b);
        rx_add(b, 10, 8); rx_add(b, 9, 8); w_local_get(b, 5); w_memory_copy(b);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 11); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 11); w_local_get(b, 5); w_i32_sub(b); w_local_tee(b, 6); w_local_get(b, 5); w_i32_gt_u(b);
            w_if(b, WT_VOID); w_local_get(b, 5); w_local_set(b, 6); w_end(b);
            rx_add(b, 10, 8); w_local_get(b, 5); w_i32_add(b); rx_add(b, 10, 8); w_local_get(b, 6); w_memory_copy(b);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 10); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_local_set(b, 18);
        string_filled(b, rt);
    w_end(b);
}

fn string_filled(b: u8[>..]&, rt: const RtPlan&) {
    w_bi_case(b, BI_STR_REPEAT); w_local_get(b, 18); w_return(b); w_end(b);
    w_is_op(b, BI_STR_PAD_START); w_if(b, WT_I64); w_local_get(b, 18);
    w_else(b); w_local_get(b, 15); w_end(b);
    w_is_op(b, BI_STR_PAD_START); w_if(b, WT_I64); w_local_get(b, 15); w_else(b); w_local_get(b, 18);
    w_end(b);
    w_call(b, rt.fn_str_concat); w_return(b);
}

// Repeatedly double a prefix using memory.copy. Work is linear in
// output size and the final truncation can split a surrogate pair.
fn string_fill(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_between(b, 0, BI_STR_REPEAT, BI_STR_PAD_END);
    w_if(b, WT_VOID);
        string_receiver(b, wm, rt, m);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_set(b, 21);
        w_string_length(b, rt, 15); w_local_set(b, 8);
        w_bi_case(b, BI_STR_REPEAT);
            w_local_get(b, 21); w_f64_const(b, 0.0); w_f64_lt(b);
            w_local_get(b, 21); w_f64_const(b, 1.7976931348623157e308); w_f64_gt(b); w_i32_or(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid repeat count"); w_end(b);
            w_local_get(b, 15); w_local_set(b, 16);
            w_local_get(b, 21); w_local_get(b, 8); w_f64_convert_i32_u(b); w_f64_mul(b); w_i32_trunc_sat_f64_u(b); w_local_set(b, 7);
        w_else(b);
            w_local_get(b, 21); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 7); w_local_get(b, 8); w_i32_le_u(b);
            w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
            w_local_get(b, 7); w_local_get(b, 8); w_i32_sub(b); w_local_set(b, 7);
            w_bi_arg(b, 1); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, " "); w_local_set(b, 16);
            w_else(b); w_local_get(b, 16); rx_string(b, wm, rt, m, 16); w_end(b);
        w_end(b);
        string_fill_bytes(b, wm, rt, m);
        w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_const(b, 0); w_call(b, rt.fn_rx_units);
        w_local_tee(b, 9); w_i32_load(b, 0); w_local_tee(b, 5); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
        w_local_get(b, 7); w_i32_const(b, 268435440); w_i32_gt_u(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "String too large"); w_end(b);
        w_local_get(b, 5); w_local_get(b, 7); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_i32_const(b, 2); w_i32_shl(b); w_i32_const(b, 4); w_i32_add(b);
            w_call(b, rt.fn_alloc); w_local_tee(b, 10); w_local_get(b, 7); w_i32_store(b, 0);
            rx_add(b, 10, 4); rx_add(b, 9, 4); w_local_get(b, 5); w_i32_const(b, 2); w_i32_shl(b); w_memory_copy(b);
            w_loop(b, WT_VOID);
                w_local_get(b, 7); w_local_get(b, 5); w_i32_sub(b); w_local_tee(b, 6); w_local_get(b, 5); w_i32_gt_u(b);
                w_if(b, WT_VOID); w_local_get(b, 5); w_local_set(b, 6); w_end(b);
                rx_at(b, 10, 5); w_i32_const(b, 4); w_i32_add(b); rx_add(b, 10, 4);
                w_local_get(b, 6); w_i32_const(b, 2); w_i32_shl(b); w_memory_copy(b);
                w_local_get(b, 5); w_local_get(b, 6); w_i32_add(b); w_local_tee(b, 5); w_local_get(b, 7); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b);
            w_local_get(b, 10); w_local_set(b, 9);
        w_end(b);
        w_local_get(b, 9); w_i32_const(b, 0); w_local_get(b, 7); w_call(b, rt.fn_rx_slice); w_local_set(b, 18);
        string_filled(b, rt);
    w_end(b);
}

// Scan code units, consuming a valid pair together. The buffer belongs
// to this operation, so toWellFormed can replace lone surrogates in place.
fn string_well_formed(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_is_op(b, BI_STR_IS_WELL); w_is_op(b, BI_STR_TO_WELL); w_i32_or(b);
    w_if(b, WT_VOID);
        string_receiver(b, wm, rt, m);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_const(b, 0); w_call(b, rt.fn_rx_units);
        w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 8);
        w_i32_const(b, 0); w_local_set(b, 5);
        big_loop(b, 5, 8);
            rx_at(b, 9, 5); w_local_tee(b, 10); w_i32_load(b, 4); w_local_set(b, 6);
            rx_between(b, 6, 0xd800, 0xdfff);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_i32_const(b, 0xdc00); w_i32_lt_u(b);
                rx_add(b, 5, 1); w_local_get(b, 8); w_i32_lt_u(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_i32_load(b, 8); w_local_set(b, 7);
                    rx_between(b, 7, 0xdc00, 0xdfff);
                    w_if(b, WT_VOID); big_step(b, 5, 2); w_br(b, 3); w_end(b);
                w_end(b);
                w_bi_case(b, BI_STR_IS_WELL); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
                w_local_get(b, 10); w_i32_const(b, 0xfffd); w_i32_store(b, 4);
            w_end(b);
        big_next(b, 5);
        w_bi_case(b, BI_STR_IS_WELL); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
        w_local_get(b, 9); w_i32_const(b, 0); w_local_get(b, 8); w_call(b, rt.fn_rx_slice); w_return(b);
    w_end(b);
}

// Snapshot the validated Uint8Array exactly once, including shared buffers.
// ASCII bytes already have the string encoding. Locals 6 and 8 hold the
// view and the argument count, capped at 2^20 by w_argument_length.
fn w_apply_byte_view(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 8); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text);
    w_local_tee(b, 12); w_local_get(b, 8); w_i32_store(b, 0);
    w_local_get(b, 12); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 7);
    w_local_get(b, 6); w_i32_load(b, 32); w_local_get(b, 8); w_memory_copy(b);
    w_local_get(b, 12); w_call(b, rt.fn_ascii); w_i32_eqz(b);
    w_if(b, WT_VOID);
        // fromCharCode maps high bytes to U+0080..U+00FF, even if they
        // form valid UTF-8. Each byte expands to at most two bytes.
        w_local_get(b, 8); w_i32_const(b, 2); w_i32_mul(b); w_i32_const(b, 8); w_i32_add(b);
        w_call(b, rt.fn_alloc_text); w_local_tee(b, 12); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 10);
        w_local_get(b, 7); w_local_get(b, 8); w_i32_add(b); w_local_set(b, 9);
        w_loop(b, WT_VOID);
            w_local_get(b, 10); w_local_get(b, 7); w_i32_load8_u(b, 0); w_call(b, rt.fn_encode_point); w_local_set(b, 10);
            big_step(b, 7, 1); w_local_get(b, 7); w_local_get(b, 9); w_i32_lt_u(b); w_br_if(b, 0);
        w_end(b);
        w_local_get(b, 12); w_local_get(b, 10); w_local_get(b, 12); w_i32_sub(b);
        w_i32_const(b, 8); w_i32_sub(b); w_i32_store(b, 0);
    w_end(b);
    w_local_get(b, 12); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
}

// Function.apply and Reflect.apply normally need a private argument list
// before conversion can run user code. A dense array of numeric bytes can
// instead be read twice without any observable operations. Locals 15 and
// 16 are the target and source, 14 identifies Reflect.construct.
fn w_apply_char_bytes(b: u8[>..]&, rt: const RtPlan&) {
    w_block(b, WT_VOID);
        w_local_get(b, 14); w_br_if(b, 0);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 6);
        w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 36); w_i32_const(b, BI_STR_FROM_CHAR_CODE); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 16); w_i32_wrap_i64(b); w_local_set(b, 6);
        // Recheck the view after the single observable length lookup.
        // On a miss the generic indexed reads reuse that same count.
        w_has_tag_local(b, 16, TAG_OBJ);
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_ne(b); w_br_if(b, 1);
            w_local_get(b, 6); w_i32_load(b, 28); w_i32_const(b, TAK_U8); w_i32_ne(b); w_br_if(b, 1);
            w_local_get(b, 6); w_call(b, rt.fn_typed_length); w_local_get(b, 8); w_i32_ne(b); w_br_if(b, 1);
            w_apply_byte_view(b, rt);
        w_end(b);
        w_has_tag_local(b, 16, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 12); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 24); w_local_get(b, 8); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_load(b, 28); w_local_get(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
        w_local_get(b, 8); w_local_set(b, 9);
        // All non-number values, including holes, are NaN-boxed and
        // fail the round trip. Count two bytes for U+0080..U+00FF.
        for pass in 2 {
            w_local_get(b, 6); w_i32_load(b, 32); w_local_set(b, 7);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 7); w_f64_load(b, 0);
                if pass == 0 {
                    w_local_tee(b, 21); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 11);
                    w_f64_convert_i32_u(b); w_local_get(b, 21); w_f64_ne(b); w_br_if(b, 2);
                    w_local_get(b, 11); w_i32_const(b, 255); w_i32_gt_u(b); w_br_if(b, 2);
                    w_local_get(b, 9); w_local_get(b, 11); w_i32_const(b, 7); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, 9);
                } else {
                    w_i32_trunc_sat_f64_u(b); w_local_tee(b, 11); w_i32_const(b, 128); w_i32_lt_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 10); w_local_get(b, 11); w_i32_store8(b, 0); big_step(b, 10, 1);
                    w_else(b);
                        w_local_get(b, 10); w_local_get(b, 11); w_call(b, rt.fn_encode_point); w_local_set(b, 10);
                    w_end(b);
                }
                big_step(b, 7, 8); big_step(b, 5, 1); w_br(b, 0);
            w_end(b); w_end(b);
            if pass == 0 {
                w_local_get(b, 9); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text);
                w_local_tee(b, 12); w_local_get(b, 9); w_i32_store(b, 0);
                w_local_get(b, 12); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 10);
            }
        }
        w_local_get(b, 12); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
    w_end(b);
}
