// Positions in texts. JavaScript counts UTF-16 units and the runtime keeps
// WTF-8 bytes, so a position in a long text that is not ASCII needs a count.
// The last few such texts keep marks on the way: one for every so many units,
// and the place of the last read. Programs that go backwards, jump about or
// compare two texts then count a few words instead of the whole text.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_bigint;

const TEXT_MARKS: i64 = 4;         // texts with marks at the same time
const TEXT_MARK_MAX: i64 = 512;    // marks for each
const TEXT_MARK_MIN_BYTES: i64 = 64;
// A record: the text, the first offset without marks and the units before
// it, the number of marks, the log2 of the units between two, and the place
// of the last read as offset and units. The marks follow: an offset at a
// whole word and the units before it. The character that holds the unit
// `i << shift` begins in the word of mark i or after it.
const TM_TEXT: i64 = 0;
const TM_END: i64 = 4;
const TM_UNITS: i64 = 8;
const TM_COUNT: i64 = 12;
const TM_SHIFT: i64 = 16;
const TM_LAST: i64 = 20;
const TM_LAST_UNITS: i64 = 24;
const TM_LIST: i64 = 32;
const TM_SIZE: i64 = TM_LIST + TEXT_MARK_MAX * 8;
// Behind the records: a text whose units were counted, its size then, and
// their number. A text that grows in place is counted on from there.
const TEXT_COUNTED: i64 = TEXT_MARKS * TM_SIZE;
const TEXT_COUNTED_MIN: i64 = 256;
const HIGH_BITS: i64 = -9187201950435737472;

// Count the UTF-16 units that begin in the word `x`: each byte that does not
// continue a character, and the four-byte ones twice.
fn w_word_units(b: u8[>..]&, x: i64) {
    w_local_get(b, x); w_i64_const(b, HIGH_BITS); w_i64_and(b); w_i64_eqz(b);
    w_if(b, WT_I32); w_i32_const(b, 8);
    w_else(b);
        w_i64_const(b, 8);
        w_local_get(b, x); w_local_get(b, x); w_i64_const(b, 1); w_i64_shl(b); w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
        w_i64_const(b, HIGH_BITS); w_i64_and(b); w_i64_popcnt(b); w_i64_sub(b);
        w_local_get(b, x);
        for k in 3 { w_local_get(b, x); w_i64_const(b, k + 1); w_i64_shl(b); w_i64_and(b); }
        w_i64_const(b, HIGH_BITS); w_i64_and(b); w_i64_popcnt(b); w_i64_add(b); w_i32_wrap_i64(b);
    w_end(b);
}

fn w_text_word(b: u8[>..]&, text: i64, offset: i64) {
    w_local_get(b, text); w_local_get(b, offset); w_i32_add(b); w_i64_load(b, 8);
}

// Let a text into the records. g_utf16_string is the highest one in them, so
// that the collector and the arenas can drop them all with one store.
fn w_text_track(b: u8[>..]&, rt: const RtPlan&, text: i64) {
    w_global_get(b, rt.g_utf16_string); w_i32_eqz(b);
    w_if(b, WT_VOID);
        for k in TEXT_MARKS { w_i32_const(b, rt.text_marks + k * TM_SIZE); w_i32_const(b, 0); w_i32_store(b, TM_TEXT); }
        w_i32_const(b, rt.text_marks + TEXT_COUNTED); w_i32_const(b, 0); w_i32_store(b, 0);
        w_i32_const(b, rt.text_marks); w_global_set(b, rt.g_text_last);
    w_end(b);
    w_local_get(b, text); w_global_get(b, rt.g_utf16_string); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_local_get(b, text); w_global_set(b, rt.g_utf16_string); w_end(b);
}

