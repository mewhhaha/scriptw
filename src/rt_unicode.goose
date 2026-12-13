// Unicode tables are generated once, then searched in immutable Wasm data.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_bigint;
import rt_pattern;
import unicode_data;
import rt_collection;
import rt_string;
import rt_regex;

// (code point, packed range table) -> value, zero for missing entries.
fn emit_unicode_lookup(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    rx_load(b, 1, 0, 3);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i32_const(b, 1); w_i32_shr_u(b); w_local_set(b, 4);
        w_local_get(b, 1); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
        w_local_tee(b, 5); w_i32_load(b, 4); w_local_tee(b, 6);
        w_i32_const(b, 10); w_i32_shr_u(b); w_local_tee(b, 7); w_local_get(b, 0); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 4); w_local_set(b, 3); w_br(b, 1); w_end(b);
        w_local_get(b, 0); w_local_get(b, 7); w_i32_sub(b);
        w_local_get(b, 6); w_i32_const(b, 1023); w_i32_and(b); w_i32_le_u(b);
        w_if(b, WT_VOID); w_local_get(b, 5); w_i32_load(b, 8); w_return(b); w_end(b);
        rx_add(b, 4, 1); w_local_set(b, 2); w_br(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 0); wm_set_func_body(wm, rt.fn_unicode_lookup, 6, 0, 0, b[..]);
}

const UC_PREV_CASED: i64 = 0;
const UC_NEXT_CASED: i64 = 1;
const UC_BEFORE_DOT: i64 = 2;
const UC_AFTER_I: i64 = 3;
const UC_MORE_ABOVE: i64 = 4;
const UC_AFTER_SOFT_DOTTED: i64 = 5;

// Examine the original text so earlier conversions cannot affect context.
// The scalar buffer uses a -2 marker in the second unit of a surrogate pair.
fn emit_case_context(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_i32_const(b, 1); w_i32_const(b, -1);
    rx_eq(b, 2, UC_NEXT_CASED); rx_eq(b, 2, UC_BEFORE_DOT); w_i32_or(b);
    rx_eq(b, 2, UC_MORE_ABOVE); w_i32_or(b); w_select(b); w_local_set(b, 3);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 1); w_local_get(b, 3); w_i32_add(b); w_local_tee(b, 1);
        w_local_get(b, 0); w_i32_load(b, 0); w_i32_ge_u(b); w_br_if(b, 1);
        rx_at(b, 0, 1); w_i32_load(b, 4); w_local_set(b, 4);
        rx_eq(b, 4, -2); w_br_if(b, 0);
        w_local_get(b, 4); w_i32_const(b, rt.uc_context); w_call(b, rt.fn_unicode_lookup); w_local_set(b, 5);
        w_local_get(b, 2); w_i32_const(b, UC_NEXT_CASED); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_i32_const(b, 2); w_i32_and(b); w_br_if(b, 1);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_and(b); w_return(b);
        w_end(b);
        w_local_get(b, 5); w_i32_const(b, 8); w_i32_shr_u(b); w_local_set(b, 6);
        rx_eq(b, 2, UC_BEFORE_DOT); rx_eq(b, 4, 0x307); w_i32_and(b);
        rx_eq(b, 2, UC_AFTER_I); rx_eq(b, 4, 73); w_i32_and(b); w_i32_or(b);
        rx_eq(b, 2, UC_MORE_ABOVE); rx_eq(b, 6, 230); w_i32_and(b); w_i32_or(b);
        rx_eq(b, 2, UC_AFTER_SOFT_DOTTED); w_local_get(b, 5); w_i32_const(b, 4); w_i32_and(b);
        w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b); w_i32_or(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_return(b); w_end(b);
        rx_eq(b, 6, 0); w_br_if(b, 1);
        rx_eq(b, 6, 230); rx_eq(b, 2, UC_MORE_ABOVE); w_i32_eqz(b); w_i32_and(b); w_br_if(b, 1);
        w_br(b, 0);
    w_end(b); w_end(b); w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_case_context, 4, 0, 0, b[..]);
}

