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
            // The adjacent literal is the sole key producer, including
            // after folding. A branch join would leave IR_END in between.
            // Keep the receiver and ordinary property lookup in place.
            if prev1.code == IR_STR && prev1.a < PRIVATE_KEY && op.code == IR_ELEM_GET {
                out_ops[out_ops.len - 1] = IrOp { code: IR_PROP_GET, a: prev1.a };
                continue;
            }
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
    if c == IR_MODULE_DATA && op.b == MODULE_UTF8 { ir.needs |= NEED_UTF8 | NEED_EXTENDED_GLOBALS; }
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
    } else if c == IR_NEW_OBJ || c == IR_RECORD_PAIR || c == IR_PROJECT_OBJ || c == IR_ELEM_GET || c == IR_ELEM_SET || c == IR_ELEM_DEL || c == IR_DEF_ELEM || c == IR_DEF_ACCESSOR || c == IR_OBJ_SPREAD || c == IR_SET_PROTO || c == IR_GET_PROTO || c == IR_ENUM_BEGIN || c == IR_ENUM_NEXT || c == IR_PROPERTY_KEY || c == IR_OBJ_REST || c == IR_IN || c == IR_INSTANCEOF {
        ir.needs |= NEED_OBJ | NEED_ARR | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN;
    } else if c == IR_TEMPLATE || c == IR_NEW_ARR || c == IR_LITERAL_ARRAY || c == IR_ARR_PUSH || c == IR_ARR_HOLE || c == IR_ARR_SPREAD || c == IR_ITER_TO_ARR || c == IR_GET_ITERATOR || c == IR_REQUIRE_OBJECT || c == IR_ARR_SLICE || c == IR_REST_ARR || c == IR_ARGUMENTS_OBJ {
        ir.needs |= NEED_ARR | NEED_OBJ | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN;
    } else if c >= IR_MODULE_REGISTER && c <= IR_DYNAMIC_IMPORT {
        ir.needs |= NEED_FUNC | NEED_OBJ | NEED_ARR | NEED_STR | NEED_HEAP | NEED_REALM | NEED_EXN;
    } else if c == IR_SET_RECEIVER || c == IR_RESOURCE_BEGIN || c == IR_RESOURCE_ADD || c == IR_RESOURCE_END || c == IR_SOURCE_LIST || c == IR_CLOSURE || c == IR_BORROW_ARROW || c == IR_CLOSURE_ENV || c == IR_CALL_DIRECT || c == IR_ARRAY_CALL || c == IR_ITER_STEP || c == IR_CALL || c == IR_PROJECT_CALL || c == IR_CALL_SPREAD || c == IR_NEW || c == IR_NEW_SPREAD || c == IR_CLASS_INIT || c == IR_SUPER_CALL || c == IR_SUPER_CALL_SPREAD {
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

// low_callee saves the receiver in a fresh temporary for a method call.
// Only the exact zero-argument call consumes Date without exposing it.
// Leave the global read, property lookup and call untouched.
fn opt_clock_call(m: const Model&, ir: const IrModule&, pos: i64) -> bool {
    if pos + 4 > ir.ops.len { return false; }
    let save = ir.ops[pos];
    let prop = ir.ops[pos + 1];
    let receiver = ir.ops[pos + 2];
    let call = ir.ops[pos + 3];
    return save.code == IR_LOCAL_TEE && prop.code == IR_PROP_GET && prop.c == 0 &&
           prop.a < PRIVATE_KEY && model_atom_bytes(m, prop.a) == "now" &&
           receiver.code == IR_LOCAL_GET && receiver.a == save.a &&
           call.code == IR_CALL && call.a == 0 && call.b == 0;
}

// Prove the constructor read is consumed by new, below its evaluated
// arguments. Calls, shuffles or joins that can consume it end the proof.
fn opt_direct_new(ir: const IrModule&, pos: i64) -> bool {
    var depth: i64 = 0;
    var p = pos + 1;
    while p < ir.ops.len && p - pos <= 64 {
        let op = ir.ops[p];
        if op.code == IR_NEW { return op.a == depth; }
        depth = opt_expr_depth(op, depth);
        if depth < 0 { return false; }
        p += 1;
    }
    return false;
}

// Calendar and time-zone services are rooted at Date, Temporal and Intl.
// Look through every function, including linked modules and prepared source.
// Unknown global reads may invoke an inherited accessor on the global object.
// Keep the full realm if it can escape, including through sloppy receivers.
fn opt_realm_needs(m: const Model&, ir: const IrModule&, embedded: bool) -> i64 {
    if embedded && !ir.is_module { return NEED_INTL_GLOBALS; }
    var declared: bool[>..] = [];
    var needs: i64 = 0;
    for i in ir.ops.len {
        let op = ir.ops[i];
        let c = op.code;
        if c == IR_THIS || c == IR_REALM_GLOBAL || c == IR_WITH_OBJECT || c == IR_SOURCE_ENTER ||
           c == IR_EVAL_REGISTER || c == IR_ENV_THIS || c == IR_AGENT_START { return NEED_INTL_GLOBALS; }
        if (c >= IR_GLOBAL_GET && c <= IR_GLOBAL_DEL) || c == IR_GLOBAL_HAS {
            let name = model_atom_bytes(m, op.a);
            // Limit pruning to direct reads. Computed keys, writes and
            // escapes still need every service reachable from the realm.
            if c == IR_GLOBAL_GET {
                if opt_direct_new(ir, i) {
                    let family = ir_ctor_needs(name);
                    if family >= 0 { needs |= family; continue; }
                }
                if name == "Date" && opt_clock_call(m, ir, i + 1) {
                    needs |= NEED_DATE_NOW;
                    continue;
                }
                if name == "globalThis" && i + 1 < ir.ops.len {
                    let prop = ir.ops[i + 1];
                    if prop.code == IR_PROP_GET && prop.c == 0 && prop.a < PRIVATE_KEY {
                        let key = model_atom_bytes(m, prop.a);
                        if key == "Math" { needs |= NEED_MATH; continue; }
                        if key == "Date" && opt_clock_call(m, ir, i + 2) {
                            needs |= NEED_DATE_NOW;
                            continue;
                        }
                    }
                }
            }
            if name == "Intl" || name == "Temporal" || name == "Date" || name == "globalThis" ||
               name == "Reflect" || name == "$262" || name == "ShadowRealm" || name == "__proto__" { return NEED_INTL_GLOBALS; }
            if c == IR_GLOBAL_DECL {
                if declared.len == 0 { declared.resize(m.atoms.len, false); }
                declared[op.a] = true;
            } else if op.a >= declared.len || !declared[op.a] {
                if c != IR_GLOBAL_GET && c != IR_GLOBAL_TYPEOF { return NEED_INTL_GLOBALS; }
                if name != "Array" && name != "BigInt" && name != "Boolean" && name != "JSON" &&
                   name != "Map" && name != "Math" && name != "Number" && name != "Object" &&
                   name != "RegExp" && name != "Set" && name != "String" && name != "Symbol" &&
                   name != "encodeURI" && name != "encodeURIComponent" && name != "decodeURI" &&
                   name != "decodeURIComponent" && name != "parseInt" && name != "parseFloat" &&
                   name != "undefined" && name != "NaN" && name != "Infinity" { return NEED_INTL_GLOBALS; }
            }
        }
    }
    return needs;
}

// Only prune families rooted exclusively at global bindings. A var
// declaration can leave a pre-existing global intact. Resource management
// also reaches the stack dispatcher directly, without reading a global.
fn opt_global_services(m: const Model&, ir: const IrModule&) -> i64 {
    let all = NEED_EXTENDED_GLOBALS | NEED_COLLECTIONS | NEED_MATH | NEED_JSON | NEED_ITERATOR_FACTORIES;
    if (ir.needs & NEED_INTL_GLOBALS) != 0 { return all; }
    var needs: i64 = 0;
    for op in ir.ops {
        let c = op.code;
        // JSON modules call the intrinsic parser without a global read.
        if c == IR_MODULE_DATA && op.b == MODULE_JSON { needs |= NEED_JSON; }
        if c == IR_RESOURCE_BEGIN || c == IR_SHADOW_VALUE { needs |= NEED_EXTENDED_GLOBALS; }
        if (c >= IR_GLOBAL_GET && c <= IR_GLOBAL_DEL) || c == IR_GLOBAL_HAS {
            let name = model_atom_bytes(m, op.a);
            if name == "Map" || name == "Set" || name == "WeakMap" || name == "WeakSet" {
                needs |= NEED_COLLECTIONS;
            }
            if name == "RegExp" { needs |= NEED_REGEX; }
            if name == "Math" { needs |= NEED_MATH; }
            if name == "JSON" { needs |= NEED_JSON; }
            if name == "Iterator" { needs |= NEED_ITERATOR_FACTORIES; }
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
    let all = NEED_LOCALE_METHODS | NEED_REGEX | NEED_UNICODE | NEED_NORMALIZE | NEED_PROMISES | NEED_ITERATOR_FACTORIES;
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
            if c == IR_GET_PROTO { needs |= NEED_ITERATOR_FACTORIES; }
            if (c >= IR_GLOBAL_GET && c <= IR_GLOBAL_DEL) || c == IR_GLOBAL_HAS {
                if model_atom_bytes(m, op.a) == "Promise" { needs |= NEED_PROMISES; }
            }
            if (c == IR_GLOBAL_GET || c == IR_GLOBAL_DECL) && model_atom_bytes(m, op.a) == "RegExp" {
                needs |= NEED_REGEX;
            }
            if c == IR_PROP_GET && op.a < PRIVATE_KEY {
                let key = model_atom_bytes(m, op.a);
                // %IteratorPrototype%.constructor exposes Iterator even without a
                // global read. Preserve indirect access to its getter as well.
                if op.a == ATOM_CONSTRUCTOR || key == "__lookupGetter__" ||
                   key == "getPrototypeOf" || key == "setPrototypeOf" ||
                   key == "defineProperty" || key == "defineProperties" { needs |= NEED_ITERATOR_FACTORIES; }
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
fn opt_split_literal(m: const Model&, ir: const IrModule&, pos: i64) -> bool {
    let prop = ir.ops[pos+1];
    let receiver = ir.ops[pos+2];
    let sep = ir.ops[pos+3];
    let call = ir.ops[pos+4];
    if prop.code != IR_PROP_GET || prop.c != 0 || prop.a >= PRIVATE_KEY ||
       receiver.code != IR_LOCAL_GET || receiver.a != ir.ops[pos].a ||
       sep.code != IR_STR || sep.a >= PRIVATE_KEY || call.code != IR_CALL || call.a != 1 || call.b != 0 { return false; }
    let bytes = model_atom_bytes(m, sep.a);
    return bytes.len == 1 && bytes[0] < 128 && model_atom_bytes(m, prop.a) == "split";
}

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

// A private local needs a single store dominating every read. An entry
// store can also dominate reads in later blocks. Implicit use or capture
// disqualifies a slot even if it has no explicit local.get.
struct PrivateSlot {
    initial: i64 = -1,
    defined: i64 = -1,
    needs_init: bool = false,
    store: i64 = -1,
    last: i64 = -1,
    shared: bool = false,
    crosses_block: bool = false,
    entry_store: bool = false,
}
struct LocalRead {
    pos: i64 = 0,
    prev: i64 = -1,
}

// An entry-block store dominates the whole function. For other stores
// we require a read in the very same block. Wasm's zero is not JS undefined.
fn opt_implicit_use(slot: PrivateSlot&, start: i64) {
    slot.shared = true;
    if slot.defined < start { slot.needs_init = true; }
}

fn opt_local_uses(ir: IrModule&, f: IrFunc, slots: PrivateSlot[>..]&, reads: LocalRead[>..]&) {
    slots.resize(f.local_count, PrivateSlot {});
    var start = f.ops_start;
    let end = start + f.ops_len;
    if f.this_cell >= 0 { opt_implicit_use(slots[f.this_cell], start); }
    if f.derived_this >= 0 { opt_implicit_use(slots[f.derived_this], start); }
    for i in f.ops_len {
        let pos = f.ops_start + i;
        let op = ir.ops[pos];
        let c = op.code;
        if c == IR_LOCAL_SET || c == IR_LOCAL_TEE {
            if slots[op.a].defined != end {
                slots[op.a].defined = if start == f.ops_start { end } else { pos };
            }
        }
        if c == IR_LOCAL_GET {
            if slots[op.a].defined < start { slots[op.a].needs_init = true; }
            if slots[op.a].store < start { slots[op.a].crosses_block = true; }
            if slots[op.a].store < 0 || op.b != 0 { slots[op.a].shared = true; }
            if !slots[op.a].shared {
                reads.push(LocalRead { pos: pos, prev: slots[op.a].last });
                slots[op.a].last = reads.len - 1;
            }
        } else if c == IR_LOCAL_SET {
            if slots[op.a].store >= 0 || op.b != 0 { slots[op.a].shared = true; }
            if i == 0 || (ir.ops[pos-1].code != IR_TDZ_VAL && ir.ops[pos-1].code != IR_UNDEF) {
                slots[op.a].store = pos;
                slots[op.a].entry_store = start == f.ops_start;
            } else {
                slots[op.a].initial = pos;
            }
        } else if c == IR_LOCAL_TEE || c == IR_CELL_GET || c == IR_CELL_SET ||
                  c == IR_ITER_STEP || c == IR_TRY_BEGIN || (c == IR_EVAL_UNMATCHED && op.a >= 0) {
            opt_implicit_use(slots[op.a], start);
        } else if c == IR_CLOSURE {
            if op.b > 0 { opt_implicit_use(slots[op.b-1], start); }
            if op.c < 0 { opt_implicit_use(slots[-op.c-1], start); }
            let target = ir.funcs[op.a];
            for j in target.upval_len {
                let uv = ir.upvals[target.upval_start+j];
                if uv.from_local && uv.parent_idx >= 0 { opt_implicit_use(slots[uv.parent_idx], start); }
            }
        } else if c == IR_SET_FIELD_KEY || c == IR_MAP_ARG {
            opt_implicit_use(slots[op.b], start);
        } else if c == IR_SOURCE_ENTER || c == IR_SOURCE_PROTO {
            opt_implicit_use(slots[op.b], start);
            if c == IR_SOURCE_PROTO || op.a == SOURCE_SHADOW { opt_implicit_use(slots[op.c], start); }
        } else if c == IR_SOURCE_MATCH && op.c > 0 {
            opt_implicit_use(slots[op.c-1], start);
        } else if (c == IR_PROPERTY_KEY || c == IR_ADD) && op.a > 0 {
            opt_implicit_use(slots[op.a-1], start);
        }
        if op.a >= PRIVATE_KEY && (op.a & 1) == 0 &&
           (c == IR_STR || c == IR_PROP_GET || c == IR_PROP_SET || c == IR_DEF_PROP) {
            opt_implicit_use(slots[(op.a & (PRIVATE_KEY-1)) >> 1], start);
        }
        if c >= IR_BLOCK && c <= IR_RETURN { start = pos + 1; }
    }
    ir.funcs[f.id].init_start = ir.init_slots.len;
    for i in slots.len {
        let slot = slots[i];
        if slot.needs_init { ir.init_slots.push(i); }
        // Every use follows the real store. The preceding undefined or
        // TDZ value cannot be observed, even by a nested function.
        if !slot.shared && !slot.crosses_block && slot.initial >= 0 && slot.store > slot.initial {
            ir.ops[slot.initial-1] = IrOp {};
            ir.ops[slot.initial] = IrOp {};
        }
    }
    ir.funcs[f.id].init_count = ir.init_slots.len - ir.funcs[f.id].init_start;
}

// Track only expressions that cannot reach beneath their operands. Unknown
// operations, control edges and shuffles terminate the proof. Bound the
// lookahead so deeply nested input takes linear compilation time.
fn opt_expr_depth(op: IrOp, depth: i64) -> i64 {
    let c = op.code;
    if (c >= IR_UNDEF && c <= IR_REGEX) || c == IR_LOCAL_GET || c == IR_UPVAL_GET ||
       c == IR_CELL_GET || c == IR_GLOBAL_GET || c == IR_THIS || c == IR_ARG_GET ||
       c == IR_CLOSURE || c == IR_CLOSURE_ENV || c == IR_NEW_OBJ || c == IR_NEW_ARR { return depth + 1; }
    if depth < 1 { return -1; }
    if c == IR_CHECK_TDZ || c == IR_PROP_GET || c == IR_LOCAL_TEE ||
       (c >= IR_NEG && c <= IR_DEC_VAL) { return depth; }
    if depth >= 2 && ((c >= IR_ADD && c <= IR_INSTANCEOF) || c == IR_ELEM_GET ||
       c == IR_ARR_PUSH || c == IR_DEF_PROP) { return depth - 1; }
    if (c == IR_CALL || c == IR_CALL_DIRECT || c == IR_ARRAY_CALL) && depth >= op.a + 2 {
        return depth - op.a - 1;
    }
    return -1;
}

fn opt_after_read(ir: const IrModule&, pos: i64, end: i64) -> i64 {
    if pos + 1 < end && ir.ops[pos+1].code == IR_CHECK_TDZ { return pos + 2; }
    return pos + 1;
}

// Closed standalone scripts using only local scalar operations and
// literal records cannot install a setter or freeze Object.prototype.
// Reject indirect calls, host state and unknown instructions by default.
fn opt_plain_prototype(ir: const IrModule&) -> bool {
    if ir.is_module { return false; }
    let entry = ir.funcs[0];
    for i in entry.ops_len {
        let op = ir.ops[entry.ops_start + i];
        let c = op.code;
        if c == IR_NOP || (c >= IR_UNDEF && c <= IR_STR) || c == IR_TDZ_VAL ||
           c == IR_POP || c == IR_DUP || c == IR_LOCAL_GET || c == IR_LOCAL_SET ||
           c == IR_LOCAL_TEE || c == IR_CHECK_TDZ || (c >= IR_ADD && c <= IR_GE) ||
           (c >= IR_NEG && c <= IR_DEC_VAL) || c == IR_NEW_OBJ || c == IR_PROP_GET ||
           c == IR_PROP_SET || c == IR_DEF_PROP || c == IR_PRINT_ARGS ||
           c == IR_PRINT_STR_LIT || (c >= IR_BLOCK && c <= IR_BR_IF) || c == IR_RETURN { continue; }
        return false;
    }
    return true;
}

// Match only a discarded assignment immediately after initialization.
// Its temporary receiver must have exactly the generated single use.
fn opt_append(ir: const IrModule&, slot: i64, pos: i64, end: i64, slots: const PrivateSlot[:], reads: const LocalRead[:]) -> i64, i64 {
    if pos + 5 >= end || ir.ops[pos].code != IR_LOCAL_GET || ir.ops[pos].a != slot { return -1, -1; }
    let store = opt_after_read(ir, pos, end);
    let temp = ir.ops[store];
    if temp.code != IR_LOCAL_SET || temp.a >= slots.len { return -1, -1; }
    let use = slots[temp.a];
    if use.shared || use.crosses_block || use.store != store || use.last < 0 || reads[use.last].prev >= 0 ||
       reads[use.last].pos != store + 1 { return -1, -1; }
    let rhs = store + 2;
    let value = ir.ops[rhs];
    if value.code == IR_LOCAL_GET {
        if value.a == slot || value.a == temp.a { return -1, -1; }
    } else if !opt_is_pure_const(value.code) { return -1, -1; }
    let write = opt_after_read(ir, rhs, end);
    if write + 1 >= end || ir.ops[write].code != IR_PROP_SET || ir.ops[write].c != 0 ||
       ir.ops[write].a >= PRIVATE_KEY || ir.ops[write].a == ATOM_PROTO ||
       ir.ops[write+1].code != IR_POP { return -1, -1; }
    return rhs, write;
}

fn opt_field(ir: const IrModule&, obj: IrOp, pos: i64, end: i64, added: i64) -> i64 {
    let read = ir.ops[pos];
    if obj.code == IR_NEW_ARR {
        // Only a literal in-bounds index on a dense array is guaranteed
        // to read an own element. Reject coercions and inherited lookups.
        if pos + 1 >= end || read.code != IR_NUM || ir.ops[pos+1].code != IR_ELEM_GET { return -1; }
        for j in obj.a { if read.num == j as! f64 { return j; } }
        return -1;
    }
    if read.code == IR_PROP_GET && read.c == 0 {
        if read.a == added { return obj.c; }
        for j in obj.c { if ir.record_keys[obj.b+j] == read.a { return j; } }
    }
    return -1;
}

// A fast-entry parameter may borrow a literal when every use selects
// one of its own data properties or passes it to a guarded serializer.
// Arrows can be borrowed if every use is a call. Gather these facts
// once, independently of function declaration order.
struct ParamUses {
    seen: bool = false,
    calls_only: bool = false,
    fast: i64 = -2,
    start: i64 = 0,
    count: i64 = 0,
    json_call: i64 = -1,
}
struct ArgumentCall {
    literal: i64 = 0,
    call: i64 = 0,
    arg: i64 = 0,
}
struct BatchSite {
    array: i64 = 0,
    pair: i64 = 0,
    call: i64 = 0,
}
struct BatchConsumer {
    callback: i64 = 0,
    callback_local: i64 = 0,
    call: i64 = 0,
    iter_guard: i64 = 0,
    input: i64 = 0,
    step: i64 = 0,
    close: i64 = 0,
    output: i64 = -1,
}
root struct ArgumentFlow {
    batches: BatchSite[>..] = [],
    consumers: BatchConsumer[>..] = [],
    plain_prototype: bool = false,
    accesses: i64[>..] = [],
    defs: i64[>..] = [],
    locals: i64[>..] = [],
    params: ParamUses[>..] = [],
    fields: i64[>..] = [],
    calls: ArgumentCall[>..] = [],
}

fn opt_param_uses(m: const Model&, ir: const IrModule&, f: IrFunc, pos: i64,
                  slots: const PrivateSlot[:], reads: const LocalRead[:], flow: ArgumentFlow&) {
    let end = f.ops_start + f.ops_len;
    let arg = ir.ops[pos].a;
    if f.id == 0 || arg >= 4 || f.arity > 4 || f.mapped_args { return; }
    let index = 4*f.id + arg;
    if flow.params.len == 0 { flow.params.resize(ir.funcs.len*4, ParamUses {}); }
    // Multiple loads of the same argument (including forwarding) may
    // denote independent aliases. Only accept one plain parameter.
    if flow.params[index].seen {
        flow.params[index] = ParamUses { seen: true };
        return;
    }
    flow.params[index].seen = true;
    if pos+1 >= end || ir.ops[pos+1].code != IR_LOCAL_SET || ir.ops[pos+1].a >= slots.len { return; }
    let slot = slots[ir.ops[pos+1].a];
    if slot.shared || slot.store != pos+1 || slot.last < 0 { return; }
    let start = flow.fields.len;
    var json_call: i64 = -1;
    var calls_only = false;
    var k = slot.last;
    while k >= 0 {
        let get = reads[k].pos;
        let p = opt_after_read(ir, get, end);
        if p >= end { return; }
        let use_op = ir.ops[p];
        if use_op.code == IR_UNDEF && opt_direct_use(ir, p, end, 4) >= 0 {
            calls_only = true;
        } else if use_op.code == IR_PROP_GET && use_op.c == 0 && use_op.a < PRIVATE_KEY {
            if flow.fields.len - start >= 16 { return; }
            flow.fields.push(p);
        } else if use_op.code == IR_CALL && use_op.a == 1 && use_op.b == 0 && use_op.c == 0 &&
                  json_call < 0 && get >= f.ops_start+2 && ir.ops[get-1].code == IR_LOCAL_GET &&
                  ir.ops[get-2].code == IR_PROP_GET && ir.ops[get-2].a < PRIVATE_KEY &&
                  model_atom_bytes(m, ir.ops[get-2].a) == "stringify" {
            json_call = p;
        } else { return; }
        k = reads[k].prev;
    }
    if calls_only && (start != flow.fields.len || json_call >= 0) { return; }
    flow.params[index] = ParamUses { seen: true, calls_only: calls_only, start: start, count: flow.fields.len - start, json_call: json_call };
}

// Follow the literal across the evaluation of later arguments. A receiver,
// spread, alias, stack shuffle or control edge ends the proof.
fn opt_argument_site(ir: const IrModule&, f: IrFunc, literal: i64, pos: i64, flow: ArgumentFlow&) {
    var p = pos;
    var depth: i64 = 0;
    while p < f.ops_start + f.ops_len && p-pos <= 64 {
        let op = ir.ops[p];
        if op.code == IR_CALL && op.a > depth && op.a <= 4 && op.b > 0 && op.c == 0 {
            flow.calls.push(ArgumentCall { literal: literal, call: p, arg: op.a-depth-1 });
            return;
        }
        depth = opt_expr_depth(op, depth);
        if depth < 0 { return; }
        p += 1;
    }
}

fn opt_borrow_arguments(ir: IrModule&, flow: ArgumentFlow&) {
    for site in flow.calls {
        let obj = ir.ops[site.literal];
        let call = ir.ops[site.call];
        let index = call.b*4 + site.arg;
        if call.code != IR_CALL || call.b <= 0 || call.c != 0 || index >= flow.params.len { continue; }
        let uses = flow.params[index];
        if !uses.calls_only && uses.count == 0 && uses.json_call < 0 { continue; }
        if uses.fast == -2 { flow.params[index].fast = ir_fast_arity(ir, call.b); }
        if flow.params[index].fast < call.a { continue; }
        if uses.calls_only {
            if obj.code != IR_CLOSURE { continue; }
            ir.borrow_arrows = true;
            ir.ops[site.literal].code = IR_BORROW_ARROW;
            ir.ops[site.call].c = CALL_BORROW_ARROW + site.arg;
            continue;
        }
        if obj.code != IR_NEW_OBJ { continue; }
        var own = true;
        for i in uses.count {
            let field = ir.ops[flow.fields[uses.start+i]].a;
            var found = false;
            for j in obj.c { if ir.record_keys[obj.b+j] == field { found = true; break; } }
            if !found { own = false; break; }
        }
        if !own { continue; }
        ir.borrow_records = true;
        ir.ops[site.literal].a = -obj.a;
        ir.ops[site.call].c = CALL_BORROW + site.arg;
        if uses.json_call >= 0 {
            ir.guard_stringify = true;
            ir.ops[uses.json_call].c = CALL_STRINGIFY;
        }
    }
}

// Replace a fresh literal by its used values. Keep all initializers in
// order, including ones whose values are discarded or whose coercion throws.
fn opt_private_literal(flow: ArgumentFlow&, ir: IrModule&, f: IrFunc, pos: i64, slots: const PrivateSlot[:], reads: const LocalRead[:]) {
    let obj = ir.ops[pos];
    let array = obj.code == IR_NEW_ARR;
    let fields = if array { obj.a } else { obj.c };
    let end = f.ops_start + f.ops_len;
    // Bound the expression walk and field comparisons per candidate.
    // Wide shapes still use the compact runtime representation on bailout.
    if fields > 2048 { return; }
    flow.defs.resize(fields + 1, -1);
    flow.locals.resize(fields + 1, -1);
    var added: i64 = -1;
    var write: i64 = -1;
    var rhs: i64 = -1;
    var p = pos + 1;
    for j in fields {
        flow.locals[j] = -1;
        var depth: i64 = 0;
        while p < end && p - pos <= 8192 {
            let op = ir.ops[p];
            p += 1;
            // An earlier replacement may have removed field reads.
            if op.code == IR_NOP { continue; }
            if depth == 1 && (if array { op.code == IR_ARR_PUSH }
                              else { op.code == IR_DEF_PROP && op.c == 1 && op.a == ir.record_keys[obj.b+j] }) {
                flow.defs[j] = p-1;
                break;
            }
            depth = opt_expr_depth(op, depth);
            if depth < 0 { return; }
        }
        if p >= end || p - pos > 8192 { return; }
    }
    let use_op = ir.ops[p];
    flow.accesses.clear();
    var count: i64 = 0;
    if use_op.code == IR_LOCAL_SET {
        if use_op.a >= slots.len { return; }
        let slot = slots[use_op.a];
        if slot.shared || (slot.crosses_block && !slot.entry_store) || slot.store != p { return; }
        let last = slot.last;
        if !slot.crosses_block && f.id == 0 && !array && flow.plain_prototype {
            let value, set = opt_append(ir, use_op.a, p + 1, end, slots, reads);
            if set >= 0 {
                added = ir.ops[set].a;
                for j in fields { if ir.record_keys[obj.b+j] == added { return; } }
                rhs = value;
                write = set;
                flow.locals[fields] = -1;
            }
        }
        if !array && !slot.crosses_block && last >= 0 && reads[last].prev < 0 {
            let after = opt_after_read(ir, reads[last].pos, end);
            if after < end && ir.ops[after].code != IR_PROP_GET && ir.ops[after].code != IR_LOCAL_SET {
                opt_argument_site(ir, f, pos, after, flow);
                return;
            }
        }
        // A unique dominating store makes copies into other private
        // slots a tree. Walk all branches before rewriting any of them.
        // An unknown use of even one alias keeps the entire literal.
        var k = last;
        var next: i64 = 0;
        var budget: i64 = 16384;
        while true {
            while k >= 0 {
                let get = reads[k].pos;
                k = reads[k].prev;
                if write >= 0 && get == p + 1 { continue; }
                budget -= fields;
                if budget < 0 { return; }
                flow.accesses.push(get);
            }
            if next == flow.accesses.len { break; }
            let read = opt_after_read(ir, flow.accesses[next], end);
            next += 1;
            if read >= end { return; }
            let use = ir.ops[read];
            if use.code == IR_LOCAL_SET {
                if write >= 0 || use.a >= slots.len { return; }
                let alias = slots[use.a];
                if alias.shared || (alias.crosses_block && !alias.entry_store) || alias.store != read { return; }
                k = alias.last;
                continue;
            }
            let j = opt_field(ir, obj, read, end, added);
            if j < 0 { return; }
            if flow.locals[j] < 0 {
                flow.locals[j] = if count == 0 { use_op.a } else { ir.funcs[f.id].local_count + count - 1 };
                count += 1;
            }
        }
        if count > 1 {
            if ir.funcs[f.id].local_count + count - 1 > MAX_RECORD_LOCALS { return; }
            ir.funcs[f.id].local_count += count - 1;
        }
        if write >= 0 {
            for j in rhs - p - 1 { ir.ops[p+1+j] = IrOp {}; }
            let local = flow.locals[fields];
            ir.ops[write] = if local < 0 { IrOp { code: IR_POP } } else { IrOp { code: IR_LOCAL_SET, a: local } };
            ir.ops[write+1] = IrOp {};
        }
        ir.ops[p] = IrOp {};
    } else {
        if array { return; }
        if use_op.code != IR_PROP_GET {
            opt_argument_site(ir, f, pos, p, flow);
            return;
        }
        let j = opt_field(ir, obj, p, end, added);
        if j < 0 || ir.funcs[f.id].local_count >= MAX_RECORD_LOCALS { return; }
        flow.locals[j] = ir.funcs[f.id].local_count;
        ir.funcs[f.id].local_count += 1;
        ir.ops[p] = IrOp { code: IR_LOCAL_GET, a: flow.locals[j] };
    }
    ir.ops[pos] = IrOp {};
    for j in fields {
        ir.ops[flow.defs[j]] = if flow.locals[j] < 0 { IrOp { code: IR_POP } } else { IrOp { code: IR_LOCAL_SET, a: flow.locals[j] } };
    }
    for get in flow.accesses {
        let read = opt_after_read(ir, get, end);
        if ir.ops[read].code == IR_LOCAL_SET {
            ir.ops[get] = IrOp {};
        } else {
            let field = opt_field(ir, obj, read, end, added);
            ir.ops[get] = IrOp { code: IR_LOCAL_GET, a: flow.locals[field] };
            if array { ir.ops[read+1] = IrOp {}; }
        }
        if read == get + 2 { ir.ops[get+1] = IrOp {}; }
        ir.ops[read] = IrOp {};
    }
}

fn opt_direct_use(ir: const IrModule&, pos: i64, end: i64, arity: i64) -> i64 {
    if pos >= end || ir.ops[pos].code != IR_UNDEF { return -1; }
    var depth: i64 = 0;
    var p = pos + 1;
    while p < end && p - pos <= 64 {
        let op = ir.ops[p];
        if op.code == IR_CALL && op.a == depth && depth <= arity { return p; }
        depth = opt_expr_depth(op, depth);
        if depth < 0 { return -1; }
        p += 1;
    }
    return -1;
}

// A strict declaration can be represented by its environment if all reads
// are direct calls. The owner and every nested scope must agree before we
// rewrite any instruction. A call hint alone cannot prove immutability.
struct DirectCallSite {
    pos: i64 = 0,
    declaration: i64 = 0,
}

struct DirectDeclaration {
    site: i64 = -1,
    arity: i64 = -1,
    cell: bool = false,
    escaped: bool = false,
}

fn opt_direct_declarations(ir: IrModule&) {
    if ir.declarations.len == 0 { return; }
    var bases: i64[>..] = [];
    var count: i64 = 0;
    for f in ir.funcs {
        bases.push(count);
        count += f.local_count;
    }
    var locals: i64[>..] = [];
    locals.resize(count, -1);
    var bindings: i64[>..] = [];
    var plans: DirectDeclaration[>..] = [];
    plans.resize(ir.declarations.len, DirectDeclaration {});
    for i in ir.declarations.len {
        let d = ir.declarations[i];
        let f = ir.funcs[d.owner];
        let tf = ir.funcs[d.target];
        if !f.is_strict || !tf.is_strict || (f.flags & (FN_ASYNC | FN_GEN | FN_EVAL | FN_SCRIPT_SOURCE)) != 0 ||
           (tf.flags & (FN_EXPR | FN_METHOD | FN_ARROW | FN_CONSTRUCTOR | FN_GEN | FN_ASYNC)) != 0 ||
           tf.mapped_args { continue; }
        let arity = ir_fast_arity(ir, d.target);
        if arity < 0 { continue; }
        if bindings.len <= d.binding { bindings.resize(d.binding+1, -1); }
        bindings[d.binding] = i;
        locals[bases[d.owner]+d.slot] = i;
        plans[i].arity = arity;
    }

    var calls: DirectCallSite[>..] = [];
    for f in ir.funcs {
        // Only accept hoists before any branch, reentry or observable
        // access. Sibling closures can capture each other's cells here
        // but cannot run until every accepted declaration has its value.
        var entry = true;
        let end = f.ops_start + f.ops_len;
        for j in f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            let c = op.code;
            if c != IR_NOP && c != IR_UNDEF && c != IR_TDZ_VAL && c != IR_ARG_GET &&
               c != IR_LOCAL_SET && c != IR_CELL_NEW && c != IR_CELL_SET &&
               !(c == IR_CLOSURE && op.b == 0 && op.c >= 0) { entry = false; }
            var i: i64 = -1;
            if c == IR_UPVAL_GET || c == IR_UPVAL_SET {
                let bid = ir.upvals[f.upval_start+op.a].binding_id;
                if bid >= 0 && bid < bindings.len { i = bindings[bid]; }
            } else if c == IR_LOCAL_GET || c == IR_LOCAL_SET || c == IR_LOCAL_TEE ||
                      c == IR_CELL_GET || c == IR_CELL_SET {
                i = locals[bases[f.id] + op.a];
            } else if c == IR_MAP_ARG {
                i = locals[bases[f.id] + op.b];
            }
            if i < 0 || plans[i].escaped { continue; }
            let d = ir.declarations[i];
            if c == IR_LOCAL_SET && d.captured && entry && j > 0 && !plans[i].cell {
                let prev = ir.ops[pos-1];
                if prev.code == IR_CELL_NEW && prev.a == 0 && prev.b == 0 {
                    plans[i].cell = true;
                    continue;
                }
            }
            if entry && j > 0 && plans[i].site < 0 &&
               c == (if d.captured { IR_CELL_SET } else { IR_LOCAL_SET }) {
                let prev = ir.ops[pos-1];
                if !d.captured && prev.code == IR_UNDEF { continue; }
                if prev.code == IR_CLOSURE && prev.a == d.target && (!d.captured || plans[i].cell) {
                    plans[i].site = pos-1;
                    continue;
                }
            }
            if (c == IR_UPVAL_GET || c == (if d.captured { IR_CELL_GET } else { IR_LOCAL_GET })) &&
               (f.flags & (FN_ASYNC | FN_GEN)) == 0 && op.b == 0 {
                let call = opt_direct_use(ir, opt_after_read(ir, pos, end), end, plans[i].arity);
                if call >= 0 && ir.ops[call].b == d.target && (ir.ops[call].c == 0 || ir.ops[call].c == 1) {
                    calls.push(DirectCallSite { pos: call, declaration: i });
                    continue;
                }
            }
            // Includes reassignment from nested scopes, aliases, property
            // reads, construction, and calls with unproven stack effects.
            plans[i].escaped = true;
        }
    }
    for p in plans {
        if p.site >= 0 && !p.escaped { ir.ops[p.site].code = IR_CLOSURE_ENV; }
    }
    for call in calls {
        let p = plans[call.declaration];
        if p.site >= 0 && !p.escaped { ir.ops[call.pos].code = IR_CALL_DIRECT; }
    }
}

struct CapturePlan {
    creation: i64 = -1,
    mode: i64 = CAP_CELL,
    copies: i64 = 0,
    single: bool = false,
    shared: bool = false,
    read_before_init: bool = false,
}

// A captured binding may be read from any descendant, including after the
// owner returns. Require one entry-block assignment before every capture.
// Mutations in descendants invalidate the plan even if lowered first.
fn opt_capture_values(ir: IrModule&) {
    if ir.upvals.len == 0 { return; }
    var count: i64 = 0;
    for uv in ir.upvals { count = max(count, uv.binding_id+1); }
    var plans: CapturePlan[>..] = [];
    plans.resize(count, CapturePlan {});
    var slots: i64[>..] = [];
    for f in ir.funcs {
        slots.clear();
        slots.resize(f.local_count, -1);
        for u in f.upval_len {
            let bid = ir.upvals[f.upval_start+u].binding_id;
            if bid < 0 { continue; }
            plans[bid].copies += 1;
            if f.upval_len == 1 { plans[bid].single = true; }
        }
        var entry = (f.flags & (FN_ASYNC | FN_GEN)) == 0;
        for j in f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            let c = op.code;
            if c >= IR_BLOCK && c <= IR_RETURN { entry = false; }
            if c == IR_CELL_NEW && op.c > 0 && op.c <= count && entry && j+1 < f.ops_len {
                let set = ir.ops[pos+1];
                if set.code != IR_LOCAL_SET || j == 0 ||
                   (ir.ops[pos-1].code != IR_UNDEF && ir.ops[pos-1].code != IR_TDZ_VAL) { continue; }
                let bid = op.c-1;
                slots[set.a] = bid;
                plans[bid].creation = pos;
            } else if c == IR_UPVAL_SET {
                let bid = ir.upvals[f.upval_start+op.a].binding_id;
                if bid >= 0 { plans[bid].shared = true; }
            } else if c == IR_CLOSURE || c == IR_CLOSURE_ENV || c == IR_BORROW_ARROW {
                let target = ir.funcs[op.a];
                for u in target.upval_len {
                    let uv = ir.upvals[target.upval_start+u];
                    if uv.from_local && uv.binding_id >= 0 && plans[uv.binding_id].mode == CAP_CELL {
                        // Includes self-recursion and forward references.
                        plans[uv.binding_id].shared = true;
                    }
                }
            } else if c == IR_CELL_SET || c == IR_CELL_GET || c == IR_LOCAL_GET ||
                      c == IR_LOCAL_SET || c == IR_LOCAL_TEE || c == IR_MAP_ARG {
                let bid = slots[if c == IR_MAP_ARG { op.b } else { op.a }];
                if bid < 0 { continue; }
                if c == IR_LOCAL_SET && pos == plans[bid].creation+1 { continue; }
                if c == IR_CELL_GET {
                    if plans[bid].mode == CAP_CELL { plans[bid].read_before_init = true; }
                } else if c == IR_CELL_SET && entry && plans[bid].mode == CAP_CELL {
                    let prev = ir.ops[pos-1].code;
                    if prev == IR_CLOSURE_ENV { plans[bid].mode = CAP_ENV; }
                    else if prev == IR_CLOSURE { plans[bid].mode = CAP_FUNCTION; }
                    else { plans[bid].mode = CAP_VALUE; }
                } else {
                    // Includes mapped arguments and per-iteration cell replacement.
                    plans[bid].shared = true;
                }
            }
        }
    }

    // A full value costs four more bytes per vector than a pointer.
    // Avoid duplicating more than the eight-byte cell, or forcing a
    // vector allocation when a single pointer would otherwise suffice.
    for i in count {
        if plans[i].mode == CAP_VALUE && (plans[i].single || plans[i].copies > 2) {
            plans[i].shared = true;
        }
    }
    for uv in ir.upvals {
        let bid = uv.binding_id;
        ir.capture_modes.push(if bid < 0 || plans[bid].shared { CAP_CELL } else { plans[bid].mode });
    }
    for f in ir.funcs {
        slots.clear();
        slots.resize(f.local_count, -1);
        for j in f.ops_len {
            let pos = f.ops_start + j;
            let op = ir.ops[pos];
            if op.code == IR_CELL_NEW && op.c > 0 && op.c <= count {
                let plan = plans[op.c-1];
                if plan.creation != pos || plan.shared || plan.mode == CAP_CELL { continue; }
                slots[ir.ops[pos+1].a] = op.c-1;
                ir.ops[pos] = IrOp {};
                // Only discard the initial undefined or TDZ when no read
                // can observe it before the single assignment.
                if !plan.read_before_init {
                    ir.ops[pos-1] = IrOp {};
                    ir.ops[pos+1] = IrOp {};
                }
            } else if op.code == IR_CELL_GET && slots[op.a] >= 0 {
                ir.ops[pos].code = IR_LOCAL_GET;
            } else if op.code == IR_CELL_SET && slots[op.a] >= 0 {
                ir.ops[pos].code = IR_LOCAL_SET;
            }
        }
    }
}

// A method name only selects sites worth guarding. The runtime verifies
// the actual builtin, realm and absence of forwarding before passing an
// environment to the shared array algorithm. Keep the second argument
// simple so deferring allocation cannot cross user code.
fn opt_array_arrow(m: const Model&, ir: IrModule&, f: IrFunc, pos: i64) -> bool {
    if pos < f.ops_start + 2 || ir.ops[pos].c != 0 || ir.ops[pos-1].code != IR_LOCAL_GET { return false; }
    let prop = ir.ops[pos-2];
    if prop.code != IR_PROP_GET || prop.a >= PRIVATE_KEY || prop.c != 0 { return false; }
    let key = model_atom_bytes(m, prop.a);
    if key != "map" && key != "filter" && key != "reduce" && key != "reduceRight" &&
       key != "forEach" && key != "find" && key != "findIndex" && key != "some" &&
       key != "every" && key != "findLast" && key != "findLastIndex" { return false; }
    var call = pos + 1;
    let c = ir.ops[call].code;
    if (c >= IR_UNDEF && c <= IR_STR) || c == IR_LOCAL_GET || c == IR_CELL_GET || c == IR_UPVAL_GET { call += 1; }
    if call >= f.ops_start + f.ops_len || ir.ops[call].code != IR_CALL ||
       ir.ops[call].a != call - pos || ir.ops[call].c != 0 { return false; }
    ir.ops[call].code = IR_ARRAY_CALL;
    ir.ops[call].b = ir.ops[pos].a;
    ir.ops[pos].code = IR_CLOSURE_ENV;
    return true;
}

fn opt_private_arrow(flow: ArgumentFlow&, m: const Model&, ir: IrModule&, f: IrFunc, pos: i64, slots: const PrivateSlot[:], reads: const LocalRead[:]) {
    let end = f.ops_start + f.ops_len;
    let op = ir.ops[pos];
    let tf = ir.funcs[op.a];
    if pos + 1 >= end || op.b != 0 || op.c < 0 || tf.mapped_args || tf.name_atom >= 0 ||
       (tf.flags & (FN_ARROW | FN_ASYNC | FN_GEN | FN_CONSTRUCTOR)) != FN_ARROW { return; }
    if opt_array_arrow(m, ir, f, pos) { return; }
    let use_op = ir.ops[pos+1];
    if use_op.code == IR_LOCAL_SET {
        if use_op.a >= slots.len { return; }
        let slot = slots[use_op.a];
        if slot.shared || slot.crosses_block || slot.store != pos+1 || slot.last < 0 { return; }
        let arity = ir_fast_arity(ir, op.a);
        var calls: i64[>..] = [];
        var k = slot.last;
        while k >= 0 {
            let call = opt_direct_use(ir, opt_after_read(ir, reads[k].pos, end), end, arity);
            if call < 0 {
                if k == slot.last && reads[k].prev < 0 {
                    opt_argument_site(ir, f, pos, opt_after_read(ir, reads[k].pos, end), flow);
                }
                return;
            }
            calls.push(call);
            k = reads[k].prev;
        }
        for call in calls {
            ir.ops[call].code = IR_CALL_DIRECT;
            ir.ops[call].b = op.a;
        }
    } else if use_op.code == IR_UNDEF {
        let call = opt_direct_use(ir, pos+1, end, ir_fast_arity(ir, op.a));
        if call < 0 { opt_argument_site(ir, f, pos, pos+1, flow); return; }
        ir.ops[call].code = IR_CALL_DIRECT;
        ir.ops[call].b = op.a;
    } else {
        opt_argument_site(ir, f, pos, pos+1, flow);
        return;
    }
    ir.ops[pos].code = IR_CLOSURE_ENV;
}

// Keep the source string and byte offsets for reads of a private split.
// Unlike scalar replacement, the original store and TDZ checks survive
// control edges. A missing element must still consult the array prototype.
fn opt_split_local(ir: IrModule&, f: IrFunc, pos: i64, slots: const PrivateSlot[:], reads: const LocalRead[:]) {
    let dst = ir.ops[pos+5].a;
    if dst >= slots.len || ir.funcs[f.id].local_count >= MAX_RECORD_LOCALS { return; }
    let slot = slots[dst];
    if slot.shared || slot.store != pos+5 || slot.last < 0 { return; }
    let end = f.ops_start + f.ops_len;
    let local = ir.funcs[f.id].local_count;
    var last: i64 = 0;
    for pass in 2 {
        var k = slot.last;
        while k >= 0 {
            let p = opt_after_read(ir, reads[k].pos, end);
            if p >= end { return; }
            let op = ir.ops[p];
            if op.code == IR_PROP_GET && op.a == ATOM_LENGTH && op.c == 0 {
                if pass == 1 { ir.ops[p].b = -1-local; }
            } else {
                let index = opt_field(ir, IrOp { code: IR_NEW_ARR, a: 3 }, p, end, -1);
                if index < 0 { return; }
                if index > last { last = index; }
                if pass == 1 {
                    ir.ops[p+1].a = index;
                    ir.ops[p+1].c = -1-local;
                }
            }
            k = reads[k].prev;
        }
    }
    ir.funcs[f.id].local_count += 1;
    ir.ops[pos].b = 5;
    ir.ops[pos].c = -2-ir.splits.len;
    ir.splits.push(IrSplit { local: local, last: last });
}

// Follow a single-assignment local to its only explicit use. Reject
// captures, writes, implicit references and any second alias.
fn opt_sole_read(slots: const PrivateSlot[:], reads: const LocalRead[:], local: i64) -> i64 {
    let slot = slots[local];
    if slot.shared || slot.last < 0 || reads[slot.last].prev >= 0 { return -1; }
    return reads[slot.last].pos;
}

// Prove that a synchronous consumer only reads the input length and
// forwards each element to its callback. No user code may precede the
// iterator lookup, and a normal return must exhaust the iterator.
fn opt_batch_consumer(ir: const IrModule&, f: IrFunc, slots: const PrivateSlot[:], reads: const LocalRead[:]) -> BatchConsumer {
    if f.arity != 2 || f.mapped_args || f.ops_len > 512 || ir_fast_arity(ir, f.id) != 2 { return BatchConsumer {}; }
    let end = f.ops_start + f.ops_len;
    var input: i64 = -1;
    var cb: i64 = -1;
    var start: i64 = -1;
    for i in f.ops_len {
        let p = f.ops_start+i;
        let op = ir.ops[p];
        let c = op.code;
        if c == IR_GET_ITERATOR && op.a == 0 { start = p; break; }
        if c == IR_ARG_GET {
            if p+1 >= end || ir.ops[p+1].code != IR_LOCAL_SET { return BatchConsumer {}; }
            let local = ir.ops[p+1].a;
            if slots[local].shared || slots[local].store != p+1 { return BatchConsumer {}; }
            if op.a == 0 && input < 0 { input = local; }
            else if op.a == 1 && cb < 0 { cb = local; }
            else { return BatchConsumer {}; }
        } else if c != IR_UNDEF && c != IR_TDZ_VAL && c != IR_LOCAL_SET && c != IR_LOCAL_GET &&
                  c != IR_NOP && c != IR_NEW_ARR && c != IR_CHECK_TDZ { return BatchConsumer {}; }
    }
    if start < 0 || input < 0 || cb < 0 { return BatchConsumer {}; }
    var iterated = false;
    var k = slots[input].last;
    while k >= 0 {
        let p = opt_after_read(ir, reads[k].pos, end);
        if p == start { iterated = true; }
        else if p >= end || ir.ops[p].code != IR_PROP_GET || ir.ops[p].a != ATOM_LENGTH || ir.ops[p].c != 0 { return BatchConsumer {}; }
        k = reads[k].prev;
    }
    if !iterated { return BatchConsumer {}; }
    let target = opt_sole_read(slots, reads, cb);
    if target <= start { return BatchConsumer {}; }
    // Match the complete synchronous for-of prologue. A destructuring
    // pattern can acquire a different iterator before the actual loop.
    let prologue: i64[15] = [IR_GET_ITERATOR, IR_LOCAL_TEE, IR_PROP_GET, IR_LOCAL_SET,
        IR_LOCAL_GET, IR_LOCAL_GET, IR_ITER_GUARD, IR_LOCAL_SET, IR_BLOCK, IR_LOOP,
        IR_LOCAL_GET, IR_LOCAL_GET, IR_ITER_STEP, IR_BR_IF, IR_LOCAL_GET];
    if start+prologue.len >= target { return BatchConsumer {}; }
    for i in prologue.len { if ir.ops[start+i].code != prologue[i] { return BatchConsumer {}; } }
    let step = start+12;
    if ir.ops[start+2].a != ATOM_NEXT || ir.ops[start+1].a != ir.ops[step-1].a ||
       ir.ops[start+3].a != ir.ops[step-2].a || ir.ops[step+2].a != ir.ops[step].a { return BatchConsumer {}; }
    // The loop lowering moves the value through a temporary before
    // entering the protected binding initialization.
    var p = step+3;
    while p < target && ir.ops[p].code == IR_LOCAL_SET {
        let local = ir.ops[p].a;
        if slots[local].store != p { return BatchConsumer {}; }
        let use = opt_sole_read(slots, reads, local);
        if use <= p { return BatchConsumer {}; }
        p = use+1;
    }
    if p != target+3 || ir.ops[target+1].code != IR_UNDEF { return BatchConsumer {}; }
    let call = opt_after_read(ir, p-1, end);
    if call >= end || ir.ops[call].code != IR_CALL || ir.ops[call].a != 1 || ir.ops[call].b <= 0 { return BatchConsumer {}; }
    var body = step+3;
    while body < end && ir.ops[body].code != IR_TRY_BEGIN { body += 1; }
    if body >= target { return BatchConsumer {}; }
    body += 1;
    while body < end && ir.ops[body].code != IR_TRY_CATCH {
        let c = ir.ops[body].code;
        if (c >= IR_BLOCK && c <= IR_RETURN) || c == IR_ARG_GET { return BatchConsumer {}; }
        body += 1;
    }
    if body <= call || body >= end { return BatchConsumer {}; }
    // If the consumer pushes the callback result into a fresh output,
    // use the private count as a bounded capacity hint. Ordinary iterable
    // arguments must never acquire an extra length lookup.
    var output: i64 = -1;
    if start >= f.ops_start+3 && ir.ops[start-3].code == IR_NEW_ARR && ir.ops[start-3].a == 0 &&
       ir.ops[start-2].code == IR_LOCAL_SET && ir.ops[start-1].code == IR_LOCAL_GET &&
       ir.ops[start-1].a == input && target >= start+5 && ir.ops[target-3].code == IR_LOCAL_TEE &&
       ir.ops[target-2].code == IR_PROP_GET && ir.ops[target-1].code == IR_LOCAL_GET &&
       ir.ops[target-1].a == ir.ops[target-3].a && ir.ops[call+1].code == IR_CALL &&
       ir.ops[call+1].c == CALL_PUSH {
        let read = if ir.ops[target-4].code == IR_CHECK_TDZ { target-5 } else { target-4 };
        if ir.ops[read].code == IR_LOCAL_GET && ir.ops[read].a == ir.ops[start-2].a { output = start-3; }
    }
    return BatchConsumer { callback: ir.ops[call].b, callback_local: cb, call: call, iter_guard: start+6,
                           input: input, step: step, close: body, output: output };
}

// The only two uses of the fresh list must be a single push site and
// the final call. The method receiver is a private lowering temporary.
fn opt_batch_site(flow: ArgumentFlow&, ir: const IrModule&, f: IrFunc, pos: i64, slots: const PrivateSlot[:], reads: const LocalRead[:]) {
    let end = f.ops_start + f.ops_len;
    if pos+1 >= end || ir.ops[pos+1].code != IR_LOCAL_SET || ir.ops[pos+1].a >= slots.len { return; }
    let slot = slots[ir.ops[pos+1].a];
    if slot.shared || slot.store != pos+1 || slot.last < 0 { return; }
    let first = reads[slot.last].prev;
    if first < 0 || reads[first].prev >= 0 { return; }
    let push = opt_after_read(ir, reads[first].pos, end);
    if push+3 >= end || ir.ops[push].code != IR_LOCAL_TEE || ir.ops[push+1].code != IR_PROP_GET ||
       ir.ops[push+1].b != 0 || ir.ops[push+1].c != 0 || ir.ops[push+2].code != IR_LOCAL_GET || ir.ops[push+2].a != ir.ops[push].a ||
       ir.ops[push+3].code != IR_NEW_OBJ { return; }
    let use = reads[slot.last].pos;
    let call = opt_after_read(ir, use, end)+1;
    if call+1 >= end || ir.ops[call+1].code != IR_RETURN || ir.ops[use-1].code != IR_UNDEF ||
       ir.ops[call].code != IR_CALL || ir.ops[call].a != 2 || ir.ops[call].b <= 0 ||
       ir.ops[call].c != 0 { return; }
    // A catch could retry an interrupted consumption with the same list.
    if f.ops_len > 1024 { return; }
    for i in f.ops_len { if ir.ops[f.ops_start+i].code == IR_TRY_BEGIN { return; } }
    let arg = ir.ops[call-1].code;
    if arg != IR_LOCAL_GET && arg != IR_GLOBAL_GET && arg != IR_UPVAL_GET { return; }
    flow.batches.push(BatchSite { array: pos, pair: push+3, call: call });
}

// Verify the callback reads only own data fields. Reading the nested
// record itself is an escape unless immediately followed by an own read.
fn opt_batch(ir: IrModule&, flow: ArgumentFlow&, site: BatchSite) {
    let outer = ir.ops[site.pair];
    let call = ir.ops[site.call];
    if outer.code != IR_RECORD_PAIR || call.c != 0 || call.b >= flow.consumers.len { return; }
    let consumer = flow.consumers[call.b];
    let callback = consumer.callback;
    if callback <= 0 || callback*4 >= flow.params.len { return; }
    let uses = flow.params[callback*4];
    if uses.count == 0 || uses.json_call >= 0 { return; }
    if uses.fast == -2 { flow.params[callback*4].fast = ir_fast_arity(ir, callback); }
    if flow.params[callback*4].fast < 1 { return; }
    var p = site.pair+1;
    var child: i64 = -1;
    var nested_key: i64 = -1;
    var pending: i64 = 0;
    while p < site.call && p-site.pair <= 96 {
        let op = ir.ops[p];
        if op.code == IR_RECORD_CHILD { child = p; pending = op.c; }
        if op.code == IR_DEF_PROP && op.b < 0 {
            if pending > 0 { pending -= 1; }
            else {
                if child >= 0 && nested_key < 0 { nested_key = op.a; }
                if op.b == -outer.c { break; }
            }
        }
        p += 1;
    }
    if child < 0 || nested_key < 0 || p+1 >= site.call || ir.ops[p+1].code != IR_CALL || ir.ops[p+1].c != CALL_PUSH { return; }
    for i in uses.count {
        let read = flow.fields[uses.start+i];
        if opt_field(ir, outer, read, read+1, -1) < 0 { return; }
        if ir.ops[read].a == nested_key {
            if read+1 >= ir.ops.len || opt_field(ir, ir.ops[child], read+1, read+2, -1) < 0 { return; }
        }
    }
    // A name can occupy different slots on the producer and other
    // literals. Prefer the first verified layout at each read. A callback
    // may also be called independently, so every load still needs a guard.
    for i in uses.count {
        let read = flow.fields[uses.start+i];
        if ir.ops[read].b == 0 { ir.ops[read].b = PROP_RECORD + site.pair; }
        if ir.ops[read].a == nested_key && ir.ops[read+1].b == 0 { ir.ops[read+1].b = PROP_RECORD + child; }
    }
    // The callback parameter is unaliased and assigned once. Check its
    // target once at iterator setup, including on ordinary iterable calls.
    ir.ops[consumer.iter_guard].a = consumer.callback_local;
    ir.ops[consumer.iter_guard].b = consumer.call;
    ir.ops[consumer.step].c = 1;
    ir.ops[consumer.close].c = consumer.input+1;
    if consumer.output >= 0 { ir.ops[consumer.output].c = consumer.input+1; }
    let index = ir.batches.len;
    ir.batches.push(IrBatch { array: ir.ops[site.array+1].a, child: child, callback: callback });
    ir.ops[site.array].b = index+1;
    ir.ops[site.pair].a = -1-index;
    ir.ops[child].a = -1-outer.c;
    ir.ops[site.pair-2].b = 1;
    ir.ops[p+1].c = CALL_LINK;
    ir.ops[site.call].c = CALL_BATCH-index;
}

fn opt_private_values(flow: ArgumentFlow&, m: const Model&, ir: IrModule&, fid: i64) {
    let f = ir.funcs[fid];
    if f.ops_len == 0 || (f.flags & (FN_ASYNC | FN_GEN)) != 0 { return; }
    var slots: PrivateSlot[>..] = [];
    var reads: LocalRead[>..] = [];
    // Replacing an outer literal with its fields can introduce new
    // temporaries. Only the original slots have use information, so
    // leave nested records and arrows stored in new slots intact.
    opt_local_uses(ir, f, slots, reads);
    if f.arity == 2 {
        if flow.consumers.len == 0 { flow.consumers.resize(ir.funcs.len, BatchConsumer {}); }
        flow.consumers[fid] = opt_batch_consumer(ir, f, slots[..], reads[..]);
    }
    for i in f.ops_len {
        let pos = f.ops_start + i;
        let op = ir.ops[pos];
        if (op.code == IR_NEW_OBJ && op.c > 0) || (op.code == IR_NEW_ARR && op.a > 0 && op.a <= 4) {
            opt_private_literal(flow, ir, f, pos, slots[..], reads[..]);
        } else if op.code == IR_NEW_ARR && op.a == 0 && f.id > 0 {
            opt_batch_site(flow, ir, f, pos, slots[..], reads[..]);
        } else if op.code == IR_LOCAL_TEE && pos+7 <= f.ops_start + f.ops_len &&
                  ir.ops[pos+5].code == IR_LOCAL_SET && opt_split_literal(m, ir, pos) {
            opt_split_local(ir, f, pos, slots[..], reads[..]);
        } else if op.code == IR_ARG_GET {
            opt_param_uses(m, ir, f, pos, slots[..], reads[..], flow);
        } else if op.code == IR_CLOSURE && (ir.funcs[op.a].flags & FN_ARROW) != 0 {
            opt_private_arrow(flow, m, ir, f, pos, slots[..], reads[..]);
        }
    }
}

// For a fresh array followed by a counted copy, reserve the estimated
// trip count. This is only a capacity hint. Reads, push and the loop
// condition still run even if a getter changes the bounds or the array.
fn opt_copy_capacity(ir: IrModule&, pos: i64, end: i64) {
    let op = ir.ops[pos];
    if op.a != 0 || op.b != 0 || op.c != 0 { return; }
    let pattern: i64[32] = [
        IR_LOCAL_SET, IR_LOCAL_GET, IR_LOCAL_SET, IR_BLOCK, IR_LOOP,
        IR_LOCAL_GET, IR_LOCAL_GET, IR_LT, IR_NOT, IR_TO_BOOL, IR_BR_IF, IR_BLOCK,
        IR_LOCAL_GET, IR_LOCAL_TEE, IR_PROP_GET, IR_LOCAL_GET, IR_LOCAL_GET,
        IR_LOCAL_GET, IR_ELEM_GET, IR_CALL, IR_POP, IR_END,
        IR_LOCAL_GET, IR_TO_NUM, IR_LOCAL_TEE, IR_INC_VAL, IR_LOCAL_TEE,
        IR_LOCAL_SET, IR_LOCAL_GET, IR_POP, IR_BR, IR_END];
    var matches: i64[32] = [0; 32];
    var p = pos + 1;
    for i in pattern.len {
        if p >= end || ir.ops[p].code != pattern[i] { return; }
        matches[i] = p;
        p = opt_after_read(ir, p, end);
    }
    let index = ir.ops[matches[2]].a;
    let call = ir.ops[matches[19]];
    if call.c != CALL_PUSH || call.a != 1 || ir.ops[matches[0]].a != ir.ops[matches[12]].a ||
       ir.ops[matches[5]].a != index || ir.ops[matches[17]].a != index ||
       ir.ops[matches[22]].a != index || ir.ops[matches[27]].a != index { return; }
    ir.ops[pos].b = -1 - ir.ops[matches[1]].a;
    ir.ops[pos].c = ir.ops[matches[6]].a;
}

// A loop may allocate even after all its literal objects disappear. Prove
// the cheap case instead: arithmetic on numbers, booleans and nullish
// primitives cannot concatenate strings, produce BigInts or invoke user code.
// Track the length of the known primitive suffix of the operand stack.
// Lose that proof at every control edge and unrecognized operation.
fn opt_loop_effects(ir: IrModule&, f: IrFunc) {
    var unknown: bool[>..] = [];
    unknown.resize(f.local_count, false);
    var labels: i64[>..] = [];
    // A non-primitive store can invalidate earlier reads across a backedge.
    // Bound the cost of long dependency chains by dropping all local facts.
    for pass in 5 {
        if pass == 4 {
            for j in f.local_count { unknown[j] = true; }
        }
        var changed = false;
        var depth: i64 = 0;
        var effect: i64 = -1;
        var loops: i64 = 0;
        for i in f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_NOP || c == IR_CHECK_TDZ { continue; }
            if c == IR_NUM || c == IR_BOOL || c == IR_NULL || c == IR_UNDEF ||
               c == IR_TDZ_VAL || c == IR_ARG_COUNT {
                depth += 1;
            } else if c == IR_LOCAL_GET {
                depth = if unknown[op.a] { 0 } else { depth + 1 };
            } else if c == IR_LOCAL_SET || c == IR_LOCAL_TEE {
                if depth == 0 && !unknown[op.a] { unknown[op.a] = true; changed = true; }
                if c == IR_LOCAL_SET && depth > 0 { depth -= 1; }
            } else if c == IR_POP || c == IR_DUP {
                if depth > 0 { depth += if c == IR_DUP { 1 } else { -1 }; }
            } else if c >= IR_ADD && c <= IR_GE {
                if depth >= 2 { depth -= 1; }
                else {
                    if c != IR_SEQ && c != IR_SNE { effect = pos; }
                    depth = if c >= IR_EQ { 1 } else { 0 };
                }
            } else if c == IR_INC_VAL || c == IR_DEC_VAL || c == IR_NEG ||
                      c == IR_POS || c == IR_TO_NUM || c == IR_BITNOT {
                if depth == 0 { effect = pos; }
            } else if c == IR_NOT || c == IR_TO_BOOL || c == IR_IS_NULLISH || c == IR_IS_UNDEF {
                if depth == 0 { depth = 1; }
            } else {
                depth = 0;
                if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL {
                    labels.push(pos);
                    if c == IR_LOOP { loops += 1; }
                } else if c == IR_END {
                    let start = labels[labels.len - 1];
                    labels.pop();
                    if ir.ops[start].code == IR_LOOP { loops -= 1; }
                    // The last effect also covers nested loops and branches.
                    if ir.ops[start].code == IR_LOOP && ir.ops[start].a == 1 && effect > start {
                        ir.ops[start].b = 1;
                        let roots = f.local_count + 1 + (if (f.flags & (FN_GEN | FN_ASYNC)) != 0 { 1 } else { 0 });
                        if roots > ir.gc_root_count { ir.gc_root_count = roots; }
                    }
                } else if c == IR_TRY_BEGIN || c == IR_ITER_STEP {
                    if !unknown[op.a] { unknown[op.a] = true; changed = true; }
                    effect = pos;
                } else if c != IR_ELSE && c != IR_BR && c != IR_BR_IF && c != IR_RETURN &&
                          c != IR_ARG_GET && c != IR_THIS && c != IR_STR &&
                          c != IR_CELL_GET && c != IR_UPVAL_GET {
                    if c == IR_ELEM_GET && loops > 0 && op.a == 0 { ir.ops[pos].b = 1; }
                    // Includes calls, guarded fallbacks, property access,
                    // conversions, suspension and all future operations.
                    effect = pos;
                }
            }
        }
        if !changed { break; }
    }
}

// The comparison is side-effect free. The body and update are straight
// lines with empty entry/exit stacks, so all definitions reach the latch.
// Each slot has a single representation on both sides of the backedge.
fn opt_number_segment(ir: const IrModule&, p: NumberLoop&, start: i64, end: i64, condition: bool, bits: bool) -> bool {
    var depth: i64 = 0;
    for j in end - start {
        let op = ir.ops[start + j];
        let c = op.code;
        p.blocker = c;
        if c == IR_NOP { continue; }
        if c == IR_NUM {
            if bits && (!(op.num >= -2147483648.0 && op.num <= 2147483647.0) ||
                        op.num != (op.num as! i64) as! f64 || opt_is_neg_zero(op.num)) { return false; }
            depth += 1;
        } else if c == IR_LOCAL_GET || c == IR_LOCAL_SET || c == IR_LOCAL_TEE {
            if op.a >= 16 { p.blocker = -2; return false; }
            let mask = 1 << op.a;
            if (p.used & mask) != 0 && ((p.bits & mask) != 0) != bits { return false; }
            p.used |= mask;
            if bits { p.bits |= mask; }
            if c == IR_LOCAL_GET {
                if (p.writes & mask) == 0 { p.inputs |= mask; }
                depth += 1;
            } else {
                if condition || depth == 0 || (c == IR_LOCAL_TEE && op.b != 0) { return false; }
                p.writes |= mask;
                if c == IR_LOCAL_SET { depth -= 1; }
            }
        } else if depth > 0 && c == IR_CHECK_TDZ {
            // Live inputs are guarded before any stores.
        } else if depth > 0 && c == IR_POP {
            depth -= 1;
        } else if !bits && depth > 0 && (c == IR_TO_NUM || c == IR_POS || c == IR_NEG ||
                                         c == IR_INC_VAL || c == IR_DEC_VAL) {
            // Unary Number operation.
        } else if depth >= 2 && (if bits { c >= IR_SHL && c <= IR_BXOR } else { c >= IR_ADD && c <= IR_DIV }) {
            // An unsigned result above INT_MAX must stay internal to bitwise operations.
            if c == IR_SHR && (start + j + 1 == end || ir.ops[start+j+1].code < IR_SHL ||
                              ir.ops[start+j+1].code > IR_BXOR) { return false; }
            depth -= 1;
        } else { return false; }
    }
    return depth == (if condition { 2 } else { 0 });
}

// For nonnegative counters, i % 2^k and i & (2^k - 1) have the same
// cycle. Two such indices repeat together at the longer period.
fn opt_cycle_mask(ir: const IrModule&, f: IrFunc, at: i64, counter: i64, sum: i64, next: i64&) -> i64 {
    let end = f.ops_start + f.ops_len;
    if at >= end { return -1; }
    let source = ir.ops[at];
    if source.code == IR_LOCAL_GET {
        if source.a == counter || source.a == sum { return -1; }
    } else if source.code == IR_UPVAL_GET {
        let mode = ir.capture_modes[f.upval_start+source.a];
        if mode != CAP_VALUE && mode != CAP_CELL { return -1; }
    } else { return -1; }
    let index = opt_after_read(ir, at, end);
    if index >= end || ir.ops[index].code != IR_LOCAL_GET || ir.ops[index].a != counter { return -1; }
    let pos = opt_after_read(ir, index, end);
    if pos+2 >= end { return -1; }
    let n = ir.ops[pos];
    let c = ir.ops[pos+1].code;
    let read = ir.ops[pos+2];
    if n.code != IR_NUM || !(n.num >= 0.0 && n.num <= MAX_CYCLE as! f64) ||
       read.code != IR_ELEM_GET || read.a != 0 || read.c != 0 { return -1; }
    var mask = n.num as! i64;
    if mask as! f64 != n.num { return -1; }
    if c == IR_MOD { mask -= 1; }
    else if c != IR_BAND { return -1; }
    if mask < 0 || (mask & (mask+1)) != 0 { return -1; }
    next = pos+3;
    return mask;
}

// Prove the entire body is sum += rows[index][keys[index]], followed
// solely by i++ or ++i. Runtime Number and array guards reject uninitialized
// bindings, so a failed TDZ check still runs in the original loop.
fn opt_cyclic_read(ir: const IrModule&, f: IrFunc, at: i64, p: NumberLoop&) {
    let end = f.ops_start + f.ops_len;
    let test = ir.ops[p.test].code;
    let bound = ir.ops[p.test-1];
    let body = p.test+5;
    if body >= end || ir.ops[at+1].code != IR_LOCAL_GET || opt_after_read(ir, at+1, end) != p.test-1 ||
       bound.code != IR_NUM || !(bound.num >= 1.0 && bound.num < 2147483647.0) ||
       (test != IR_LT && test != IR_LE) || ir.ops[body].code != IR_LOCAL_GET { return; }
    let counter = ir.ops[at+1].a;
    let sum = ir.ops[body].a;
    if counter == sum { return; }
    let rows = opt_after_read(ir, body, end);
    var keys: i64 = 0;
    var read: i64 = 0;
    let row_mask = opt_cycle_mask(ir, f, rows, counter, sum, keys);
    if row_mask < 0 { return; }
    let key_mask = opt_cycle_mask(ir, f, keys, counter, sum, read);
    if key_mask < 0 || read+4 >= end { return; }
    let prop = ir.ops[read];
    if prop.code != IR_ELEM_GET || prop.a != 0 || prop.c != 0 || ir.ops[read+1].code != IR_ADD ||
       ir.ops[read+2].code != IR_LOCAL_SET || ir.ops[read+2].a != sum || ir.ops[read+3].code != IR_END ||
       ir.ops[read+4].code != IR_LOCAL_GET || ir.ops[read+4].a != counter { return; }
    let update = opt_after_read(ir, read+4, end);
    let suffix: i64[10] = [
        IR_TO_NUM, IR_LOCAL_TEE, IR_INC_VAL, IR_LOCAL_TEE, IR_LOCAL_SET,
        IR_LOCAL_GET, IR_POP, IR_BR, IR_END, IR_END];
    if update+suffix.len > end { return; }
    for j in suffix.len {
        if ir.ops[update+j].code != suffix[j] { return; }
    }
    // Both increment temporaries are private to the discarded expression.
    let old = ir.ops[update+1];
    let value = ir.ops[update+3];
    let discarded = ir.ops[update+5].a;
    if old.b != 0 || value.b != 0 || ir.ops[update+4].a != counter ||
       (discarded != old.a && discarded != value.a) || ir.ops[update+7].a != 0 { return; }
    var trips = bound.num as! i64;
    if trips as! f64 != bound.num { return; }
    if test == IR_LE { trips += 1; }
    if trips < 2 * (max(row_mask, key_mask)+1) { return; }
    p.trips = trips;
    p.rows = rows;
    p.keys = keys;
    p.row_mask = row_mask;
    p.key_mask = key_mask;
}

fn opt_number_loop(ir: const IrModule&, f: IrFunc, at: i64, p: NumberLoop&) {
    if (f.flags & (FN_GEN | FN_ASYNC)) != 0 { p.blocker = -3; return; }
    let limit = min(f.ops_start + f.ops_len, at + 96);
    var i = at + 1;
    while i < limit && ir.ops[i].code != IR_BR_IF { i += 1; }
    if i + 1 >= limit || i < at + 6 || ir.ops[i].a != 1 || ir.ops[i-1].code != IR_TO_BOOL ||
       ir.ops[i-2].code != IR_NOT || ir.ops[i-3].code < IR_LT || ir.ops[i-3].code > IR_GE ||
       ir.ops[i+1].code != IR_BLOCK { return; }
    p.test = i - 3;
    opt_cyclic_read(ir, f, at, p);
    if p.trips > 0 { return; }
    if !opt_number_segment(ir, p, at+1, p.test, true, false) { return; }
    i += 2;
    var bits = false;
    while i < limit && ir.ops[i].code != IR_END {
        let c = ir.ops[i].code;
        if c >= IR_SHL && c <= IR_BXOR { bits = true; }
        i += 1;
    }
    if !opt_number_segment(ir, p, p.test+5, i, false, bits) { return; }
    if bits && p.bits == 0 { return; }
    p.body_end = i;
    i += 1;
    while i < limit && ir.ops[i].code != IR_BR { i += 1; }
    if i+2 >= limit || ir.ops[i].a != 0 || ir.ops[i+1].code != IR_END || ir.ops[i+2].code != IR_END {
        p.blocker = -1; return;
    }
    if !opt_number_segment(ir, p, p.body_end+1, i, false, false) { return; }
    p.latch = i;
}

// A field initializer must leave exactly one value without touching the
// unfinished object below it. Stop at control flow and nested literals.
fn opt_record_def(ir: const IrModule&, start: i64, end: i64, key: i64) -> i64 {
    var depth: i64 = 0;
    var p = start;
    while p < end {
        let op = ir.ops[p];
        if op.code == IR_NEW_OBJ { return -1; }
        if op.code == IR_DEF_PROP {
            if depth == 1 && op.c == 1 && op.a == key { return p; }
            return -1;
        }
        depth = opt_expr_depth(op, depth);
        if depth < 0 { return -1; }
        p += 1;
    }
    return -1;
}

// Inline a callback whose entire body is a read of one or two own
// fields. Evaluate each initializer exactly once into a Wasm local.
// Retain the shapes so a different callee can receive fresh objects.
fn opt_project_call(ir: IrModule&, fid: i64, pos: i64, child: i64, child_slot: i64, fields: const i64[:], site: i64) {
    let call = ir.ops[site];
    if call.code != IR_CALL || call.a != 1 || call.c != CALL_BORROW || call.b <= 0 { return; }
    let f = ir.funcs[call.b];
    if f.arity != 1 || f.ops_len > 24 { return; }
    var p = f.ops_start;
    let end = p+f.ops_len;
    while p < end && ir.ops[p].code == IR_NOP { p += 1; }
    if p+4 >= end || ir.ops[p].code != IR_ARG_GET || ir.ops[p].a != 0 ||
       ir.ops[p+1].code != IR_LOCAL_SET || ir.ops[p+2].code != IR_LOCAL_GET ||
       ir.ops[p+1].a != ir.ops[p+2].a { return; }
    let outer = ir.ops[pos];
    var result = opt_field(ir, outer, p+3, end, -1);
    if result < 0 { return; }
    p += 4;
    if result == child_slot {
        if p+1 >= end { return; }
        let inner = opt_field(ir, ir.ops[child], p, end, -1);
        if inner < 0 { return; }
        result = outer.c + inner;
        p += 1;
    }
    if ir.ops[p].code != IR_RETURN { return; }
    let base = ir.funcs[fid].local_count;
    let count = outer.c + (if child >= 0 { ir.ops[child].c } else { 0 });
    if base+count > MAX_RECORD_LOCALS { return; }
    ir.funcs[fid].local_count += count;
    ir.ops[site].code = IR_PROJECT_CALL;
    ir.ops[site].c = ir.projections.len;
    ir.projections.push(IrProjection { outer: pos, child: child, child_slot: child_slot, base: base, result: base+result });
    ir.ops[pos].code = IR_PROJECT_OBJ;
    if child >= 0 { ir.ops[child].code = IR_PROJECT_OBJ; }
    for i in count {
        ir.ops[fields[i]] = if i == child_slot { IrOp {} } else { IrOp { code: IR_LOCAL_SET, a: base+i } };
    }
}

// After scalar replacement and borrowing, group a literal and a direct
// nested field that still need distinct identities. Bound both the walk
// and generated code for wide records.
fn opt_record_pair(ir: IrModule&, fid: i64, pos: i64, end: i64) {
    let outer = ir.ops[pos];
    if outer.a == 0 || outer.c > 8 { return; }
    var child_slot: i64 = -1;
    var child: i64 = -1;
    var fields: i64[16] = [0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0];
    let limit = min(end, pos+97);
    var p = pos + 1;
    for j in outer.c {
        if p >= limit { return; }
        let key = ir.record_keys[outer.b+j];
        let inner = ir.ops[p];
        if inner.code == IR_NEW_OBJ {
            if child >= 0 || inner.a < 0 || inner.c > 8 { return; }
            child = p;
            child_slot = j;
            p += 1;
            for k in inner.c {
                p = opt_record_def(ir, p, limit, ir.record_keys[inner.b+k]);
                if p < 0 { return; }
                fields[outer.c+k] = p;
                p += 1;
            }
            if p >= limit || ir.ops[p].code != IR_DEF_PROP || ir.ops[p].c != 1 || ir.ops[p].a != key { return; }
        } else {
            p = opt_record_def(ir, p, limit, key);
            if p < 0 { return; }
        }
        fields[j] = p;
        p += 1;
    }
    if outer.a < 0 {
        if p < end { opt_project_call(ir, fid, pos, child, child_slot, fields[..], p); }
        return;
    }
    if child < 0 { return; }
    let inner = ir.ops[child];
    ir.ops[pos].code = IR_RECORD_PAIR;
    ir.ops[pos].a = inner.c;
    ir.ops[child].code = IR_RECORD_CHILD;
    ir.ops[child].a = outer.c;
    for j in outer.c { ir.ops[fields[j]].b = -1-j; }
    for j in inner.c { ir.ops[fields[outer.c+j]].b = -1-j; }
}

// A field unique to one small literal layout can identify other
// fields on the same parameter, even when its caller is unknown.
// Zero means unseen, -1 means conflicting layouts. Bound comparisons
// for wide literals, which continue to use the ordinary slot cache.
fn opt_field_origins(ir: const IrModule&, origins: i64[>..]&) {
    for pos in ir.ops.len {
        let obj = ir.ops[pos];
        if obj.code != IR_NEW_OBJ || obj.c == 0 { continue; }
        for i in obj.c {
            let atom = ir.record_keys[obj.b+i];
            let prev = origins[atom];
            if obj.c > 32 { origins[atom] = -1; continue; }
            if prev == 0 { origins[atom] = PROP_RECORD + pos; continue; }
            if prev < 0 { continue; }
            let other = ir.ops[prev - PROP_RECORD];
            if other.c != obj.c { origins[atom] = -1; continue; }
            for j in obj.c {
                if ir.record_keys[obj.b+j] != ir.record_keys[other.b+j] { origins[atom] = -1; break; }
            }
        }
    }
}

// Follow literals through the operand stack and straight-line local
// aliases. Array and primitive string identity survives mutation. Record
// layouts can change even across a single property access, so these are
// only candidates for the backend's live shape check.
fn opt_receiver_layouts(ir: IrModule&, f: IrFunc, origins: const i64[:]) {
    var candidates: i64[>..] = [];
    candidates.resize(f.local_count, 0);
    if origins.len > 0 {
        let end = f.ops_start + f.ops_len;
        for i in f.ops_len {
            let pos = f.ops_start + i;
            let load = ir.ops[pos];
            if load.code != IR_LOCAL_GET { continue; }
            let read = opt_after_read(ir, pos, end);
            if read >= end { continue; }
            let op = ir.ops[read];
            if op.code != IR_PROP_GET || op.c != 0 || op.a >= origins.len { continue; }
            let origin = origins[op.a];
            if origin <= 0 { continue; }
            if candidates[load.a] == 0 { candidates[load.a] = origin; }
            else if candidates[load.a] != origin { candidates[load.a] = -1; }
        }
    }
    var stack: i64[>..] = [];
    var layouts: i64[>..] = [];
    var stores: i64[>..] = [];
    layouts.resize(f.local_count, 0);
    stores.resize(f.local_count, -1);
    var start = f.ops_start;
    for i in f.ops_len {
        let pos = f.ops_start + i;
        let op = ir.ops[pos];
        let c = op.code;
        let n = stack.len;
        if c == IR_NOP { continue; }
        if c == IR_LOCAL_GET {
            let layout = if stores[op.a] >= start { layouts[op.a] } else { 0 };
            stack.push(if layout == 0 && candidates[op.a] > 0 { candidates[op.a] } else { layout });
            continue;
        }
        if c == IR_LOCAL_SET || (c == IR_LOCAL_TEE && op.b == 0) {
            layouts[op.a] = if n > 0 { stack[n-1] } else { 0 };
            stores[op.a] = pos;
            if c == IR_LOCAL_SET && n > 0 { stack.pop(); }
            continue;
        }
        if c == IR_POP && n > 0 { stack.pop(); continue; }
        if c == IR_DUP && n > 0 { let top = stack[n-1]; stack.push(top); continue; }
        if c == IR_CHECK_TDZ || c == IR_ARR_HOLE { continue; }
        if c == IR_NEW_OBJ && op.c > 0 { stack.push(PROP_RECORD + pos); continue; }
        if c == IR_NEW_ARR && op.b <= 0 { stack.push(PROP_ARRAY); continue; }
        if c == IR_STR && op.a < PRIVATE_KEY { stack.push(PROP_STRING); continue; }
        if c == IR_PROP_GET && n > 0 && op.b == 0 && op.c == 0 {
            let layout = stack[n-1];
            if layout >= PROP_RECORD || op.a == ATOM_LENGTH { ir.ops[pos].b = layout; }
            stack[n-1] = 0;
            continue;
        }
        if c == IR_PROP_SET && n >= 2 && op.c == 0 {
            if stack[n-2] >= PROP_RECORD { ir.ops[pos].c = -stack[n-2]; }
            stack[n-2] = stack[n-1];
            stack.pop();
            continue;
        }
        if (c == IR_ARR_PUSH || (c == IR_DEF_PROP && op.c == 1 && op.b == 0)) && n >= 2 {
            stack.pop();
            continue;
        }
        let depth = opt_expr_depth(op, n);
        if depth <= 0 || c == IR_LOCAL_TEE || (c == IR_ADD && op.a > 0) {
            // Control joins, implicit local writes and unknown stack effects.
            start = pos + 1;
            stack.clear();
        } else {
            stack.resize(depth, 0);
            stack[depth-1] = if c == IR_TO_STR || c == IR_TYPEOF { PROP_STRING } else { 0 };
        }
    }
}

// Remove IR_CHECK_TDZ immediately following IR_LOCAL_GET when every path
// from function entry to that read has executed a non-TDZ store to the
// local without an intervening IR_TDZ_VAL reset.
fn opt_strip_tdz(ir: IrModule&) {
    var last_reset: i64[>..] = [];
    var init: bool[>..] = [];
    var ctrl_kind: i64[>..] = [];
    var ctrl_has_else: bool[>..] = [];
    var ctrl_catch: i64[>..] = [];
    var ctrl_entry: bool[>..] = [];
    var ctrl_then: bool[>..] = [];

    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let n = f.local_count;
        if f.ops_len == 0 || n == 0 || (f.flags & (FN_GEN | FN_ASYNC | FN_EVAL | FN_SCRIPT_SOURCE)) != 0 { continue; }

        var has_tdz_check = false;
        last_reset.clear();
        last_reset.resize(n, -1);
        var prev_code: i64 = IR_NOP;
        for i in f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            if op.code == IR_NOP { continue; }
            if op.code == IR_CHECK_TDZ { has_tdz_check = true; }
            if op.code == IR_LOCAL_SET && prev_code == IR_TDZ_VAL && op.a >= 0 && op.a < n {
                last_reset[op.a] = pos;
            }
            prev_code = op.code;
        }
        if !has_tdz_check { continue; }

        init.clear();
        init.resize(n, false);
        ctrl_kind.clear();
        ctrl_has_else.clear();
        ctrl_catch.clear();
        ctrl_entry.clear();
        ctrl_then.clear();

        var dead = false;
        prev_code = IR_NOP;
        var prev_local: i64 = -1;
        for i in f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            let c = op.code;
            if c == IR_NOP { continue; }

            if c == IR_CHECK_TDZ {
                if !dead && prev_code == IR_LOCAL_GET && prev_local >= 0 && prev_local < n && init[prev_local] {
                    ir.ops[pos] = IrOp {};
                    continue;
                }
                prev_code = c;
                continue;
            }

            if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL || c == IR_TRY_BEGIN {
                if c == IR_LOOP && !dead {
                    for j in n {
                        if last_reset[j] >= pos { init[j] = false; }
                    }
                }
                let kind: i64 = if c == IR_BLOCK { 0 } else if c == IR_LOOP { 2 } else if c == IR_TRY_BEGIN { 3 } else { 1 };
                ctrl_kind.push(kind);
                ctrl_has_else.push(false);
                ctrl_catch.push(if c == IR_TRY_BEGIN { op.a } else { -1 });
                for j in n { ctrl_entry.push(init[j]); }
                for j in n { ctrl_then.push(false); }
            } else if c == IR_ELSE {
                let d = ctrl_kind.len - 1;
                let base = d * n;
                ctrl_has_else[d] = true;
                for j in n {
                    ctrl_then[base + j] = if dead { true } else { init[j] };
                    init[j] = ctrl_entry[base + j];
                }
                dead = false;
            } else if c == IR_TRY_CATCH {
                let d = ctrl_kind.len - 1;
                let base = d * n;
                for j in n {
                    ctrl_then[base + j] = if dead { true } else { init[j] };
                    init[j] = ctrl_entry[base + j];
                }
                let cl = ctrl_catch[d];
                if cl >= 0 && cl < n { init[cl] = true; }
                dead = false;
            } else if c == IR_END || c == IR_TRY_END {
                let d = ctrl_kind.len - 1;
                let base = d * n;
                let kind = ctrl_kind[d];
                if kind == 1 {
                    if ctrl_has_else[d] {
                        for j in n {
                            let b_val = if dead { true } else { init[j] };
                            init[j] = ctrl_then[base + j] && b_val;
                        }
                    } else {
                        for j in n {
                            let t_val = if dead { true } else { init[j] };
                            init[j] = ctrl_entry[base + j] && t_val;
                        }
                    }
                } else if kind == 3 {
                    for j in n {
                        let c_val = if dead { true } else { init[j] };
                        init[j] = ctrl_then[base + j] && c_val;
                    }
                } else {
                    // BLOCK or LOOP: conservative join with entry state (handles early br).
                    for j in n {
                        let end_val = if dead { true } else { init[j] };
                        init[j] = ctrl_entry[base + j] && end_val;
                    }
                }
                ctrl_kind.pop();
                ctrl_has_else.pop();
                ctrl_catch.pop();
                ctrl_entry.resize(base, false);
                ctrl_then.resize(base, false);
                dead = false;
            } else if !dead {
                if c == IR_LOCAL_SET || c == IR_LOCAL_TEE {
                    if op.a >= 0 && op.a < n {
                        if prev_code == IR_TDZ_VAL && c == IR_LOCAL_SET {
                            init[op.a] = false;
                            for d in ctrl_kind.len { ctrl_entry[d * n + op.a] = false; }
                        } else {
                            init[op.a] = true;
                        }
                    }
                } else if c == IR_ITER_STEP {
                    if op.a >= 0 && op.a < n { init[op.a] = true; }
                } else if c == IR_RETURN || c == IR_THROW || c == IR_BR {
                    dead = true;
                }
            }

            if c == IR_LOCAL_GET { prev_local = op.a; }
            else { prev_local = -1; }
            prev_code = c;
        }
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
    var flow = ArgumentFlow { plain_prototype: !embedded && !test_host && opt_plain_prototype(ir) };
    ir.init_slots.clear();
    for fid in ir.funcs.len {
        opt_mark_tail_calls(ir, fid);
        opt_private_values(flow, m, ir, fid);
    }
    opt_borrow_arguments(ir, flow);
    for f in ir.funcs {
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 { continue; }
        for i in f.ops_len {
            let pos = f.ops_start + i;
            if ir.ops[pos].code == IR_NEW_OBJ { opt_record_pair(ir, f.id, pos, f.ops_start + f.ops_len); }
        }
    }

    for site in flow.batches { opt_batch(ir, flow, site); }
    opt_direct_declarations(ir);
    opt_capture_values(ir);

    // 2. Compute exact runtime capability bitmask & intern static strings.
    ir.needs = 0;
    ir.str_atoms.clear();
    ir.atom_to_str_idx.clear();
    // Always reserve index 0 for empty string if any strings are used.
    let _ = ir_intern_str_atom(ir, m, ATOM_EMPTY);

    var origins: i64[>..] = [];
    if ir.record_keys.len > 0 {
        origins.resize(m.atoms.len, 0);
        opt_field_origins(ir, origins);
    }
    var records = false;
    ir.gc_root_count = 0;
    for f in ir.funcs {
        var has_loop = false;
        if f.name_atom >= 0 { let _ = ir_intern_str_atom(ir, m, f.name_atom); }
        var next = f.ops_start;
        for i in f.ops_len {
            let pos = f.ops_start + i;
            opt_record_op_needs(m, ir, ir.ops[pos]);
            if ir.ops[pos].code == IR_LOOP && ir.ops[pos].a == 1 { has_loop = true; }
            if (ir.ops[pos].code == IR_NEW_OBJ && ir.ops[pos].c > 0) || ir.ops[pos].code == IR_RECORD_PAIR || ir.ops[pos].code == IR_PROJECT_OBJ { records = true; }
            if pos < next || ir.ops[pos].code != IR_LOCAL_TEE { continue; }
            next = pos;
            if ir.ops[pos].c < -1 {
                ir.needs |= NEED_SPLIT_JOIN;
                next += 5;
                continue;
            }
            if pos + 7 <= f.ops_start + f.ops_len && ir.ops[pos+5].code == IR_NUM && ir.ops[pos+5].num == 0.0 &&
               ir.ops[pos+6].code == IR_ELEM_GET && opt_split_literal(m, ir, pos) {
                ir.ops[pos].b = 7;
                ir.ops[pos].c = -1;
                ir.needs |= NEED_SPLIT_JOIN;
                next += 7;
                continue;
            }
            while next + 10 <= f.ops_start + f.ops_len && opt_split_join(m, ir, next) { next += 10; }
            if next > pos { opt_replacements(m, ir, pos, next, false); continue; }
            while next + 6 <= f.ops_start + f.ops_len && opt_replace_all(m, ir, next) { next += 6; }
            // Single calls already use byte search without a lookup table.
            if next - pos >= 12 { opt_replacements(m, ir, pos, next, true); }
        }
        opt_receiver_layouts(ir, f, origins[..]);
        if has_loop {
            opt_loop_effects(ir, f);
            for j in f.ops_len {
                let pos = f.ops_start + j;
                let op = ir.ops[pos];
                if op.code == IR_NEW_ARR && (f.flags & (FN_GEN | FN_ASYNC)) == 0 {
                    opt_copy_capacity(ir, pos, f.ops_start + f.ops_len);
                }
                if op.code == IR_LOOP && op.c > 0 {
                    var p = ir.number_loops[op.c - 1];
                    opt_number_loop(ir, f, pos, p);
                    ir.number_loops[op.c - 1] = p;
                }
            }
        }
    }
    if !records { ir.record_keys.clear(); }
    // Shared empty bodies are reachable only through a constructor.
    // They alone must not force a runtime into a print-only module.
    if ir.funcs.len > 1 && ir.empty_constructors != 1 {
        ir.needs |= NEED_FUNC | NEED_HEAP;
    }
    ir.needs |= opt_realm_needs(m, ir, embedded);
    if (ir.needs & NEED_INTL_GLOBALS) != 0 {
        ir.needs |= NEED_LOCALE_METHODS | NEED_REGEX;
    } else {
        ir.needs |= opt_method_needs(m, ir);
    }
    if (ir.needs & NEED_UTF8) != 0 {
        // The intermediate result has exactly one use and cannot be
        // observed before Get. The runtime verifies both operations.
        for f in ir.funcs {
            for i in f.ops_len {
                let pos = f.ops_start + i;
                let call = ir.ops[pos];
                if call.code != IR_CALL || call.a != 1 || call.b != 0 || call.c != 0 || i+1 == f.ops_len { continue; }
                let get = ir.ops[pos+1];
                if get.code != IR_PROP_GET || get.c != 0 || get.b != 0 || get.a >= PRIVATE_KEY ||
                   model_atom_bytes(m, get.a) != "buffer" { continue; }
                ir.ops[pos].c = CALL_BUFFER;
                ir.ops[pos+1] = IrOp {};
            }
        }
    }
    opt_strip_tdz(ir);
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