// (text, unit, offset) -> record. Set marks until the unit or the offset is
// behind them, or until less than a word of the text is left. -1 means no
// limit. A text that grew in place since keeps its marks.
fn emit_text_marks(wm: WasmModule&, rt: RtPlan&) {
    var b: u8[>..] = [];
    rt.text_marks = rt_align8(rt.data_end);
    rt.data_end = rt.text_marks + TEXT_COUNTED + 16;
    // 3 record, 4 offset, 5 units, 6 last offset with a whole word, 7 units
    // behind the word, 8 marks, 9 scratch, 10 word
    w_text_track(b, rt, 0);
    w_block(b, WT_VOID);
        w_global_get(b, rt.g_text_last); w_local_tee(b, 3); w_i32_load(b, TM_TEXT); w_local_get(b, 0); w_i32_eq(b); w_br_if(b, 0);
        for k in TEXT_MARKS {
            w_i32_const(b, rt.text_marks + k * TM_SIZE); w_local_tee(b, 3);
            w_i32_load(b, TM_TEXT); w_local_get(b, 0); w_i32_eq(b); w_br_if(b, 0);
        }
        // Take the record after the last one used.
        w_global_get(b, rt.g_text_last); w_i32_const(b, TM_SIZE); w_i32_add(b); w_local_tee(b, 3);
        w_i32_const(b, rt.text_marks + TEXT_MARKS * TM_SIZE); w_i32_eq(b);
        w_if(b, WT_VOID); w_i32_const(b, rt.text_marks); w_local_set(b, 3); w_end(b);
        w_local_get(b, 3); w_i32_const(b, 0); w_i32_const(b, TM_LIST); w_memory_fill(b);
        w_local_get(b, 3); w_local_get(b, 0); w_i32_store(b, TM_TEXT);
        w_local_get(b, 3); w_i32_const(b, 6); w_i32_store(b, TM_SHIFT);
    w_end(b);
    w_local_get(b, 3); w_global_set(b, rt.g_text_last);
    w_local_get(b, 3); w_i32_load(b, TM_END); w_local_set(b, 4);
    w_local_get(b, 3); w_i32_load(b, TM_UNITS); w_local_set(b, 5);
    w_local_get(b, 3); w_i32_load(b, TM_COUNT); w_local_set(b, 8);
    w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, 8); w_i32_sub(b); w_local_set(b, 6);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 4); w_local_get(b, 6); w_i32_gt_u(b); w_br_if(b, 1);
        w_local_get(b, 5); w_local_get(b, 1); w_i32_gt_u(b); w_br_if(b, 1);
        w_local_get(b, 4); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_text_word(b, 0, 4); w_local_set(b, 10);
        w_word_units(b, 10); w_local_get(b, 5); w_i32_add(b); w_local_tee(b, 7);
        w_local_get(b, 8); w_local_get(b, 3); w_i32_load(b, TM_SHIFT); w_i32_shl(b); w_i32_gt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_i32_const(b, TEXT_MARK_MAX); w_i32_eq(b);
            w_if(b, WT_VOID);
                // Keep every second mark and double the distance.
                w_i32_const(b, 1); w_local_set(b, 8);
                w_loop(b, WT_VOID);
                    w_local_get(b, 3); w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_tee(b, 9);
                    w_local_get(b, 9); w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, TM_LIST);
                    w_i64_store(b, TM_LIST);
                    w_local_get(b, 8); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 8); w_i32_const(b, TEXT_MARK_MAX / 2); w_i32_lt_u(b); w_br_if(b, 0);
                w_end(b);
                w_local_get(b, 3); w_local_get(b, 3); w_i32_load(b, TM_SHIFT); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, TM_SHIFT);
                w_br(b, 2);
            w_end(b);
            w_local_get(b, 3); w_local_get(b, 8); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_tee(b, 9);
            w_local_get(b, 4); w_i32_store(b, TM_LIST); w_local_get(b, 9); w_local_get(b, 5); w_i32_store(b, TM_LIST + 4);
            big_step(b, 8, 1);
        w_end(b);
        w_local_get(b, 7); w_local_set(b, 5);
        big_step(b, 4, 8); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 3); w_local_get(b, 4); w_i32_store(b, TM_END);
    w_local_get(b, 3); w_local_get(b, 5); w_i32_store(b, TM_UNITS);
    w_local_get(b, 3); w_local_get(b, 8); w_i32_store(b, TM_COUNT);
    w_local_get(b, 3);
    wm_set_func_body(wm, rt.fn_text_marks, 7, 1, 0, b[..]);
}