fn emit_unicode_tables(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var bytes: u8[>..] = [];
    rt.uc_context = rt.data_end; unicode_context(bytes);
    rt.uc_lower = rt.data_end + bytes.len; unicode_lower(bytes);
    rt.uc_upper = rt.data_end + bytes.len; unicode_upper(bytes);
    rt.uc_expansions = rt.data_end + bytes.len; unicode_expansions(bytes);
    rt.uc_canonical = rt.data_end + bytes.len; unicode_canonical(bytes);
    rt.uc_compatibility = rt.data_end + bytes.len; unicode_compatibility(bytes);
    rt.uc_sequences = rt.data_end + bytes.len; unicode_decompositions(bytes);
    rt.uc_pairs = rt.data_end + bytes.len; unicode_pairs(bytes);
    wm_add_data(wm, rt.data_end, bytes[..]); rt.data_end = rt_align8(rt.data_end + bytes.len);
    emit_unicode_lookup(wm, rt); emit_case_context(wm, rt);
    emit_uc_compose(wm, rt); emit_normalize(wm, rt, m);
}

// Validate the language and subtag boundaries of every requested locale.
// Only the first language determines casing. 1 = Turkic, 2 = Lithuanian.
fn case_locale(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_const(b, 12, 0);
    w_bi_arg(b, 0); w_local_set(b, 16);
    w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_has_tag_local(b, 16, TAG_STR);
        w_if(b, WT_VOID); rx_const(b, 8, 1);
        w_else(b); w_arraylike_length(b, wm, rt, m, 16); w_local_set(b, 8); w_end(b);
        rx_const(b, 5, 0); rx_const(b, 11, 0);
        big_loop(b, 5, 8);
            w_has_tag_local(b, 16, TAG_STR);
            w_if(b, WT_VOID); w_local_get(b, 16); w_local_set(b, 17);
            w_else(b);
                w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_local_tee(b, 17);
                w_local_get(b, 16); w_call(b, rt.fn_in); w_i64_const(b, JS_FALSE); w_i64_eq(b);
                w_if(b, WT_VOID); rx_step(b, 5, 1); w_br(b, 2); w_end(b);
                w_local_get(b, 16); w_local_get(b, 17); w_call(b, rt.fn_prop_get); w_local_set(b, 17);
                w_has_tag_local(b, 17, TAG_STR); w_is_objlike_local(b, 17); w_i32_or(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid locale element"); w_end(b);
                w_local_get(b, 17); rx_string(b, wm, rt, m, 17);
            w_end(b);
            w_local_get(b, 17); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 7);
            rx_const(b, 10, 0); rx_const(b, 13, 0); rx_const(b, 14, 0);
            rx_const(b, 6, 0); big_loop(b, 6, 7);
                w_local_get(b, 9); w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 10);
                rx_eq(b, 10, 45);
                w_if(b, WT_VOID);
                    rx_eq(b, 13, 0); rx_eq(b, 14, 0); rx_eq(b, 13, 1); w_i32_and(b); w_i32_or(b);
                    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid language tag"); w_end(b);
                    rx_const(b, 14, 1); rx_const(b, 13, 0);
                w_else(b);
                    rx_step(b, 13, 1); rx_between(b, 10, 65, 90); rx_between(b, 10, 97, 122); w_i32_or(b);
                    rx_between(b, 10, 48, 57); w_local_get(b, 14); w_i32_and(b); w_i32_or(b); w_i32_eqz(b);
                    w_local_get(b, 13); w_i32_const(b, 8); w_i32_gt_u(b); w_i32_or(b);
                    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid language tag"); w_end(b);
                w_end(b);
            big_next(b, 6);
            w_local_get(b, 13); w_i32_const(b, 2); w_i32_lt_u(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid language tag"); w_end(b);
            rx_eq(b, 11, 0); w_if(b, WT_VOID);
                rx_const(b, 11, 1);
                rx_eq(b, 7, 2); w_if(b, WT_I32); w_i32_const(b, 1);
                w_else(b); w_local_get(b, 9); w_i32_load8_u(b, 10); w_i32_const(b, 45); w_i32_eq(b); w_end(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 9); w_i32_load16_u(b, 8); w_i32_const(b, 0x2020); w_i32_or(b); w_local_set(b, 10);
                    rx_eq(b, 10, 0x7274); rx_eq(b, 10, 0x7a61); w_i32_or(b);
                    w_if(b, WT_VOID); rx_const(b, 12, 1); w_end(b);
                    rx_eq(b, 10, 0x746c); w_if(b, WT_VOID); rx_const(b, 12, 2); w_end(b);
                w_end(b);
            w_end(b);
        big_next(b, 5);
    w_end(b);
}

