// IR constant folding, peephole optimizations, string interning, and runtime reachability analysis.
import std;
import binary;
import model;
import ir;
import ast;

fn opt_is_neg_zero(v: f64) -> bool {
    return binary::bits_of_f64(v) == 0x8000000000000000;
}

fn opt_is_nan(v: f64) -> bool {
    return v != v;
}

fn opt_try_fold_bin_num(op: i64, a: f64, b: f64) -> IrOp, bool {
    if op == IR_ADD { return IrOp { code: IR_NUM, num: a + b }, true; }
    if op == IR_SUB { return IrOp { code: IR_NUM, num: a - b }, true; }
    if op == IR_MUL { return IrOp { code: IR_NUM, num: a * b }, true; }
    if op == IR_DIV { return IrOp { code: IR_NUM, num: a / b }, true; }
    if op == IR_EXP {
        if b == 0.0 { return IrOp { code: IR_NUM, num: 1.0 }, true; }
        if b > 0.0 && b <= 64.0 && (b as! i64) as f64 == b {
            var res: f64 = 1.0;
            var base: f64 = a;
            var e: i64 = b as! i64;
            while e > 0 {
                if (e & 1) != 0 { res = res * base; }
                base = base * base;
                e = e >> 1;
            }
            return IrOp { code: IR_NUM, num: res }, true;
        }
        return IrOp {}, false;
    }
    if op == IR_LT { return IrOp { code: IR_BOOL, a: if a < b { 1 } else { 0 } }, true; }
    if op == IR_LE { return IrOp { code: IR_BOOL, a: if a <= b { 1 } else { 0 } }, true; }
    if op == IR_GT { return IrOp { code: IR_BOOL, a: if a > b { 1 } else { 0 } }, true; }
    if op == IR_GE { return IrOp { code: IR_BOOL, a: if a >= b { 1 } else { 0 } }, true; }
    if op == IR_SEQ || op == IR_EQ { return IrOp { code: IR_BOOL, a: if a == b { 1 } else { 0 } }, true; }
    if op == IR_SNE || op == IR_NE { return IrOp { code: IR_BOOL, a: if a != b { 1 } else { 0 } }, true; }
    return IrOp {}, false;
}

fn opt_is_pure_const(code: i64) -> bool {
    return code == IR_UNDEF || code == IR_NULL || code == IR_BOOL || code == IR_NUM || code == IR_STR;
}