// (text, unit) -> the offset of the character that holds the unit, or the
// length in bytes when the text is shorter. g_text_units is the number of
// units before it.
fn emit_text_seek(wm: WasmModule&, rt: RtPlan&) {
    var b: u8[>..] = [];
    // 2 bytes, 3 offset, 4 units, 5 record, 6 byte, 7 units of it, 8 word
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 2);
    w_block(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, TEXT_MARK_MIN_BYTES); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            // Most programs go on from the last read.
            w_global_get(b, rt.g_utf16_string);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_text_last); w_local_tee(b, 5); w_i32_load(b, TM_TEXT); w_local_get(b, 0); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 1); w_local_get(b, 5); w_i32_load(b, TM_LAST_UNITS); w_local_tee(b, 4); w_i32_sub(b);
                    w_i32_const(b, 8); w_i32_lt_u(b);
                    w_if(b, WT_VOID); w_local_get(b, 5); w_i32_load(b, TM_LAST); w_local_set(b, 3); w_br(b, 4); w_end(b);
                w_end(b);
            w_end(b);
            w_local_get(b, 0); w_local_get(b, 1); w_i32_const(b, -1); w_call(b, rt.fn_text_marks); w_local_set(b, 5);
            w_local_get(b, 5); w_i32_load(b, TM_LAST); w_local_set(b, 3);
            w_local_get(b, 1); w_local_get(b, 5); w_i32_load(b, TM_LAST_UNITS); w_local_tee(b, 4); w_i32_sub(b); w_local_tee(b, 7);
            w_i32_const(b, 8); w_i32_lt_u(b); w_br_if(b, 1);
            w_local_get(b, 7); w_i32_const(b, -8); w_i32_gt_u(b);
            w_if(b, WT_VOID);
                // A few characters back.
                w_loop(b, WT_VOID);
                    w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 3);
                    w_local_get(b, 0); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 6);
                    w_i32_const(b, 192); w_i32_and(b); w_i32_const(b, 128); w_i32_eq(b); w_br_if(b, 0);
                    w_local_get(b, 4); w_i32_const(b, 1); w_i32_sub(b);
                    w_local_get(b, 6); w_i32_const(b, 240); w_i32_ge_u(b); w_i32_sub(b); w_local_tee(b, 4);
                    w_local_get(b, 1); w_i32_gt_u(b); w_br_if(b, 0);
                w_end(b);
                w_br(b, 2);
            w_end(b);
            w_local_get(b, 1); w_local_get(b, 5); w_i32_load(b, TM_UNITS); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 1); w_local_get(b, 5); w_i32_load(b, TM_SHIFT); w_i32_shr_u(b);
                w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_tee(b, 6);
                w_i32_load(b, TM_LIST); w_local_set(b, 3);
                w_local_get(b, 6); w_i32_load(b, TM_LIST + 4); w_local_set(b, 4);
            w_else(b);
                w_local_get(b, 5); w_i32_load(b, TM_END); w_local_set(b, 3);
                w_local_get(b, 5); w_i32_load(b, TM_UNITS); w_local_set(b, 4);
            w_end(b);
        w_else(b); w_i32_const(b, 0); w_local_set(b, 4); w_end(b);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 2); w_i32_gt_u(b); w_br_if(b, 1);
            w_text_word(b, 0, 3); w_local_set(b, 8);
            w_word_units(b, 8); w_local_get(b, 4); w_i32_add(b); w_local_tee(b, 7);
            w_local_get(b, 1); w_i32_gt_u(b); w_br_if(b, 1);
            w_local_get(b, 7); w_local_set(b, 4); big_step(b, 3, 8); w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 6);
        w_i32_const(b, 192); w_i32_and(b); w_i32_const(b, 128); w_i32_eq(b);
        w_if(b, WT_VOID); big_step(b, 3, 1); w_br(b, 1); w_end(b);
        w_local_get(b, 6); w_i32_const(b, 240); w_i32_ge_u(b); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, 4); w_i32_add(b); w_local_tee(b, 7);
        w_local_get(b, 1); w_i32_gt_u(b); w_br_if(b, 1);
        w_local_get(b, 7); w_local_set(b, 4);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b);
        for lead in [192, 224, 240] { w_local_get(b, 6); w_i32_const(b, lead); w_i32_ge_u(b); w_i32_add(b); }
        w_local_set(b, 3); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 4); w_global_set(b, rt.g_text_units);
    w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
    w_local_get(b, 5);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 3); w_i32_store(b, TM_LAST);
        w_local_get(b, 5); w_local_get(b, 4); w_i32_store(b, TM_LAST_UNITS);
    w_end(b);
    w_local_get(b, 3);
    wm_set_func_body(wm, rt.fn_text_seek, 6, 1, 0, b[..]);
}