fn case_test(b: u8[>..]&, rt: const RtPlan&, mode: i64) {
    w_local_get(b, 9); w_local_get(b, 5); w_i32_const(b, mode); w_call(b, rt.fn_case_context);
}

fn case_emit(b: u8[>..]&, rt: const RtPlan&, cp: i64) {
    w_local_get(b, 10); w_i32_const(b, cp); w_call(b, rt.fn_encode_point); w_local_set(b, 10);
}

fn case_upper(b: u8[>..]&) {
    w_is_op(b, BI_STR_TO_UPPER); w_is_op(b, BI_STR_LOCALE_UPPER); w_i32_or(b);
}

// Apply the conditional entries from Unicode SpecialCasing before the
// default mappings. The enclosing block exits after emitting one mapping.
fn case_special(b: u8[>..]&, rt: const RtPlan&) {
    case_upper(b);
    w_if(b, WT_VOID);
        rx_eq(b, 12, 1); rx_eq(b, 6, 105); w_i32_and(b);
        w_if(b, WT_VOID); case_emit(b, rt, 0x130); w_br(b, 2); w_end(b);
        rx_eq(b, 12, 2); rx_eq(b, 6, 0x307); w_i32_and(b);
        w_if(b, WT_VOID); case_test(b, rt, UC_AFTER_SOFT_DOTTED); w_br_if(b, 2); w_end(b);
    w_else(b);
        rx_eq(b, 6, 0x3a3);
        w_if(b, WT_VOID);
            case_test(b, rt, UC_PREV_CASED); case_test(b, rt, UC_NEXT_CASED); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID); case_emit(b, rt, 0x3c2); w_br(b, 3); w_end(b);
        w_end(b);
        rx_eq(b, 12, 1);
        w_if(b, WT_VOID);
            rx_eq(b, 6, 0x130); w_if(b, WT_VOID); case_emit(b, rt, 105); w_br(b, 3); w_end(b);
            rx_eq(b, 6, 0x307); w_if(b, WT_VOID); case_test(b, rt, UC_AFTER_I); w_br_if(b, 3); w_end(b);
            rx_eq(b, 6, 73); w_if(b, WT_VOID);
                case_test(b, rt, UC_BEFORE_DOT); w_i32_eqz(b);
                w_if(b, WT_VOID); case_emit(b, rt, 0x131); w_br(b, 4); w_end(b);
            w_end(b);
        w_end(b);
        rx_eq(b, 12, 2);
        w_if(b, WT_VOID);
            let accented: i64[3] = [0xcc, 0xcd, 0x128];
            let marks: i64[3] = [0x300, 0x301, 0x303];
            let letters: i64[3] = [73, 74, 0x12e];
            let small: i64[3] = [105, 106, 0x12f];
            for i in 3 {
                rx_eq(b, 6, accented[i]); w_if(b, WT_VOID);
                    case_emit(b, rt, 105); case_emit(b, rt, 0x307); case_emit(b, rt, marks[i]); w_br(b, 3);
                w_end(b);
                rx_eq(b, 6, letters[i]); w_if(b, WT_VOID);
                    case_test(b, rt, UC_MORE_ABOVE);
                    w_if(b, WT_VOID); case_emit(b, rt, small[i]); case_emit(b, rt, 0x307); w_br(b, 4); w_end(b);
                w_end(b);
            }
        w_end(b);
    w_end(b);
}