fn opt_fold_func(m: Model&, ir: IrModule&, fid: i64, out_ops: IrOp[>..]&) {
    let f = ir.funcs[fid];
    let start = out_ops.len;
    var i: i64 = 0;
    while i < f.ops_len {
        let op = ir.ops[f.ops_start + i];
        i += 1;

        // Constant binary folding when top 2 emitted ops are constants.
        let n = out_ops.len - start;
        if n >= 2 {
            let prev1 = out_ops[out_ops.len - 1];
            let prev2 = out_ops[out_ops.len - 2];
            if prev2.code == IR_NUM && prev1.code == IR_NUM {
                let folded, ok = opt_try_fold_bin_num(op.code, prev2.num, prev1.num);
                if ok {
                    out_ops.pop();
                    out_ops[out_ops.len - 1] = folded;
                    continue;
                }
            }
            if prev2.code == IR_STR && prev1.code == IR_STR && op.code == IR_ADD {
                var cat: u8[>..] = [];
                cat.append(model_atom_bytes(m, prev2.a));
                cat.append(model_atom_bytes(m, prev1.a));
                let atom = model_intern(m, cat[..]);
                out_ops.pop();
                out_ops[out_ops.len - 1] = IrOp { code: IR_STR, a: atom };
                continue;
            }
        }
        if n >= 1 {
            let prev1 = out_ops[out_ops.len - 1];
            if prev1.code == IR_NUM && op.code == IR_NEG {
                out_ops[out_ops.len - 1] = IrOp { code: IR_NUM, num: -prev1.num };
                continue;
            }
            if prev1.code == IR_NUM && op.code == IR_POS {
                continue;
            }
            if prev1.code == IR_BOOL && op.code == IR_NOT {
                out_ops[out_ops.len - 1] = IrOp { code: IR_BOOL, a: if prev1.a != 0 { 0 } else { 1 } };
                continue;
            }
            if opt_is_pure_const(prev1.code) && op.code == IR_POP {
                out_ops.pop();
                continue;
            }
            // Fold `print("literal")` or `print(small_int)` into direct WASI literal write!
            if op.code == IR_PRINT_ARGS && op.a == 1 {
                if prev1.code == IR_STR {
                    out_ops[out_ops.len - 1] = IrOp { code: IR_PRINT_STR_LIT, a: prev1.a };
                    out_ops.push(IrOp { code: IR_UNDEF });
                    continue;
                }
                if prev1.code == IR_BOOL {
                    let atom = model_intern(m, if prev1.a != 0 { "true" } else { "false" });
                    out_ops[out_ops.len - 1] = IrOp { code: IR_PRINT_STR_LIT, a: atom };
                    out_ops.push(IrOp { code: IR_UNDEF });
                    continue;
                }
                if prev1.code == IR_NULL {
                    let atom = model_intern(m, "null");
                    out_ops[out_ops.len - 1] = IrOp { code: IR_PRINT_STR_LIT, a: atom };
                    out_ops.push(IrOp { code: IR_UNDEF });
                    continue;
                }
                if prev1.code == IR_UNDEF {
                    let atom = model_intern(m, "undefined");
                    out_ops[out_ops.len - 1] = IrOp { code: IR_PRINT_STR_LIT, a: atom };
                    out_ops.push(IrOp { code: IR_UNDEF });
                    continue;
                }
                if prev1.code == IR_NUM && !opt_is_nan(prev1.num) && !opt_is_neg_zero(prev1.num) && prev1.num >= -9007199254740991.0 && prev1.num <= 9007199254740991.0 && ((prev1.num as! i64) as f64) == prev1.num {
                    var nbuf: u8[>..] = [];
                    let iv: i64 = prev1.num as! i64;
                    format(nbuf, iv);
                    let atom = model_intern(m, nbuf[..]);
                    out_ops[out_ops.len - 1] = IrOp { code: IR_PRINT_STR_LIT, a: atom };
                    out_ops.push(IrOp { code: IR_UNDEF });
                    continue;
                }
            }
        }
        out_ops.push(op);
    }
    ir.funcs[fid].ops_start = start;
    ir.funcs[fid].ops_len = out_ops.len - start;
}

