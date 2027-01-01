// Reads of a growing text that only look at it.
//
// `text += piece` adds in place while no one else holds the text. Any read
// may hand it on, which ends that, so the next addition copies everything.
// `text.length`, `text[i]` and the methods below leave nothing behind, and a
// loop that looks at its own text at each step stays linear.
import std;
import model;
import resolve;
import ir;
import opt;

const TEXT_READ_KEEPS: i64 = 1;       // nothing else can hold the text
const TEXT_READ_IF_CLEAN: i64 = 2;    // unless a program changed the builtins

fn text_method(name: const u8[:]) -> bool {
    return name == "charCodeAt" || name == "charAt" || name == "codePointAt" || name == "at" || name == "indexOf" ||
           name == "lastIndexOf" || name == "includes" || name == "startsWith" || name == "endsWith";
}

// The read at offset `at` has the text on the stack. Follow it through the
// operands beside it to the operation that takes it.
fn text_read_kind(m: const Model&, ir: const IrModule&, f: IrFunc, at: i64) -> i64 {
    let text = ir.ops[f.ops_start + at].a;
    var held = true;       // the text is on the stack
    var above = 0;         // values above it, or above the method
    var copy: i64 = -1;    // a temporary with the text
    var method = false;
    var clean = false;
    var i = at;
    while i + 1 < f.ops_len && i < at + 48 {
        i += 1;
        let op = ir.ops[f.ops_start + i];
        let c = op.code;
        if c == IR_NOP { continue; }
        let free = if held { above } else if method { above } else { 0 };
        if c == IR_NUM || c == IR_STR { above += 1; continue; }
        if c == IR_LOCAL_GET {
            if op.a == copy {
                if held || method && above != 0 { return 0; }
                if method { above = 1; } else { held = true; above = 0; }
            } else { above += 1; }
            continue;
        }
        if !held && !method {
            if c == IR_IF_CLEAN && copy >= 0 && !clean { clean = true; continue; }
            return 0;
        }
        if (c == IR_LOCAL_SET || c == IR_LOCAL_TEE) && op.b == 0 && op.a != text {
            if held && above == 0 {
                if copy >= 0 { return 0; }
                copy = op.a;
                if c == IR_LOCAL_SET { held = false; }
                continue;
            }
            if op.a == copy || free < 1 || method && above < 2 { return 0; }
            if c == IR_LOCAL_SET { above -= 1; }
            continue;
        }
        if c == IR_PROP_GET && held && above == 0 {
            if op.a < 0 { return 0; }
            let name = model_atom_bytes(m, op.a);
            if name == "length" { return if copy < 0 { TEXT_READ_KEEPS } else { 0 }; }
            if copy < 0 || clean || !text_method(name) { return 0; }
            method = true; held = false;
            continue;
        }
        // The receiver of a call is not an operand of its arguments.
        let room = above - (if method { 1 } else { 0 });
        if c == IR_PROP_GET || c == IR_TO_NUM || c == IR_POS || c == IR_NEG || c == IR_INC_VAL || c == IR_DEC_VAL {
            if room < 1 { return 0; }
            continue;
        }
        if c == IR_ADD && op.a == 0 && op.b == 0 || c == IR_SUB || c == IR_MUL || c == IR_DIV || c == IR_MOD || c >= IR_SHL && c <= IR_BXOR {
            if room < 2 { return 0; }
            above -= 1;
            continue;
        }
        if held && copy < 0 {
            if c == IR_ELEM_GET { return if above == 1 { TEXT_READ_KEEPS } else { 0 }; }
            if c >= IR_SEQ && c <= IR_GE { return if above <= 1 { TEXT_READ_KEEPS } else { 0 }; }
            if c == IR_TO_BOOL || c == IR_NOT { return if above == 0 { TEXT_READ_KEEPS } else { 0 }; }
        }
        var end = -1;
        if c == IR_CALL && method && op.c == 0 && above == op.a + 1 { end = i; }
        else if c == IR_INTRINSIC && held && (op.a == INTR_STR_CHAR_CODE_AT && above == 1 ||
                (op.a == INTR_STR_INDEX_OF_BYTE || op.a == INTR_STR_ENDS_WITH_BYTE) && opt_expr_depth(op, above + 1) == 1) { end = i; }
        if end < 0 { return 0; }
        if clean {
            var depth = 1;
            while depth > 0 && end + 1 < f.ops_len {
                end += 1;
                let k = ir.ops[f.ops_start + end].code;
                if k == IR_END { depth -= 1; }
                else if k == IR_BLOCK || k == IR_LOOP || k == IR_IF || k == IR_IF_VAL || k == IR_IF_CLEAN { depth += 1; }
            }
        }
        if copy >= 0 {
            for k in f.ops_len {
                if (k < at || k > end) && opt_names_local(ir.ops[f.ops_start + k], copy) { return 0; }
            }
        }
        return TEXT_READ_IF_CLEAN;
    }
    return 0;
}