fn string_case(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    case_upper(b); w_is_op(b, BI_STR_TO_LOWER); w_i32_or(b); w_is_op(b, BI_STR_LOCALE_LOWER); w_i32_or(b);
    w_if(b, WT_VOID);
        string_receiver(b, wm, rt, m);
        w_is_op(b, BI_STR_LOCALE_LOWER); w_is_op(b, BI_STR_LOCALE_UPPER); w_i32_or(b);
        w_if(b, WT_VOID); case_locale(b, wm, rt, m); w_end(b);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 8);
        w_local_get(b, 9); w_i32_const(b, 1); w_call(b, rt.fn_rx_units); w_local_set(b, 9);
        // Up to three encoded bytes per input byte (I plus dot above).
        w_local_get(b, 8); w_i32_const(b, 3); w_i32_mul(b); w_i32_const(b, 8); w_i32_add(b);
        w_call(b, rt.fn_alloc); w_local_tee(b, 11); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 10);
        rx_load(b, 9, 0, 8); rx_const(b, 5, 0);
        big_loop(b, 5, 8);
            rx_at(b, 9, 5); w_i32_load(b, 4); w_local_set(b, 6);
            w_block(b, WT_VOID);
                rx_eq(b, 6, -2); w_br_if(b, 0);
                case_special(b, rt);
                w_local_get(b, 6); w_i32_const(b, rt.uc_upper); w_i32_const(b, rt.uc_lower); case_upper(b); w_select(b);
                w_call(b, rt.fn_unicode_lookup); w_local_tee(b, 7); w_i32_const(b, 0x110000); w_i32_lt_s(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_local_get(b, 6); w_local_get(b, 7); w_i32_add(b);
                    w_call(b, rt.fn_encode_point); w_local_set(b, 10);
                w_else(b);
                    rx_step(b, 7, rt.uc_expansions - 0x110000); rx_load(b, 7, 0, 13);
                    rx_const(b, 14, 0); big_loop(b, 14, 13);
                        w_local_get(b, 10); rx_at(b, 7, 14); w_i32_load(b, 4); w_call(b, rt.fn_encode_point); w_local_set(b, 10);
                    big_next(b, 14);
                w_end(b);
            w_end(b);
        big_next(b, 5);
        w_local_get(b, 11); w_local_get(b, 10); w_local_get(b, 11); w_i32_sub(b); w_i32_const(b, 8); w_i32_sub(b); w_i32_store(b, 0);
        w_local_get(b, 11); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
    w_end(b);
}

// Compose a starter and the next unblocked code point. Hangul L + V
// and LV + T use arithmetic, all other pairs use the sorted UCD table.
fn emit_uc_compose(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    rx_between(b, 0, 0x1100, 0x1112); rx_between(b, 1, 0x1161, 0x1175); w_i32_and(b);
    w_if(b, WT_VOID);
        rx_add(b, 0, -0x1100); w_i32_const(b, 21); w_i32_mul(b); rx_add(b, 1, -0x1161); w_i32_add(b);
        w_i32_const(b, 28); w_i32_mul(b); w_i32_const(b, 0xac00); w_i32_add(b); w_return(b);
    w_end(b);
    rx_between(b, 0, 0xac00, 0xd7a3); rx_between(b, 1, 0x11a8, 0x11c2); w_i32_and(b);
    w_if(b, WT_VOID);
        rx_add(b, 0, -0xac00); w_i32_const(b, 28); w_i32_rem_u(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 0); rx_add(b, 1, -0x11a7); w_i32_add(b); w_return(b); w_end(b);
    w_end(b);
    w_i32_const(b, rt.uc_pairs); w_i32_load(b, 0); w_local_set(b, 3);
    big_loop(b, 2, 3);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i32_const(b, 1); w_i32_shr_u(b); w_local_tee(b, 4);
        w_i32_const(b, 12); w_i32_mul(b); w_i32_const(b, rt.uc_pairs + 4); w_i32_add(b); w_local_set(b, 5);
        for k in 2 {
            rx_load(b, 5, k * 4, 6);
            w_local_get(b, 6); w_local_get(b, k); w_i32_gt_u(b);
            w_if(b, WT_VOID); w_local_get(b, 4); w_local_set(b, 3); w_br(b, 1); w_end(b);
            w_local_get(b, 6); w_local_get(b, k); w_i32_lt_u(b);
            w_if(b, WT_VOID); rx_add(b, 4, 1); w_local_set(b, 2); w_br(b, 1); w_end(b);
        }
        w_local_get(b, 5); w_i32_load(b, 8); w_return(b);
    w_end(b); w_end(b); w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_uc_compose, 5, 0, 0, b[..]);
}