fn opt_record_op_needs(m: const Model&, ir: IrModule&, op: IrOp) {
    let c = op.code;
    // The closed module has no host callbacks. Programs without property
    // reads cannot inspect a live function. Include dynamic keys, with
    // resolution, reflection via method reads and global prototype writes.
    if c == IR_PROP_GET || c == IR_ELEM_GET || c == IR_GET_RECEIVER || c == IR_WITH_OBJECT ||
       (c == IR_GLOBAL_SET && op.a == ATOM_PROTO) {
        ir.needs |= NEED_ACTIVE_CALLS;
    }
    if c == IR_EVAL_REGISTER { ir.needs |= NEED_EVAL_CALLBACKS | NEED_EXN | NEED_HEAP | NEED_STR; }
    if c == IR_SCRIPT_LEXICAL { ir.needs |= NEED_SCRIPT_SCOPE; }
    if c == IR_ADD && op.a > 0 { ir.needs |= NEED_LOCAL_APPEND; }
    if c == IR_AGENT_START || c == IR_AGENT_YIELD { ir.needs |= NEED_AGENTS; }
    if c == IR_DEF_PROP && op.a >= PRIVATE_KEY { ir.needs |= NEED_PRIVATE_DEF; }
    if c == IR_DECORATE { ir.needs |= NEED_DECORATORS; }
    if c == IR_STR || c == IR_PRINT_STR_LIT {
        let _ = ir_intern_str_atom(ir, m, op.a);
    } else if c == IR_BIGINT {
        let _ = ir_intern_str_atom(ir, m, op.a);
        ir.needs |= NEED_BIGINT | NEED_HEAP | NEED_STR | NEED_EXN;
    } else if c == IR_SOURCE_REGEX {
        ir.needs |= NEED_REGEX | NEED_OBJ | NEED_STR | NEED_HEAP | NEED_REALM;
    } else if c == IR_REGEX {
        let _ = ir_intern_str_atom(ir, m, op.a);
        let _ = ir_intern_str_atom(ir, m, op.b);
        ir.needs |= NEED_REGEX | NEED_OBJ | NEED_STR | NEED_HEAP | NEED_REALM;
    } else if c == IR_SCRIPT_LEXICAL || c == IR_EVAL_DECLARE || c == IR_GLOBAL_HAS || c == IR_GLOBAL_GET || c == IR_GLOBAL_SET || c == IR_GLOBAL_DECL || c == IR_GLOBAL_TYPEOF || c == IR_GLOBAL_DEL {
        let _ = ir_intern_str_atom(ir, m, op.a);
        ir.needs |= NEED_REALM | NEED_OBJ | NEED_STR | NEED_HEAP | NEED_EXN;
    } else if c == IR_PROP_GET || c == IR_PROP_SET || c == IR_PROP_DEL || c == IR_DEF_PROP {
        let _ = ir_intern_str_atom(ir, m, op.a);
        ir.needs |= NEED_OBJ | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN;
    } else if c == IR_THROW_ERR {
        let _ = ir_intern_str_atom(ir, m, op.a);
        ir.needs |= NEED_EXN | NEED_OBJ | NEED_STR | NEED_HEAP | NEED_REALM;
    }

    if c == IR_PRINT_STR_LIT {
        ir.needs |= NEED_WASI_WRITE;
    } else if c == IR_PRINT_ARGS {
        ir.needs |= NEED_WASI_WRITE | NEED_STR | NEED_HEAP;
    } else if c == IR_STR || c == IR_TO_STR || c == IR_TYPEOF {
        ir.needs |= NEED_STR | NEED_HEAP;
    } else if c == IR_CELL_NEW || c == IR_CELL_GET || c == IR_CELL_SET {
        ir.needs |= NEED_HEAP;
    } else if c == IR_NEW_OBJ || c == IR_ELEM_GET || c == IR_ELEM_SET || c == IR_ELEM_DEL || c == IR_DEF_ELEM || c == IR_DEF_ACCESSOR || c == IR_OBJ_SPREAD || c == IR_SET_PROTO || c == IR_GET_PROTO || c == IR_ENUM_BEGIN || c == IR_ENUM_NEXT || c == IR_PROPERTY_KEY || c == IR_OBJ_REST || c == IR_IN || c == IR_INSTANCEOF {
        ir.needs |= NEED_OBJ | NEED_ARR | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN;
    } else if c == IR_TEMPLATE || c == IR_NEW_ARR || c == IR_LITERAL_ARRAY || c == IR_ARR_PUSH || c == IR_ARR_HOLE || c == IR_ARR_SPREAD || c == IR_ITER_TO_ARR || c == IR_GET_ITERATOR || c == IR_REQUIRE_OBJECT || c == IR_ARR_SLICE || c == IR_REST_ARR || c == IR_ARGUMENTS_OBJ {
        ir.needs |= NEED_ARR | NEED_OBJ | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN;
    } else if c >= IR_MODULE_REGISTER && c <= IR_DYNAMIC_IMPORT {
        ir.needs |= NEED_FUNC | NEED_OBJ | NEED_ARR | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN;
    } else if c == IR_SET_RECEIVER || c == IR_RESOURCE_BEGIN || c == IR_RESOURCE_ADD || c == IR_RESOURCE_END || c == IR_SOURCE_LIST || c == IR_CLOSURE || c == IR_ITER_STEP || c == IR_CALL || c == IR_CALL_SPREAD || c == IR_NEW || c == IR_NEW_SPREAD || c == IR_CLASS_INIT || c == IR_SUPER_CALL || c == IR_SUPER_CALL_SPREAD {
        ir.needs |= NEED_FUNC | NEED_OBJ | NEED_ARR | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN;
    } else if c == IR_TRY_BEGIN || c == IR_THROW || c == IR_CHECK_TDZ {
        ir.needs |= NEED_EXN | NEED_WASI_WRITE | NEED_WASI_EXIT | NEED_STR | NEED_HEAP;
    } else if c == IR_ADD || c == IR_SUB || c == IR_MUL || c == IR_DIV || c == IR_MOD || c == IR_EXP || c == IR_SHL || c == IR_SAR || c == IR_SHR || c == IR_BAND || c == IR_BOR || c == IR_BXOR || c == IR_EQ || c == IR_NE || c == IR_SEQ || c == IR_SNE || c == IR_LT || c == IR_LE || c == IR_GT || c == IR_GE || c == IR_NEG || c == IR_POS || c == IR_BITNOT || c == IR_TO_NUM || c == IR_INC_VAL || c == IR_DEC_VAL {
        ir.needs |= NEED_STR | NEED_HEAP;
    } else if c == IR_AWAIT || c == IR_PROMISE_RESOLVE || c == IR_PROMISE_REJECT {
        ir.needs |= NEED_REALM | NEED_OBJ | NEED_FUNC | NEED_ARR | NEED_STR | NEED_HEAP | NEED_EXN;
    }
}