// (text, offset) -> the units before the offset, which starts a character
// or is the end of the text.
fn emit_text_units(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 2 offset, 3 units, 4 record, 5 and 6 bounds, 7 middle, 8 word
    w_local_get(b, 1); w_i32_const(b, TEXT_MARK_MIN_BYTES); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_const(b, -1); w_local_get(b, 1); w_call(b, rt.fn_text_marks); w_local_tee(b, 4);
        w_i32_load(b, TM_END); w_local_get(b, 1); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i32_load(b, TM_END); w_local_set(b, 2);
            w_local_get(b, 4); w_i32_load(b, TM_UNITS); w_local_set(b, 3);
        w_else(b);
            // The last mark that is not behind the offset.
            w_local_get(b, 4); w_i32_load(b, TM_COUNT); w_local_set(b, 6);
            w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 6); w_i32_add(b); w_i32_const(b, 1); w_i32_shr_u(b); w_local_tee(b, 7);
                w_local_get(b, 5); w_i32_ne(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 4); w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i32_load(b, TM_LIST);
                    w_local_get(b, 1); w_i32_le_u(b);
                    w_if(b, WT_VOID); w_local_get(b, 7); w_local_set(b, 5); w_else(b); w_local_get(b, 7); w_local_set(b, 6); w_end(b);
                    w_br(b, 1);
                w_end(b);
            w_end(b);
            w_local_get(b, 4); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_tee(b, 7);
            w_i32_load(b, TM_LIST); w_local_set(b, 2);
            w_local_get(b, 7); w_i32_load(b, TM_LIST + 4); w_local_set(b, 3);
        w_end(b);
    w_end(b);
    w_text_units_to(b, 0, 2, 1, 3, 8);
    w_local_get(b, 4);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_local_get(b, 0); w_i32_load(b, 0); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 1); w_i32_store(b, TM_LAST);
            w_local_get(b, 4); w_local_get(b, 3); w_i32_store(b, TM_LAST_UNITS);
        w_end(b);
    w_end(b);
    w_local_get(b, 3);
    wm_set_func_body(wm, rt.fn_text_units, 6, 1, 0, b[..]);
}

// Add the units between two offsets. Texts are padded to whole words.
fn w_text_units_to(b: u8[>..]&, text: i64, from: i64, to: i64, units: i64, word: i64) {
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, from); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, to); w_i32_gt_u(b); w_br_if(b, 1);
        w_text_word(b, text, from); w_local_set(b, word);
        w_word_units(b, word); w_local_get(b, units); w_i32_add(b); w_local_set(b, units);
        big_step(b, from, 8); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, to); w_local_get(b, from); w_i32_sub(b); w_local_tee(b, from);
    w_if(b, WT_VOID);
        // Move the rest to the high bytes: the free ones count as ASCII.
        w_local_get(b, text); w_local_get(b, to); w_i32_add(b); w_i64_load(b, 0);
        w_i64_const(b, 64); w_local_get(b, from); w_i64_extend_i32_u(b); w_i64_const(b, 3); w_i64_shl(b); w_i64_sub(b);
        w_i64_shr_u(b); w_local_set(b, word);
        w_word_units(b, word); w_local_get(b, units); w_i32_add(b);
        w_i32_const(b, 8); w_i32_sub(b); w_local_get(b, from); w_i32_add(b); w_local_set(b, units);
    w_end(b);
}