// Append scalar 6 to [8,9), with its combining class in the high byte.
// Insertion is stable within a sequence and never crosses a starter.
fn uc_append(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 6); w_i32_const(b, rt.uc_context); w_call(b, rt.fn_unicode_lookup);
    w_i32_const(b, 8); w_i32_shr_u(b); w_local_set(b, 10);
    w_local_get(b, 9); w_local_set(b, 11);
    w_local_get(b, 10); w_if(b, WT_VOID);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 8); w_local_get(b, 11); w_i32_eq(b); w_br_if(b, 1);
            rx_add(b, 11, -4); w_i32_load(b, 0); w_local_tee(b, 12);
            w_i32_const(b, 24); w_i32_shr_u(b); w_local_get(b, 10); w_i32_le_u(b); w_br_if(b, 1);
            rx_store(b, 11, 0, 12); rx_step(b, 11, -4); w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
    w_local_get(b, 11); w_local_get(b, 10); w_i32_const(b, 24); w_i32_shl(b);
    w_local_get(b, 6); w_i32_or(b); w_i32_store(b, 0); rx_step(b, 9, 4);
}

fn uc_hangul_part(b: u8[>..]&, base: i64, divisor: i64, modulus: i64) {
    rx_add(b, 5, -0xac00);
    if divisor > 1 { w_i32_const(b, divisor); w_i32_div_u(b); }
    if modulus > 0 { w_i32_const(b, modulus); w_i32_rem_u(b); }
    w_i32_const(b, base); w_i32_add(b); w_local_set(b, 6);
}

// (string pointer, form bits: 1 = decompose only, 2 = compatibility)
// First replace input scalars by mapping IDs and count the output. The
// final WTF-8 representation fits in the same four bytes per scalar.
fn emit_normalize(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_rx_units); w_local_tee(b, 2); w_i32_load(b, 0); w_local_set(b, 3);
    big_loop(b, 4, 3);
        rx_at(b, 2, 4); w_i32_load(b, 4); w_local_set(b, 5);
        w_block(b, WT_VOID);
            rx_eq(b, 5, -2); w_br_if(b, 0);
            rx_between(b, 5, 0xac00, 0xd7a3);
            w_if(b, WT_VOID);
                rx_step(b, 7, 3); w_br(b, 1);
            w_end(b);
            rx_const(b, 6, 0);
            w_local_get(b, 1); w_i32_const(b, 2); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_i32_const(b, rt.uc_compatibility); w_call(b, rt.fn_unicode_lookup); w_local_set(b, 6);
            w_end(b);
            rx_eq(b, 6, 0); w_if(b, WT_VOID);
                w_local_get(b, 5); w_i32_const(b, rt.uc_canonical); w_call(b, rt.fn_unicode_lookup); w_local_set(b, 6);
            w_end(b);
            rx_eq(b, 6, 0); w_if(b, WT_VOID); rx_step(b, 7, 1); w_br(b, 1); w_end(b);
            rx_step(b, 6, -1); rx_at(b, 2, 4); w_local_get(b, 6); w_i32_store(b, 4);
            w_local_get(b, 7); w_local_get(b, 6); w_i32_const(b, 0x110000); w_i32_lt_u(b);
            w_if(b, WT_I32); w_i32_const(b, 1);
            w_else(b); rx_add(b, 6, rt.uc_sequences - 0x110000); w_i32_load(b, 0); w_end(b);
            w_i32_add(b); w_local_set(b, 7);
        w_end(b);
        w_local_get(b, 7); w_i32_const(b, 268435440); w_i32_gt_u(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Normalized string too large"); w_end(b);
    big_next(b, 4);
    w_local_get(b, 7); w_i32_const(b, 2); w_i32_shl(b); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc);
    w_local_tee(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 8); w_local_set(b, 9);
    rx_const(b, 4, 0); big_loop(b, 4, 3);
        rx_at(b, 2, 4); w_i32_load(b, 4); w_local_set(b, 5);
        w_block(b, WT_VOID);
            rx_eq(b, 5, -2); w_br_if(b, 0);
            rx_between(b, 5, 0xac00, 0xd7a3);
            w_if(b, WT_VOID);
                uc_hangul_part(b, 0x1100, 588, 0); uc_append(b, rt);
                uc_hangul_part(b, 0x1161, 28, 21); uc_append(b, rt);
                uc_hangul_part(b, 0x11a7, 1, 28); rx_eq(b, 6, 0x11a7); w_br_if(b, 1);
                uc_append(b, rt); w_br(b, 1);
            w_end(b);
            w_local_get(b, 5); w_i32_const(b, 0x110000); w_i32_lt_u(b);
            w_if(b, WT_VOID); w_local_get(b, 5); w_local_set(b, 6); uc_append(b, rt);
            w_else(b);
                rx_step(b, 5, rt.uc_sequences - 0x110000); rx_load(b, 5, 0, 7);
                rx_const(b, 13, 0); big_loop(b, 13, 7);
                    rx_at(b, 5, 13); w_i32_load(b, 4); w_local_set(b, 6); uc_append(b, rt);
                big_next(b, 13);
            w_end(b);
        w_end(b);
    big_next(b, 4);
    w_local_get(b, 1); w_i32_const(b, 1); w_i32_and(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        // 2 = starter pointer, 3 = blocking class, 4 = read, 5 = write.
        rx_const(b, 2, 0); rx_const(b, 3, 0);
        w_local_get(b, 8); w_local_tee(b, 4); w_local_set(b, 5);
        big_loop(b, 4, 9);
            rx_load(b, 4, 0, 6); rx_step(b, 4, 4);
            w_local_get(b, 6); w_i32_const(b, 24); w_i32_shr_u(b); w_local_set(b, 7);
            w_local_get(b, 6); w_i32_const(b, 0x1fffff); w_i32_and(b); w_local_set(b, 6);
            rx_eq(b, 3, 0); w_local_get(b, 3); w_local_get(b, 7); w_i32_lt_u(b); w_i32_or(b);
            rx_eq(b, 2, 0); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_load(b, 0); w_local_get(b, 6); w_call(b, rt.fn_uc_compose); w_local_tee(b, 10);
                w_if(b, WT_VOID); rx_store(b, 2, 0, 10); w_br(b, 2); w_end(b);
            w_end(b);
            w_local_get(b, 7); w_local_tee(b, 3); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 5); w_local_set(b, 2); w_end(b);
            rx_store(b, 5, 0, 6); rx_step(b, 5, 4); w_br(b, 0);
        w_end(b); w_end(b); w_local_get(b, 5); w_local_set(b, 9);
    w_end(b);
    w_local_get(b, 8); w_local_tee(b, 4); w_local_set(b, 5);
    big_loop(b, 4, 9);
        w_local_get(b, 5); w_local_get(b, 4); w_i32_load(b, 0); w_i32_const(b, 0x1fffff); w_i32_and(b);
        w_call(b, rt.fn_encode_point); w_local_set(b, 5); rx_step(b, 4, 4); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 0); w_local_get(b, 5); w_local_get(b, 8); w_i32_sub(b); w_i32_store(b, 0);
    w_local_get(b, 0); wm_set_func_body(wm, rt.fn_normalize, 12, 0, 0, b[..]);
}