// Follow return values backwards through both arms of conditionals,
// including short-circuit and nullish operators. Other instructions
// consume the value and break the tail position. The emitter also
// checks for active exception handlers and resumable functions.
fn opt_mark_tail_calls(ir: IrModule&, fid: i64) {
    let f = ir.funcs[fid];
    if fid == 0 || !f.is_strict { return; }
    var joins: bool[>..] = [];
    var tail = false;
    var i = f.ops_start + f.ops_len;
    while i > f.ops_start {
        i -= 1;
        let c = ir.ops[i].code;
        if c == IR_END {
            joins.push(tail);
        } else if c == IR_ELSE {
            tail = joins[joins.len - 1];
        } else if c != IR_NOP {
            if c == IR_IF || c == IR_IF_VAL || c == IR_BLOCK || c == IR_LOOP { joins.pop(); }
            if tail && (c == IR_CALL || c == IR_CALL_SPREAD) { ir.ops[i].c = 1; }
            tail = c == IR_RETURN;
        }
    }
}

// Calendar and time-zone services are rooted at Date, Temporal and Intl.
// Look through every function, including linked modules and prepared source.
// Unknown global reads may invoke an inherited accessor on the global object.
// Keep the full realm if it can escape, including through sloppy receivers.
fn opt_needs_intl_globals(m: const Model&, ir: const IrModule&, embedded: bool) -> bool {
    if embedded && !ir.is_module { return true; }
    var declared: bool[>..] = [];
    for op in ir.ops {
        let c = op.code;
        if c == IR_THIS || c == IR_REALM_GLOBAL || c == IR_WITH_OBJECT || c == IR_SOURCE_ENTER ||
           c == IR_EVAL_REGISTER || c == IR_ENV_THIS || c == IR_AGENT_START { return true; }
        if (c >= IR_GLOBAL_GET && c <= IR_GLOBAL_DEL) || c == IR_GLOBAL_HAS {
            let name = model_atom_bytes(m, op.a);
            if name == "Intl" || name == "Temporal" || name == "Date" || name == "globalThis" ||
               name == "Reflect" || name == "$262" || name == "ShadowRealm" || name == "__proto__" { return true; }
            if c == IR_GLOBAL_DECL {
                if declared.len == 0 { declared.resize(m.atoms.len, false); }
                declared[op.a] = true;
            } else if op.a >= declared.len || !declared[op.a] {
                if c != IR_GLOBAL_GET && c != IR_GLOBAL_TYPEOF { return true; }
                if name != "Array" && name != "BigInt" && name != "Boolean" && name != "JSON" &&
                   name != "Map" && name != "Math" && name != "Number" && name != "Object" &&
                   name != "RegExp" && name != "Set" && name != "String" && name != "Symbol" &&
                   name != "encodeURI" && name != "encodeURIComponent" && name != "decodeURI" &&
                   name != "decodeURIComponent" && name != "parseInt" && name != "parseFloat" &&
                   name != "undefined" && name != "NaN" && name != "Infinity" { return true; }
            }
        }
    }
    return false;
}