// ECMAScript indexes UTF-16 code units. The runtime keeps UTF-8 byte lengths
// for WASI and accepts WTF-8 for lone surrogates. Index -1 asks for length.
fn emit_rt_utf16_at(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 string, 1 index, 2 byte length, 3 offset, 4 units, 5 scalar, 6 flags
    // or pointer, 7 word
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 2);
    w_loop(b, WT_VOID);
        w_local_get(b, 0); w_i32_load(b, 4); w_local_tee(b, 6);
        w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_const(b, -1); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_ge_u(b);
            w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
            w_local_get(b, 0); w_local_get(b, 1); w_i32_add(b); w_i32_load8_u(b, 8); w_return(b);
        w_end(b);
        // The first use counts the units and keeps the number in the header.
        w_local_get(b, 6); w_i32_const(b, STR_FLAG_UTF16_LEN); w_i32_and(b); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 0); w_local_set(b, 3);
            w_i32_const(b, 0); w_local_set(b, 4);
            w_local_get(b, 2); w_i32_const(b, TEXT_COUNTED_MIN); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_text_track(b, rt, 0);
                w_i32_const(b, rt.text_marks + TEXT_COUNTED); w_i32_load(b, 0); w_local_get(b, 0); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, rt.text_marks + TEXT_COUNTED); w_i32_load(b, 4); w_local_set(b, 3);
                    w_i32_const(b, rt.text_marks + TEXT_COUNTED); w_i32_load(b, 8); w_local_set(b, 4);
                w_end(b);
                w_text_units_to(b, 0, 3, 2, 4, 7);
                w_i32_const(b, rt.text_marks + TEXT_COUNTED); w_local_get(b, 0); w_i32_store(b, 0);
                w_i32_const(b, rt.text_marks + TEXT_COUNTED); w_local_get(b, 2); w_i32_store(b, 4);
                w_i32_const(b, rt.text_marks + TEXT_COUNTED); w_local_get(b, 4); w_i32_store(b, 8);
            w_else(b); w_text_units_to(b, 0, 3, 2, 4, 7); w_end(b);
            w_local_get(b, 4); w_i32_const(b, 536870912); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0);
                w_local_get(b, 6); w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_and(b);
                w_local_get(b, 4); w_local_get(b, 2); w_i32_eq(b); w_i32_or(b);
                w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_or(b); w_i32_const(b, STR_FLAG_UTF16_LEN); w_i32_or(b);
                w_i32_store(b, 4);
                w_br(b, 2);
            w_end(b);
        w_else(b); w_local_get(b, 6); w_i32_const(b, 3); w_i32_shr_u(b); w_local_set(b, 4); w_end(b);
    w_end(b);
    // 4 is the length now.
    w_local_get(b, 1); w_i32_const(b, -1); w_i32_eq(b);
    w_if(b, WT_VOID); w_local_get(b, 4); w_return(b); w_end(b);
    w_local_get(b, 1); w_local_get(b, 4); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    w_local_get(b, 0); w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_text_seek); w_i32_add(b); w_local_tee(b, 6);
    w_i32_load8_u(b, 8); w_local_tee(b, 5); w_i32_const(b, 128); w_i32_lt_u(b);
    w_if(b, WT_VOID); w_local_get(b, 5); w_return(b); w_end(b);
    w_local_get(b, 5); w_i32_const(b, 240); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        for k in 3 {
            w_text_tail_byte(b, 6, k + 1);
            if k < 2 { w_i32_const(b, 6 * (2 - k)); w_i32_shl(b); }
        }
        w_i32_or(b); w_i32_or(b);
        w_local_get(b, 5); w_i32_const(b, 7); w_i32_and(b); w_i32_const(b, 18); w_i32_shl(b); w_i32_or(b); w_local_set(b, 5);
        w_local_get(b, 5); w_i32_const(b, 1023); w_i32_and(b); w_i32_const(b, 0xdc00); w_i32_or(b);
        w_local_get(b, 5); w_i32_const(b, 10); w_i32_shr_u(b); w_i32_const(b, 0xd7c0); w_i32_add(b);
        w_local_get(b, 1); w_global_get(b, rt.g_text_units); w_i32_ne(b); w_select(b); w_return(b);
    w_end(b);
    w_local_get(b, 5); w_i32_const(b, 224); w_i32_ge_u(b);
    w_if(b, WT_I32);
        w_local_get(b, 5); w_i32_const(b, 15); w_i32_and(b); w_i32_const(b, 12); w_i32_shl(b);
        w_text_tail_byte(b, 6, 1); w_i32_const(b, 6); w_i32_shl(b); w_i32_or(b);
        w_text_tail_byte(b, 6, 2); w_i32_or(b);
    w_else(b);
        w_local_get(b, 5); w_i32_const(b, 31); w_i32_and(b); w_i32_const(b, 6); w_i32_shl(b);
        w_text_tail_byte(b, 6, 1); w_i32_or(b);
    w_end(b);
    wm_set_func_body(wm, rt.fn_utf16_at, 5, 1, 0, b[..]);
}