fn string_normalize(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_STR_NORMALIZE);
        string_receiver(b, wm, rt, m);
        rx_const(b, 5, 0);
        w_bi_arg(b, 0); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 16); rx_string(b, wm, rt, m, 16);
            let forms: const u8[:][4] = ["NFC", "NFD", "NFKC", "NFKD"];
            w_block(b, WT_VOID);
            for k in 4 {
                w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_const(b, rt_static_str(wm, rt, m, forms[k])); w_call(b, rt.fn_str_eq);
                w_if(b, WT_VOID); rx_const(b, 5, k); w_br(b, 1); w_end(b);
            }
            big_error(b, wm, rt, m, 3, "Invalid normalization form");
            w_end(b);
        w_end(b);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_get(b, 5); w_call(b, rt.fn_normalize);
        w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
    w_end(b);
    // Canonically equivalent strings compare equal. Default ordering is
    // by decomposed scalar value until locale collation is available.
    w_bi_case(b, BI_STR_LOCALE_COMPARE);
        string_receiver(b, wm, rt, m); w_bi_arg(b, 0); rx_string(b, wm, rt, m, 16);
        for k in 2 {
            w_local_get(b, 15 + k); w_i32_wrap_i64(b); w_i32_const(b, 1); w_call(b, rt.fn_normalize);
        }
        w_call(b, rt.fn_str_cmp); w_f64_convert_i32_s(b); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
}