// Only prune families rooted exclusively at global bindings. A var
// declaration can leave a pre-existing global intact. Resource management
// also reaches the stack dispatcher directly, without reading a global.
fn opt_global_services(m: const Model&, ir: const IrModule&) -> i64 {
    let all = NEED_EXTENDED_GLOBALS | NEED_COLLECTIONS | NEED_MATH;
    if (ir.needs & NEED_INTL_GLOBALS) != 0 { return all; }
    var needs: i64 = 0;
    for op in ir.ops {
        let c = op.code;
        if c == IR_RESOURCE_BEGIN || c == IR_SHADOW_VALUE { needs |= NEED_EXTENDED_GLOBALS; }
        if (c >= IR_GLOBAL_GET && c <= IR_GLOBAL_DEL) || c == IR_GLOBAL_HAS {
            let name = model_atom_bytes(m, op.a);
            if name == "Map" || name == "Set" || name == "WeakMap" || name == "WeakSet" {
                needs |= NEED_COLLECTIONS;
            }
            if name == "RegExp" { needs |= NEED_REGEX; }
            if name == "Math" { needs |= NEED_MATH; }
            if name == "Atomics" || name == "ArrayBuffer" || name == "SharedArrayBuffer" ||
               name == "DataView" || name == "WeakRef" || name == "FinalizationRegistry" ||
               name == "Proxy" || name == "DisposableStack" || name == "AsyncDisposableStack" ||
               (name.len > 5 && name[name.len - 5 ..] == "Array") { needs |= NEED_EXTENDED_GLOBALS; }
        }
    }
    return needs;
}

// ToPropertyKey of an index, including a BigInt, cannot name a method.
// Check every write to a candidate local, including catch bindings. Initial
// undefined and the TDZ sentinel cannot supply a method name either.
fn opt_index_result(c: i64) -> bool {
    return c == IR_NUM || c == IR_BIGINT || c == IR_MOD || c == IR_INC_VAL || c == IR_DEC_VAL ||
           c == IR_TO_NUM || c == IR_TDZ_VAL || c == IR_UNDEF;
}

fn opt_index_key(ir: const IrModule&, f: IrFunc, pos: i64, unknown: bool[>..]&) -> bool {
    var i = pos;
    if i > f.ops_start && ir.ops[i - 1].code == IR_CHECK_TDZ { i -= 1; }
    if i == f.ops_start { return false; }
    let producer = ir.ops[i - 1];
    if opt_index_result(producer.code) { return true; }
    if producer.code != IR_LOCAL_GET { return false; }
    if unknown.len == 0 {
        unknown.resize(f.local_count, false);
        var numeric = false;
        for j in f.ops_len {
            let op = ir.ops[f.ops_start + j];
            if op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE {
                if !numeric { unknown[op.a] = true; }
            } else if op.code == IR_TRY_BEGIN {
                unknown[op.a] = true;
            }
            if op.code != IR_LOCAL_TEE { numeric = opt_index_result(op.code); }
        }
    }
    return !unknown[producer.a];
}