fn w_text_tail_byte(b: u8[>..]&, at: i64, k: i64) {
    w_local_get(b, at); w_i32_load8_u(b, 8 + k); w_i32_const(b, 63); w_i32_and(b);
}

// Translate a UTF-16 position to a byte offset, or count units up to
// a known byte boundary. Pass -1 for the output coordinate. A split
// surrogate pair has no byte boundary: the result is -1 minus the offset of
// the pair.
fn emit_str_offset(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 string, 1 unit limit, 2 byte limit, 3 byte length, 4 position
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 3);
    w_local_get(b, 1); w_i32_const(b, -1); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_ge_u(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_i32_const(b, -1); w_call(b, rt.fn_utf16_at); w_return(b); w_end(b);
        w_local_get(b, 0); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
        w_local_get(b, 0); w_local_get(b, 2); w_call(b, rt.fn_text_units); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_local_get(b, 3); w_local_get(b, 1); w_local_get(b, 3); w_i32_lt_u(b); w_select(b); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_text_seek); w_local_tee(b, 4);
    w_i32_const(b, -1); w_local_get(b, 4); w_i32_sub(b);
    w_local_get(b, 4); w_local_get(b, 3); w_i32_ge_u(b);
    w_global_get(b, rt.g_text_units); w_local_get(b, 1); w_i32_eq(b); w_i32_or(b); w_select(b);
    wm_set_func_body(wm, rt.fn_str_offset, 2, 0, 0, b[..]);
}

// (text, offset, needle) -> do the bytes of the needle follow there? The
// caller has compared the lengths.
fn emit_text_at(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 3 bytes left
    w_local_get(b, 0); w_local_get(b, 1); w_i32_add(b); w_local_set(b, 0);
    w_local_get(b, 2); w_i32_load(b, 0); w_local_set(b, 3);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_lt_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_i64_load(b, 8); w_local_get(b, 2); w_i64_load(b, 8); w_i64_ne(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
        big_step(b, 0, 8); big_step(b, 2, 8); big_step(b, 3, -8); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 3); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, 1); w_return(b); w_end(b);
    // Shift the last bytes to the top, from words that end with them.
    w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i64_load(b, 0);
    w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i64_load(b, 0); w_i64_xor(b);
    w_i32_const(b, 8); w_local_get(b, 3); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_i64_shr_u(b); w_i64_eqz(b);
    wm_set_func_body(wm, rt.fn_text_at, 1, 0, 0, b[..]);
}