// Include services reachable through prototypes, even for programs which
// never name the corresponding global constructor. The global analysis has
// already ruled out Reflect, global receivers and dynamically entered realms.
fn opt_method_needs(m: const Model&, ir: const IrModule&) -> i64 {
    let all = NEED_LOCALE_METHODS | NEED_REGEX | NEED_UNICODE | NEED_NORMALIZE | NEED_PROMISES;
    var needs: i64 = 0;
    var record_read = false;
    var mutable = false;
    for f in ir.funcs {
        var unknown: bool[>..] = [];
        for i in f.ops_len {
            let op = ir.ops[f.ops_start + i];
            let c = op.code;
            if c == IR_ELEM_GET && !opt_index_key(ir, f, f.ops_start + i, unknown) {
                if op.a != 1 { return all; }
                record_read = true;
            }
            // An unmodified plain record can inherit Object methods, but
            // none of the specialized primitive services. Reject writes and
            // indirect ways to replace Object.hasOwn or install a prototype.
            if c == IR_PROP_SET || c == IR_ELEM_SET || c == IR_SET_RECEIVER ||
               c == IR_PROP_DEL || c == IR_ELEM_DEL || c == IR_GET_PROTO ||
               (c == IR_GLOBAL_DECL && model_atom_bytes(m, op.a) == "Object") { mutable = true; }
            // Array.fromAsync creates promises even without a global
            // Promise read. The three Array factories share one dispatcher.
            if c == IR_AWAIT || c == IR_PROMISE_RESOLVE || c == IR_PROMISE_REJECT ||
               c == IR_DYNAMIC_IMPORT || c == IR_AGENT_START || c == IR_RESOURCE_BEGIN ||
               (c == IR_GET_ITERATOR && op.a != 0) { needs |= NEED_PROMISES; }
            if c == IR_GET_RECEIVER || c == IR_DEF_ACCESSOR || c == IR_SET_PROTO { return all; }
            if (c >= IR_GLOBAL_GET && c <= IR_GLOBAL_DEL) || c == IR_GLOBAL_HAS {
                if model_atom_bytes(m, op.a) == "Promise" { needs |= NEED_PROMISES; }
            }
            if (c == IR_GLOBAL_GET || c == IR_GLOBAL_DECL) && model_atom_bytes(m, op.a) == "RegExp" {
                needs |= NEED_REGEX;
            }
            if c == IR_PROP_GET && op.a < PRIVATE_KEY {
                let key = model_atom_bytes(m, op.a);
                if key == "fromAsync" || key == "from" || key == "of" ||
                   key == "defineProperty" || key == "defineProperties" { needs |= NEED_PROMISES; }
                if key == "assign" || key == "setPrototypeOf" || key == "getPrototypeOf" ||
                   key == "defineProperty" || key == "defineProperties" || key == "__defineGetter__" ||
                   key == "__defineSetter__" || key == "__lookupSetter__" { mutable = true; }
                if key == "getOwnPropertyDescriptor" || key == "getOwnPropertyDescriptors" ||
                   key == "prototype" || key == "__proto__" { return all; }
                if key == "toLocaleString" || key == "localeCompare" || key == "toLocaleLowerCase" ||
                   key == "toLocaleUpperCase" { needs |= NEED_LOCALE_METHODS; }
                if key == "toLowerCase" || key == "toUpperCase" { needs |= NEED_UNICODE; }
                if key == "normalize" { needs |= NEED_UNICODE | NEED_NORMALIZE; }
                if key == "match" || key == "matchAll" || key == "search" { needs |= NEED_REGEX; }
            }
        }
    }
    if record_read && mutable { return all; }
    return needs;
}

// Lowering stores each method receiver in a fresh temporary. Recognize
// literal pairs only. Keep the original calls for the guarded slow path.
fn opt_split_join(m: const Model&, ir: const IrModule&, pos: i64) -> bool {
    for k in 2 {
        let p = pos + 5*k;
        let prop = ir.ops[p+1];
        let arg = ir.ops[p+3];
        let call = ir.ops[p+4];
        if ir.ops[p].code != IR_LOCAL_TEE || prop.code != IR_PROP_GET || prop.c != 0 ||
           prop.a >= PRIVATE_KEY || ir.ops[p+2].code != IR_LOCAL_GET ||
           ir.ops[p+2].a != ir.ops[p].a || arg.code != IR_STR || arg.a >= PRIVATE_KEY ||
           call.code != IR_CALL || call.a != 1 || call.b != 0 { return false; }
        let name = model_atom_bytes(m, prop.a);
        let bytes = model_atom_bytes(m, arg.a);
        if k == 0 {
            if name != "split" || bytes.len != 1 || bytes[0] >= 128 { return false; }
        } else {
            // Nonempty ASCII boundaries cannot join two lone surrogates.
            if name != "join" || bytes.len == 0 || bytes[0] >= 128 || bytes[bytes.len-1] >= 128 { return false; }
        }
    }
    return true;
}

// Single-byte search strings have no overlapping matches. Reject
// substitution templates and boundaries that can combine surrogates.
fn opt_replace_all(m: const Model&, ir: const IrModule&, pos: i64) -> bool {
    let prop = ir.ops[pos+1];
    let search = ir.ops[pos+3];
    let subst = ir.ops[pos+4];
    let call = ir.ops[pos+5];
    if ir.ops[pos].code != IR_LOCAL_TEE || prop.code != IR_PROP_GET || prop.c != 0 ||
       prop.a >= PRIVATE_KEY || ir.ops[pos+2].code != IR_LOCAL_GET ||
       ir.ops[pos+2].a != ir.ops[pos].a || search.code != IR_STR || search.a >= PRIVATE_KEY ||
       subst.code != IR_STR || subst.a >= PRIVATE_KEY || call.code != IR_CALL ||
       call.a != 2 || call.b != 0 || model_atom_bytes(m, prop.a) != "replaceAll" { return false; }
    let key = model_atom_bytes(m, search.a);
    let text = model_atom_bytes(m, subst.a);
    if key.len != 1 || key[0] >= 128 || text.len == 0 || text[0] >= 128 || text[text.len-1] >= 128 { return false; }
    for ch in text { if ch == '$' { return false; } }
    return true;
}

// A replacement emitted by an earlier pair is itself input to all later
// pairs. Compose from right to left, including repeated separators. Stop
// at a budget boundary so expanding chains cannot blow up compiler memory.
// Each group still has a complete ordinary call sequence for the slow path.
fn opt_replacements(m: Model&, ir: IrModule&, start: i64, end: i64, replace_all: bool) {
    let stride: i64 = if replace_all { 6 } else { 10 };
    let subst: i64 = if replace_all { 4 } else { 8 };
    var limit = end;
    while limit > start {
        var table: i64[>..] = [];
        table.resize(128, 0);
        var bytes: u8[>..] = [];
        var pos = limit;
        var budget: i64 = 4096;
        while pos > start && limit - pos < 16 * stride {
            let at = pos - stride;
            let key = model_atom_bytes(m, ir.ops[at + 3].a)[0] as! i64;
            let atom = ir.ops[at + subst].a;
            var mapped = atom;
            if pos < limit {
                bytes.clear();
                let text = model_atom_bytes(m, atom);
                if text.len > budget { break; }
                var full = false;
                for i in text.len {
                    let c = text[i] as! i64;
                    if c < 128 && table[c] != 0 {
                        let part = model_atom_bytes(m, table[c] - 1);
                        if part.len > budget - bytes.len { full = true; break; }
                        bytes.append(part);
                    } else { bytes.push(text[i]); }
                    if bytes.len > budget { full = true; break; }
                }
                if full { break; }
                mapped = model_intern(m, bytes[..]);
                budget -= bytes.len;
            }
            table[key] = mapped + 1;
            pos = at;
        }
        ir.ops[pos].b = limit - pos;
        ir.ops[pos].c = ir.replacements.len;
        for key in 128 {
            if table[key] > 0 {
                ir.replacements.push(IrReplacement { replace_all: replace_all, byte: key, atom: table[key] - 1 });
            }
        }
        ir.replacements.push(IrReplacement { byte: -1 });
        limit = pos;
    }
    ir.needs |= if replace_all { NEED_REPLACE_ALL } else { NEED_SPLIT_JOIN };
}

// Empty Function constructors occupy the last four function IDs. Only
// source async/generator functions can expose the other three constructors
// in a closed synchronous realm. Keep the ordinary Function() body.
fn opt_async_services(m: const Model&, ir: IrModule&, host: bool) {
    if host || ir.unit_count > 0 || m.hosts.len != 0 ||
       (ir.needs & (NEED_INTL_GLOBALS | NEED_EXTENDED_GLOBALS | NEED_PROMISES)) != 0 {
        ir.needs |= NEED_PROMISES;
        return;
    }
    var end = ir.funcs.len;
    if ir.empty_constructors >= 0 && ir.empty_constructors + 4 == end {
        end = ir.empty_constructors + 1;
    }
    for i in end {
        if (ir.funcs[i].flags & (FN_ASYNC | FN_GEN)) != 0 {
            ir.needs |= NEED_PROMISES;
            return;
        }
    }
    if end < ir.funcs.len {
        // opt_fold_func has packed the op stream in function ID order.
        ir.ops.resize(ir.funcs[end].ops_start, IrOp {});
        ir.funcs.resize(end, IrFunc {});
    }
}

fn optimize_ir(m: Model&, ir: IrModule&, embedded: bool, test_host: bool) {
    // 1. Fold constants & peepholes into a fresh op stream.
    var new_ops: IrOp[>..] = [];
    for fid in ir.funcs.len {
        opt_fold_func(m, ir, fid, new_ops);
    }
    ir.ops.clear();
    for op in new_ops { ir.ops.push(op); }
    for fid in ir.funcs.len { opt_mark_tail_calls(ir, fid); }

    // 2. Compute exact runtime capability bitmask & intern static strings.
    ir.needs = 0;
    ir.str_atoms.clear();
    ir.atom_to_str_idx.clear();
    // Always reserve index 0 for empty string if any strings are used.
    let _ = ir_intern_str_atom(ir, m, ATOM_EMPTY);

    for f in ir.funcs {
        if f.name_atom >= 0 { let _ = ir_intern_str_atom(ir, m, f.name_atom); }
        var next = f.ops_start;
        for i in f.ops_len {
            let pos = f.ops_start + i;
            opt_record_op_needs(m, ir, ir.ops[pos]);
            if pos < next || ir.ops[pos].code != IR_LOCAL_TEE { continue; }
            next = pos;
            while next + 10 <= f.ops_start + f.ops_len && opt_split_join(m, ir, next) { next += 10; }
            if next > pos { opt_replacements(m, ir, pos, next, false); continue; }
            while next + 6 <= f.ops_start + f.ops_len && opt_replace_all(m, ir, next) { next += 6; }
            // Single calls already use byte search without a lookup table.
            if next - pos >= 12 { opt_replacements(m, ir, pos, next, true); }
        }
    }
    // Shared empty bodies are reachable only through a constructor.
    // They alone must not force a runtime into a print-only module.
    if ir.funcs.len > 1 && ir.empty_constructors != 1 {
        ir.needs |= NEED_FUNC | NEED_HEAP;
    }
    if opt_needs_intl_globals(m, ir, embedded) {
        ir.needs |= NEED_INTL_GLOBALS | NEED_LOCALE_METHODS | NEED_REGEX;
    } else {
        ir.needs |= opt_method_needs(m, ir);
    }
    // Transitive runtime dependencies.
    ir.needs |= opt_global_services(m, ir);
    opt_async_services(m, ir, embedded || test_host);
    if (ir.needs & NEED_LOCALE_METHODS) != 0 { ir.needs |= NEED_UNICODE | NEED_NORMALIZE; }
    if (ir.needs & NEED_REALM) != 0 {
        ir.needs |= NEED_OBJ | NEED_ARR | NEED_FUNC | NEED_STR | NEED_HEAP | NEED_EXN | NEED_WASI_WRITE | NEED_WASI_EXIT | NEED_WASI_CLOCK;
    }
    if (ir.needs & NEED_EXN) != 0 {
        ir.needs |= NEED_WASI_WRITE | NEED_WASI_EXIT | NEED_STR | NEED_HEAP;
    }
    if (ir.needs & NEED_FUNC) != 0 {
        ir.needs |= NEED_OBJ | NEED_ARR | NEED_HEAP;
    }
    if (ir.needs & NEED_ARR) != 0 {
        ir.needs |= NEED_OBJ | NEED_HEAP;
    }
    if (ir.needs & NEED_OBJ) != 0 {
        ir.needs |= NEED_STR | NEED_HEAP;
    }
}
